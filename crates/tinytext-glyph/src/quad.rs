//! Turns text into quads, one for each letter, which the GPU draws all at once.

use crate::atlas::{Atlas, AtlasKind, Found, GlyphBackend, LARGEST_TEXT, Placed, size_in_atlas};
use crate::generated_tables::MONO;
use crate::router::{
    Font, FontFace, Found as Routed, NO_PLACE, SAFE_I32_LEN, Style, UNITS_PER_EM, may_combine_after_ascii,
};
use crate::tables::{ASCII_COUNT, ASCII_REGULAR, ASCII_SEMI_BOLD, Ascii};

/// Up to this size, in pixels, letters are also drawn between pixels.
const LARGEST_BETWEEN_PIXELS: u16 = 18;

/// Set in [`GlyphQuad::flags`] if the letter is in the picture with colours.
pub const IS_COLOR: u32 = 1;

/// A letter on the screen and where it is in its picture, all in pixels. It is 32 bytes, just as the GPU reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlyphQuad {
    /// Its top-left corner.
    pub pos: [f32; 2],
    /// Its width and height.
    pub size: [f32; 2],
    /// Its top-left corner in the picture.
    pub uv_pos: [u16; 2],
    /// Its width and height in the picture.
    pub uv_size: [u16; 2],
    /// Its colour, as in [`Style::color`].
    pub color: u32,
    /// [`IS_COLOR`], or nothing.
    pub flags: u32,
}

const _: () = assert!(size_of::<GlyphQuad>() == 32);

impl GlyphQuad {
    /// As bytes, in the order that the GPU reads them in.
    #[inline]
    pub fn to_bytes(self) -> [u8; 32] {
        let [[x, y], [w, h]] = [self.pos, self.size].map(|pair| pair.map(f32::to_bits));
        let [uv_pos, uv_size] = [self.uv_pos, self.uv_size].map(|[x, y]| u32::from(x) | u32::from(y) << 16);
        let mut bytes = [0; 32];
        for (to, word) in bytes.chunks_mut(4).zip([x, y, w, h, uv_pos, uv_size, self.color, self.flags]) {
            to.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }
}

/// What came of a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// How many quads there are. If that is more than there was room for, the rest is not there: draw again with room for as many.
    pub quads: usize,
    /// How many letters are not there because all that are seen at once do not fit into the pictures, or are more than can be remembered.
    /// [`Atlas::too_small`] says whether a larger picture would help. If not, `GLYPHS` is too small.
    pub left_out: usize,
}

impl<const GLYPHS: usize> Atlas<GLYPHS> {
    /// Puts all text of a frame into quads, from the first on. `scale` is how many pixels there are to each unit of a size or a place.
    ///
    /// `draw` says what there is, and has to say the same if it is called a second time. It is if a picture was full of letters that are not seen any
    /// more: that one is emptied, and the frame begun anew, as letters from before would be somewhere else by now. This happens once at most. What
    /// does not fit then is left out, and stays so while the same is drawn. Nothing is thrown away or asked for again until something changes.
    pub fn frame(
        &mut self,
        backend: &mut dyn GlyphBackend,
        scale: f32,
        quads: &mut [GlyphQuad],
        mut draw: impl FnMut(&mut Painter<'_, GLYPHS>),
    ) -> Drawn {
        self.begin_frame();
        let mut pass = |atlas: &mut Self, backend: &mut dyn GlyphBackend| {
            atlas.begin_pass();
            let mut painter =
                Painter { atlas, backend, scale, quads: &mut *quads, drawn: Drawn::default(), block: Block::new() };
            draw(&mut painter);
            painter.drawn
        };
        let drawn = pass(self, backend);
        if self.make_room(backend) { pass(self, backend) } else { drawn }
    }
}

/// Puts text into the quads of a frame. See [`Atlas::frame`].
pub struct Painter<'f, const GLYPHS: usize> {
    atlas: &'f mut Atlas<GLYPHS>,
    backend: &'f mut dyn GlyphBackend,
    scale: f32,
    quads: &'f mut [GlyphQuad],
    drawn: Drawn,
    block: Block,
}

/// How many of them are done at once, where that can be.
const LANES: usize = 8;
/// Whether there are instructions that do the same to many numbers. Where there are none, to calculate more than is needed only takes longer.
const HAS_LANES: bool = cfg!(any(target_arch = "x86_64", target_arch = "aarch64", target_feature = "simd128"));
/// How many letters are gone through together.
const BLOCK: usize = if HAS_LANES { 64 } else { 32 };
/// So few are done faster one by one. Most of what stands on its own in a program is that short.
const FEW: usize = if HAS_LANES { 5 } else { BLOCK };
const _: () = assert!(BLOCK.is_power_of_two() && BLOCK.is_multiple_of(LANES));

/// Letters of ASCII in a row, without the spaces between them.
///
/// Each thing there is to know of them is found out for all of them, and then the next. So there is never more to keep at hand than a processor has
/// registers, and many are done at once where they do not depend on each other. Gone through one by one, each letter takes twice as long.
struct Block {
    letters: [u8; BLOCK],
    faces: [FontFace; BLOCK],
    /// How far they are from the start of the line, in [`UNITS_PER_EM`].
    units: [i32; BLOCK],
    /// Which pixel each begins at.
    pens: [f32; BLOCK],
    /// The lower half of what it has for a key in the atlas.
    keys: [u32; BLOCK],
}

/// How far a line has been gone through.
#[derive(Clone, Copy)]
struct Place {
    /// How many bytes of it.
    at: usize,
    /// How far that is, in [`UNITS_PER_EM`].
    units: i32,
    /// Where the letter before it is in the tables of the font, or [`NO_PLACE`] if that is not kerned.
    before: u16,
}

impl Block {
    const fn new() -> Self {
        Self {
            letters: [0; BLOCK],
            faces: [FontFace::InterRegular; BLOCK],
            units: [0; BLOCK],
            pens: [0.0; BLOCK],
            keys: [0; BLOCK],
        }
    }

    /// Takes letters from a line until there is something else, and says how many. `step` gives the face, the kern before it, the width and the row of
    /// kerns of one, given which one it is and the row of the one before.
    #[inline(always)]
    fn fill(
        &mut self,
        bytes: &[u8],
        font: Font,
        place: &mut Place,
        step: impl Fn(usize, usize) -> (FontFace, i32, i32, usize),
    ) -> usize {
        let letter_at = |at: usize| bytes.get(at).map(|byte| usize::from(byte.wrapping_sub(b' ')));
        // Where a letter is in the tables, if it is kerned.
        let kerned = |letter: usize| match step(letter, 0) {
            (FontFace::InterRegular | FontFace::InterSemiBold, ..) => letter as u16,
            _ => NO_PLACE,
        };
        // What is before the first one may be none of ASCII. From there on all are, and no row has kerns but those that `step` gives.
        let first = letter_at(place.at).filter(|letter| *letter < ASCII_COUNT).map_or(NO_PLACE, kerned);
        let units = place.units.wrapping_add(font.kern(place.before, first));
        let mut most = BLOCK;
        loop {
            let (mut taken, mut count, mut units, mut row) = (0_usize, 0_usize, units, 0_usize);
            for byte in bytes.get(place.at..).unwrap_or_default().iter().take(most) {
                let letter = usize::from(byte.wrapping_sub(b' '));
                if letter >= ASCII_COUNT {
                    break;
                }
                let (face, kern, width, next_row) = step(letter, row);
                units = units.wrapping_add(kern);
                // It is never as many as that, but so a compiler sees it as well.
                let to = count & (BLOCK - 1);
                if let (Some(to_letter), Some(to_face), Some(to_units)) =
                    (self.letters.get_mut(to), self.faces.get_mut(to), self.units.get_mut(to))
                {
                    (*to_letter, *to_face, *to_units) = (*byte, face, units);
                }
                count = count.wrapping_add(usize::from(*byte != b' '));
                (taken, units, row) = (taken.wrapping_add(1), units.wrapping_add(width), next_row);
            }
            let end = place.at.wrapping_add(taken);
            if taken == 0 {
                return 0;
            }
            if bytes.get(end).is_some_and(|next| *next >= 0x80 && may_combine_after_ascii(*next)) {
                // The last one may be another letter with what comes after it. This is rare enough to begin anew.
                most = taken.wrapping_sub(1);
                continue;
            }
            *place = Place { at: end, units, before: letter_at(end.wrapping_sub(1)).map_or(NO_PLACE, kerned) };
            return count;
        }
    }

    /// Finds out which pixels the letters begin at, and with which keys they are in the atlas.
    // `as_chunks` is slower: https://github.com/rust-lang/rust/issues/165050
    #[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]
    #[inline]
    fn place(&mut self, count: usize, base: f32, scale: f32, drawn_size: u16, is_between: bool) {
        // Small letters are where they are to a quarter of a pixel.
        let (share, bits, mask) = if is_between { (4.0, 2, 3) } else { (1.0, 0, 0) };
        let (base, scale, size) = (base * share, scale * share, u32::from(drawn_size) << 8);
        if count <= FEW {
            let to = self.pens.iter_mut().zip(&mut self.keys);
            for ((units, face), (pen, key)) in self.units.iter().zip(&self.faces).zip(to).take(count) {
                let at = whole_i32(base + *units as f32 * scale);
                (*pen, *key) = ((at >> bits) as f32, size | ((at & mask) as u32) << 4 | *face as u32);
            }
            return;
        }
        let from = self.units.chunks_exact(LANES).zip(self.faces.chunks_exact(LANES));
        let to = self.pens.chunks_exact_mut(LANES).zip(self.keys.chunks_exact_mut(LANES));
        for ((units, faces), (pens, keys)) in from.zip(to).take(count.div_ceil(LANES)) {
            let (Ok(units), Ok(faces)) = (<[i32; LANES]>::try_from(units), <[FontFace; LANES]>::try_from(faces)) else {
                return;
            };
            let at = whole_many(units.map(|units| base + units as f32 * scale));
            pens.copy_from_slice(&at.map(|at| (at >> bits) as f32));
            let (faces, mut found) = (faces.map(|face| face as u32), at.map(|at| size | ((at & mask) as u32) << 4));
            found.iter_mut().zip(faces).for_each(|(key, face)| *key |= face);
            keys.copy_from_slice(&found);
        }
    }
}

impl<const GLYPHS: usize> Painter<'_, GLYPHS> {
    /// Draws text in one style, from `x` on and standing on `baseline`.
    pub fn text(&mut self, text: &str, style: &Style, x: f32, baseline: f32) {
        if text.is_empty() {
            return;
        }
        let size = style.size * self.scale;
        let (x, baseline, unit) = (x * self.scale, baseline * self.scale, size * (1.0 / UNITS_PER_EM));
        let line = Line {
            x,
            baseline,
            whole_baseline: whole_i32(baseline) as f32,
            nothing: 0.0,
            unit,
            size,
            drawn_size: ((size + 0.5) as u16).clamp(1, LARGEST_TEXT),
            is_stretched: size > f32::from(LARGEST_TEXT),
            color: style.color,
        };
        // What one letter after the other is made of, for each kind of font. All of this is as in `Style::width`.
        let plain = |ascii: &'static Ascii, face: FontFace| {
            move |letter: usize, row: usize| {
                let Some(letter) = ascii.letters.get(letter) else { return (face, 0, 0, 0) };
                (face, ascii.kern(row, letter), letter.width.into(), letter.row.into())
            }
        };
        let tabular = |ascii: &'static Ascii, [face, other]: [FontFace; 2]| {
            move |letter: usize, row: usize| match ascii.letters.get(letter) {
                Some(letter) if letter.tabular != 0 => (other, 0, i32::from(letter.tabular), 0),
                Some(letter) => (face, ascii.kern(row, letter), letter.width.into(), letter.row.into()),
                None => (face, 0, 0, 0),
            }
        };
        match style.font {
            _ if line.is_stretched || text.len() > SAFE_I32_LEN => self.letters(text, style.font, &line, None::<Never>),
            Font::InterRegular { tnum: false } => {
                self.letters(text, style.font, &line, Some(plain(&ASCII_REGULAR, FontFace::InterRegular)));
            }
            Font::InterSemiBold { tnum: false } => {
                self.letters(text, style.font, &line, Some(plain(&ASCII_SEMI_BOLD, FontFace::InterSemiBold)));
            }
            Font::InterRegular { tnum: true } => {
                let faces = [FontFace::InterRegular, FontFace::InterRegularTnum];
                self.letters(text, style.font, &line, Some(tabular(&ASCII_REGULAR, faces)));
            }
            Font::InterSemiBold { tnum: true } => {
                let faces = [FontFace::InterSemiBold, FontFace::InterSemiBoldTnum];
                self.letters(text, style.font, &line, Some(tabular(&ASCII_SEMI_BOLD, faces)));
            }
            Font::MonoRegular => {
                let step = |_, _| (FontFace::MonoRegular, 0, i32::from(MONO.width), 0);
                self.letters(text, style.font, &line, Some(step));
            }
        }
    }

    /// Goes through a line, by blocks as long as there are letters of ASCII, and one by one where there is something else. Without a `step` all are gone
    /// through one by one.
    #[inline(always)]
    fn letters(
        &mut self,
        text: &str,
        font: Font,
        line: &Line,
        step: Option<impl Fn(usize, usize) -> (FontFace, i32, i32, usize)>,
    ) {
        let (bytes, mut place) = (text.as_bytes(), Place { at: 0, units: 0, before: NO_PLACE });
        while place.at < bytes.len() {
            let from = place.at;
            if let Some(step) = &step {
                let count = self.block.fill(bytes, font, &mut place, step);
                if count > 0 {
                    self.emit(count, line);
                }
            }
            if place.at == from && self.other(text, font, line, &mut place).is_none() {
                return;
            }
        }
    }

    /// Draws the letters of a block.
    #[inline(never)]
    fn emit(&mut self, count: usize, line: &Line) {
        let is_between = line.drawn_size <= LARGEST_BETWEEN_PIXELS;
        self.block.place(count, line.x, line.unit, line.drawn_size, is_between);
        let Self { atlas, backend, quads, drawn, block, .. } = self;
        let Block { letters, faces, pens, keys, .. } = block;
        let (now, mut at) = (atlas.now(), drawn.quads);
        for which in 0..count {
            let which = which & (BLOCK - 1);
            let (Some(letter), Some(key), Some(pen)) = (letters.get(which), keys.get(which), pens.get(which)) else {
                return;
            };
            let mut place = |found: &Placed| {
                if let Some(to) = quads.get_mut(at) {
                    *to = place_text(found, *pen, line);
                }
                at = at.wrapping_add(1);
            };
            if let Some(found) = atlas.find_fast(u64::from(*letter) << 32 | u64::from(*key), now) {
                place(found);
                continue;
            }
            let face = faces.get(which).copied().unwrap_or(FontFace::InterRegular);
            let (glyph, quarters) = (u32::from(*letter), (*key >> 4 & 3) as u8);
            match atlas.find_glyph(face, glyph, ascii(*letter), line.drawn_size, quarters, *backend) {
                Found::Drawn(found) => place(&found),
                Found::Missing => {}
                Found::NoRoom => drawn.left_out = drawn.left_out.saturating_add(1),
            }
        }
        drawn.quads = at;
    }

    /// Draws what is at a place, whatever it is. Nothing if there is nothing.
    #[inline(never)]
    fn other(&mut self, text: &str, font: Font, line: &Line, place: &mut Place) -> Option<()> {
        let routed = Routed::first_of_any(text.get(place.at..)?, font)?;
        let units = place.units.saturating_add(font.kern(place.before, routed.place));
        *place = Place {
            at: place.at.wrapping_add(routed.len as usize),
            units: units.saturating_add(routed.advance),
            before: routed.place,
        };
        if !routed.is_blank {
            let pen = line.x + units as f32 * line.unit;
            self.drawn = emit_general_parts(self.atlas, self.quads, self.backend, self.drawn, &routed, pen, line);
        }
        Some(())
    }
}

/// What is the same for all letters of a line, in pixels.
struct Line {
    x: f32,
    baseline: f32,
    /// The same to the nearest whole pixel.
    whole_baseline: f32,
    /// This is 0. See [`place_text`].
    nothing: f32,
    /// How large one of [`UNITS_PER_EM`] is.
    unit: f32,
    size: f32,
    /// The size that text has in the atlas.
    drawn_size: u16,
    /// Whether it is larger than anything in the atlas.
    is_stretched: bool,
    color: u32,
}

/// What there is no value of.
type Never = fn(usize, usize) -> (FontFace, i32, i32, usize);

/// A character of ASCII as text.
#[inline]
fn ascii(letter: u8) -> &'static str {
    const ALL: &str =
        " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";
    const _: () = assert!(ALL.len() == ASCII_COUNT);
    let at = usize::from(letter.wrapping_sub(b' '));
    ALL.get(at..at.wrapping_add(1)).unwrap_or_default()
}

#[cold]
#[inline(never)]
fn emit_general_parts<const GLYPHS: usize>(
    atlas: &mut Atlas<GLYPHS>,
    quads: &mut [GlyphQuad],
    backend: &mut dyn GlyphBackend,
    mut drawn: Drawn,
    routed: &Routed<'_>,
    pen: f32,
    line: &Line,
) -> Drawn {
    let is_emoji = routed.face == FontFace::Emoji;
    let drawn_size = if is_emoji { size_in_atlas(FontFace::Emoji, line.size) } else { line.drawn_size };
    let between = drawn_size <= LARGEST_BETWEEN_PIXELS
        && routed.face != FontFace::Emoji
        && !matches!(routed.glyph, 0x2500..=0x259f);
    let (pen, quarters) = if between {
        let (p, q) = split_i32(pen);
        (p as f32, q)
    } else {
        (pen, 0)
    };
    match atlas.find_glyph(routed.face, routed.glyph, routed.drawn, drawn_size, quarters, backend) {
        Found::Drawn(found) => {
            if let Some(to) = quads.get_mut(drawn.quads) {
                *to = if !is_emoji && !line.is_stretched {
                    place_text(&found, whole_i32(pen) as f32, line)
                } else {
                    let at = [pen, line.baseline];
                    place_general(routed.face, routed.advance, &found, at, line.size, drawn_size, line.color)
                };
            }
            drawn.quads = drawn.quads.saturating_add(1);
        }
        Found::Missing => {}
        Found::NoRoom => drawn.left_out = drawn.left_out.saturating_add(1),
    }
    drawn
}

/// Where a letter of text goes that is as large as in its picture.
#[inline]
fn place_text(found: &Placed, pen: f32, Line { whole_baseline: baseline, nothing, color, .. }: &Line) -> GlyphQuad {
    let [x, y, w, h] = if HAS_LANES {
        // All four at once, and so there is something to add to a size as well. A compiler that knew that this is 0 would do them one by one.
        let mut place = found.place.map(f32::from);
        place.iter_mut().zip([pen, *baseline, *nothing, *nothing]).for_each(|(at, more)| *at += more);
        place
    } else {
        let [left, below, wide, high] = found.place.map(f32::from);
        [pen + left, *baseline + below, wide, high]
    };
    GlyphQuad {
        pos: [x, y],
        size: [w, h],
        uv_pos: found.corner,
        uv_size: found.size(),
        color: *color,
        flags: flags_of(found.kind),
    }
}

/// See [`GlyphQuad::flags`].
#[inline]
fn flags_of(kind: AtlasKind) -> u32 {
    if kind == AtlasKind::ColorRgba { IS_COLOR } else { 0 }
}

/// The whole pixel before something, and how many quarters of one it is from there.
#[inline]
fn split_i32(at: f32) -> (i32, u8) {
    let quarters = whole_i32(at * 4.0);
    (quarters >> 2, (quarters & 3) as u8)
}

/// Where a letter goes that is `size` large, and was drawn with another size into its picture.
#[inline]
fn place_general(
    face: FontFace,
    advance: i32,
    found: &Placed,
    [pen, baseline]: [f32; 2],
    size: f32,
    drawn_size: u16,
    color: u32,
) -> GlyphQuad {
    let ([left, below, wide, high], drawn_size) = (found.place.map(f32::from), f32::from(drawn_size));
    let above = -below;
    let (pos, size) = if face == FontFace::Emoji {
        // In the middle of its room, and no wider than that.
        let (share, room) = (size / drawn_size, advance as f32 * (size * (1.0 / UNITS_PER_EM)));
        let fitted = if wide * share > room { room / wide } else { share };
        let middle = baseline - (above - high / 2.0) * share;
        ([pen + (room - wide * fitted) / 2.0, middle - high * fitted / 2.0], [wide * fitted, high * fitted])
    } else {
        // Pixel for pixel, unless it is larger than anything is drawn.
        let share = if size > LARGEST_TEXT.into() { size / drawn_size } else { 1.0 };
        ([whole(pen) + left * share, whole(baseline) - above * share], [wide * share, high * share])
    };
    GlyphQuad {
        pos: pos.map(whole),
        size,
        uv_pos: found.corner,
        uv_size: found.size(),
        color,
        flags: flags_of(found.kind),
    }
}

/// The nearest whole pixel as an integer.
#[inline]
fn whole_i32(at: f32) -> i32 {
    (at + 0.5_f32.copysign(at)) as i32
}

/// The same as [`whole_i32`] for each of them.
///
/// Rust has the largest number for what is too large, and 0 for what is none. Most processors do that by themselves, and many at once, but not those of
/// x86. There this is done with nothing but what they can do, and as elsewhere only if there is such a number.
#[inline]
fn whole_many(at: [f32; LANES]) -> [i32; LANES] {
    /// Between this and twice as much there are only whole numbers, which are the lower bits.
    const WHOLE: f32 = 8_388_608.0;
    let far = at.map(|at| (at + 0.5_f32.copysign(at)).abs());
    if cfg!(not(any(target_arch = "x86", target_arch = "x86_64")))
        || !far.iter().fold(true, |all, far| all & (*far < WHOLE / 2.0))
    {
        return at.map(whole_i32);
    }
    let mut whole = far.map(|far| {
        let nearest = (far + WHOLE) - WHOLE;
        // What was rounded up is one too many.
        let down = if nearest > far { nearest - 1.0 } else { nearest };
        (down + WHOLE).to_bits().wrapping_sub(WHOLE.to_bits()) as i32
    });
    for (whole, at) in whole.iter_mut().zip(at) {
        let sign = at.to_bits() as i32 >> 31;
        *whole = (*whole ^ sign).wrapping_sub(sign);
    }
    whole
}

/// The nearest whole pixel.
#[inline]
fn whole(at: f32) -> f32 {
    whole_i32(at) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn many_are_rounded_as_each_of_them_is() {
        let mut bits = 0x1234_5678_u32;
        let mut any = || {
            bits = bits.wrapping_mul(0x915f_77f5).wrapping_add(1);
            bits
        };
        for round in 0..400_000 {
            // All there are, those that are next to a half, and those that text is at.
            let at: [f32; LANES] = core::array::from_fn(|_| match round % 4 {
                0 => f32::from_bits(any()),
                1 => f32::from_bits(((any() % 20_000) as f32 * 0.5).to_bits().wrapping_add(any() % 3).wrapping_sub(1)),
                2 => (any() % 9_000_000) as f32 - 4_500_000.0,
                _ => (any() % 4_000_000) as f32 * 0.001 - 2_000.0,
            });
            assert_eq!(whole_many(at), at.map(whole_i32), "{at:?}");
        }
        let odd = [f32::NAN, f32::INFINITY, -0.0, 0.499_999_97, -0.5, 4_194_303.5, -4_194_304.0, f32::MIN_POSITIVE];
        assert_eq!(whole_many(odd), odd.map(whole_i32));
    }
}
