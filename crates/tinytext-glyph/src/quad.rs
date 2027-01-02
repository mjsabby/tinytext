//! Turns text into quads, one for each letter, which the GPU draws all at once.

use crate::atlas::{Atlas, AtlasKind, BORDER, Found, GlyphBackend, LARGEST_TEXT, RasterMetrics, size_in_atlas};
use crate::generated_tables::{INTER_REGULAR, INTER_SEMI_BOLD, MONO};
use crate::router::{Font, FontFace, Found as Routed, NO_PLACE, Style, UNITS_PER_EM, may_combine_after_ascii};
use crate::tables::ASCII_COUNT;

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
            let mut painter = Painter { atlas, backend, scale, quads: &mut *quads, drawn: Drawn::default() };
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
}

impl<const GLYPHS: usize> Painter<'_, GLYPHS> {
    /// Draws text in one style, from `x` on and standing on `baseline`.
    pub fn text(&mut self, text: &str, style: &Style, x: f32, baseline: f32) {
        if text.is_empty() {
            return;
        }
        let size = style.size * self.scale;
        let x_px = x * self.scale;
        let baseline_px = baseline * self.scale;
        let baseline_i = whole_i32(baseline_px);
        let unit_px = size * (1.0 / UNITS_PER_EM);
        let drawn_size = ((size + 0.5) as u16).clamp(1, LARGEST_TEXT);
        let subpx = drawn_size <= LARGEST_BETWEEN_PIXELS;
        let stretched = size > f32::from(LARGEST_TEXT);
        let color = style.color;

        if !stretched && text.len() <= 500_000 {
            match style.font {
                Font::InterRegular { tnum: false } => {
                    self.text_inter_1x(
                        text,
                        &INTER_REGULAR,
                        style.font,
                        FontFace::InterRegular,
                        x_px,
                        baseline_px,
                        baseline_i,
                        unit_px,
                        size,
                        drawn_size,
                        subpx,
                        color,
                    );
                    return;
                }
                Font::InterSemiBold { tnum: false } => {
                    self.text_inter_1x(
                        text,
                        &INTER_SEMI_BOLD,
                        style.font,
                        FontFace::InterSemiBold,
                        x_px,
                        baseline_px,
                        baseline_i,
                        unit_px,
                        size,
                        drawn_size,
                        subpx,
                        color,
                    );
                    return;
                }
                _ => {}
            }
        }
        self.text_general(text, style, x_px, baseline_px, baseline_i, unit_px, size, drawn_size, subpx, stretched);
    }

    /// Specialized hot path for 1:1 non-tabular Inter (the common UI / prose case): disjoint local borrows and zero per-glyph font dispatch.
    #[allow(clippy::too_many_arguments)]
    fn text_inter_1x(
        &mut self,
        text: &str,
        inter: &'static crate::tables::Inter,
        font: Font,
        face: FontFace,
        x_px: f32,
        baseline_px: f32,
        baseline_i: i32,
        unit_px: f32,
        size: f32,
        drawn_size: u16,
        subpx: bool,
        color: u32,
    ) {
        let bytes = text.as_bytes();
        let cols = usize::from(inter.columns);
        let widths = &inter.widths;
        let left = &inter.left;
        let right = &inter.right;
        let kerns = inter.kerns;
        let steps = inter.steps;
        let pen_base = if subpx { x_px * 4.0 } else { x_px };
        let pen_scale = if subpx { unit_px * 4.0 } else { unit_px };
        let key_base = (u64::from(drawn_size) << 8) | u64::from(face as u8);
        let (mask_age, color_age, pass) = self.atlas.ages();
        let baseline_f = baseline_i as f32;

        let atlas = &mut *self.atlas;
        let quads = &mut *self.quads;
        let backend = &mut *self.backend;
        let mut drawn = self.drawn;
        let (mut at, mut units, mut row_off) = (0_usize, 0_i32, 0_usize);

        while let Some(&b) = bytes.get(at) {
            let idx = b.wrapping_sub(b' ');
            if usize::from(idx) < ASCII_COUNT
                && bytes.get(at.wrapping_add(1)).is_none_or(|&n| n < 0x80 || !may_combine_after_ascii(n))
            {
                let p = usize::from(idx);
                let w = i32::from(widths.get(p).copied().unwrap_or(0));
                let col = usize::from(right.get(p).copied().unwrap_or(0));
                let k =
                    kerns.get(row_off.wrapping_add(col)).and_then(|&s| steps.get(usize::from(s))).copied().unwrap_or(0);
                units = units.wrapping_add(i32::from(k));
                let scaled_pen = pen_base + units as f32 * pen_scale;
                units = units.wrapping_add(w);
                row_off = usize::from(left.get(p).copied().unwrap_or(0)).wrapping_mul(cols);

                if b != b' ' {
                    let q = whole_i32(scaled_pen);
                    let (pen_i, quarters) = if subpx { (q >> 2, (q & 3) as u8) } else { (q, 0) };
                    let key = (u64::from(b) << 32) | key_base | (u64::from(quarters) << 4);
                    if let Some(found) = atlas.find_fast(key, mask_age, color_age, pass) {
                        if let Some(to) = quads.get_mut(drawn.quads) {
                            *to = place_text_1x(&found, pen_i as f32, baseline_f, color);
                            drawn.quads = drawn.quads.wrapping_add(1);
                        } else {
                            drawn.quads = drawn.quads.saturating_add(1);
                        }
                    } else {
                        let drawn_str = text.get(at..at.wrapping_add(1)).unwrap_or_default();
                        match atlas.find_glyph(face, u32::from(b), drawn_str, drawn_size, quarters, backend) {
                            Found::Drawn(found) => {
                                if let Some(to) = quads.get_mut(drawn.quads) {
                                    *to = place_text_1x(&found, pen_i as f32, baseline_f, color);
                                    drawn.quads = drawn.quads.wrapping_add(1);
                                } else {
                                    drawn.quads = drawn.quads.saturating_add(1);
                                }
                            }
                            Found::Missing => {}
                            Found::NoRoom => drawn.left_out = drawn.left_out.saturating_add(1),
                        }
                    }
                }
                at = at.wrapping_add(1);
                continue;
            }
            let Some(routed) = Routed::first_of_any(text.get(at..).unwrap_or_default(), font) else { break };
            let kern = if routed.place != NO_PLACE {
                i32::from(inter.kern_from_row(row_off, usize::from(routed.place)))
            } else {
                0
            };
            units = units.wrapping_add(kern);
            let pen = x_px + units as f32 * unit_px;
            units = units.wrapping_add(routed.advance);
            row_off = if routed.place != NO_PLACE { inter.row_offset(usize::from(routed.place)) } else { 0 };
            if !routed.is_blank {
                drawn = emit_general_parts(
                    atlas,
                    quads,
                    backend,
                    drawn,
                    &routed,
                    pen,
                    baseline_px,
                    baseline_f,
                    size,
                    drawn_size,
                    false,
                    color,
                );
            }
            at = at.wrapping_add(routed.len as usize);
        }
        self.drawn = drawn;
    }

    #[allow(clippy::too_many_arguments)]
    fn text_general(
        &mut self,
        text: &str,
        style: &Style,
        x_px: f32,
        baseline_px: f32,
        baseline_i: i32,
        unit_px: f32,
        size: f32,
        drawn_size: u16,
        subpx: bool,
        stretched: bool,
    ) {
        let color = style.color;
        let font = style.font;
        let (inter, plain_face, tab_face, tnum) = match font {
            Font::InterRegular { tnum } => {
                (Some(&INTER_REGULAR), FontFace::InterRegular, FontFace::InterRegularTnum, tnum)
            }
            Font::InterSemiBold { tnum } => {
                (Some(&INTER_SEMI_BOLD), FontFace::InterSemiBold, FontFace::InterSemiBoldTnum, tnum)
            }
            Font::MonoRegular => (None, FontFace::MonoRegular, FontFace::MonoRegular, false),
        };

        let bytes = text.as_bytes();
        let (mut at, mut units, mut row_off) = (0_usize, 0_i32, 0_usize);
        let cols = inter.map_or(0, |i| usize::from(i.columns));
        let pen_base = if subpx { x_px * 4.0 } else { x_px };
        let pen_scale = if subpx { unit_px * 4.0 } else { unit_px };
        let key_base_plain = (u64::from(drawn_size) << 8) | u64::from(plain_face as u8);
        let key_base_tab = (u64::from(drawn_size) << 8) | u64::from(tab_face as u8);
        let (mask_age, color_age, pass) = self.atlas.ages();
        let baseline_f = baseline_i as f32;

        let atlas = &mut *self.atlas;
        let quads = &mut *self.quads;
        let backend = &mut *self.backend;
        let mut drawn = self.drawn;

        while let Some(&b) = bytes.get(at) {
            let idx = b.wrapping_sub(b' ');
            if usize::from(idx) < ASCII_COUNT
                && bytes.get(at.wrapping_add(1)).is_none_or(|&n| n < 0x80 || !may_combine_after_ascii(n))
            {
                let p = usize::from(idx);
                let (face, key_base, advance, kern, next_row) = match inter {
                    Some(inter) => {
                        if tnum {
                            let tab = inter.tabular.get(p).copied().unwrap_or(0);
                            if tab != 0 {
                                (tab_face, key_base_tab, i32::from(tab), 0, 0)
                            } else {
                                let w = i32::from(inter.widths.get(p).copied().unwrap_or(0));
                                let k = i32::from(inter.kern_from_row(row_off, p));
                                let nr = usize::from(inter.left.get(p).copied().unwrap_or(0)).wrapping_mul(cols);
                                (plain_face, key_base_plain, w, k, nr)
                            }
                        } else {
                            let w = i32::from(inter.widths.get(p).copied().unwrap_or(0));
                            let k = i32::from(inter.kern_from_row(row_off, p));
                            let nr = usize::from(inter.left.get(p).copied().unwrap_or(0)).wrapping_mul(cols);
                            (plain_face, key_base_plain, w, k, nr)
                        }
                    }
                    None => (FontFace::MonoRegular, key_base_plain, i32::from(MONO.width), 0, 0),
                };
                units = units.saturating_add(kern);
                let scaled_pen = pen_base + units as f32 * pen_scale;
                units = units.saturating_add(advance);
                row_off = next_row;

                if b != b' ' {
                    let q = whole_i32(scaled_pen);
                    let (pen_i, quarters) = if subpx { (q >> 2, (q & 3) as u8) } else { (q, 0) };
                    let key = (u64::from(b) << 32) | key_base | (u64::from(quarters) << 4);
                    if let Some(found) = atlas.find_fast(key, mask_age, color_age, pass) {
                        if let Some(to) = quads.get_mut(drawn.quads) {
                            *to = if !stretched {
                                place_text_1x(&found, pen_i as f32, baseline_f, color)
                            } else {
                                place_general(
                                    face,
                                    advance,
                                    &found,
                                    [pen_i as f32, baseline_px],
                                    size,
                                    drawn_size,
                                    color,
                                )
                            };
                            drawn.quads = drawn.quads.wrapping_add(1);
                        } else {
                            drawn.quads = drawn.quads.saturating_add(1);
                        }
                    } else {
                        let drawn_str = text.get(at..at.wrapping_add(1)).unwrap_or_default();
                        match atlas.find_glyph(face, u32::from(b), drawn_str, drawn_size, quarters, backend) {
                            Found::Drawn(found) => {
                                if let Some(to) = quads.get_mut(drawn.quads) {
                                    *to = if !stretched {
                                        place_text_1x(&found, pen_i as f32, baseline_f, color)
                                    } else {
                                        place_general(
                                            face,
                                            advance,
                                            &found,
                                            [pen_i as f32, baseline_px],
                                            size,
                                            drawn_size,
                                            color,
                                        )
                                    };
                                    drawn.quads = drawn.quads.wrapping_add(1);
                                } else {
                                    drawn.quads = drawn.quads.saturating_add(1);
                                }
                            }
                            Found::Missing => {}
                            Found::NoRoom => drawn.left_out = drawn.left_out.saturating_add(1),
                        }
                    }
                }
                at = at.wrapping_add(1);
                continue;
            }
            let Some(routed) = Routed::first_of_any(text.get(at..).unwrap_or_default(), font) else { break };
            let kern = match inter {
                Some(inter) if routed.place != NO_PLACE => {
                    i32::from(inter.kern_from_row(row_off, usize::from(routed.place)))
                }
                _ => 0,
            };
            units = units.saturating_add(kern);
            let pen = x_px + units as f32 * unit_px;
            units = units.saturating_add(routed.advance);
            row_off = match inter {
                Some(inter) if routed.place != NO_PLACE => inter.row_offset(usize::from(routed.place)),
                _ => 0,
            };
            if !routed.is_blank {
                drawn = emit_general_parts(
                    atlas,
                    quads,
                    backend,
                    drawn,
                    &routed,
                    pen,
                    baseline_px,
                    baseline_f,
                    size,
                    drawn_size,
                    stretched,
                    color,
                );
            }
            at = at.wrapping_add(routed.len as usize);
        }
        self.drawn = drawn;
    }
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn emit_general_parts<const GLYPHS: usize>(
    atlas: &mut Atlas<GLYPHS>,
    quads: &mut [GlyphQuad],
    backend: &mut dyn GlyphBackend,
    mut drawn: Drawn,
    routed: &Routed<'_>,
    pen: f32,
    baseline_px: f32,
    baseline_f: f32,
    size: f32,
    text_drawn_size: u16,
    stretched: bool,
    color: u32,
) -> Drawn {
    let drawn_size =
        if routed.face == FontFace::Emoji { size_in_atlas(FontFace::Emoji, size) } else { text_drawn_size };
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
                *to = if routed.face != FontFace::Emoji && !stretched {
                    place_text_1x(&found, whole_i32(pen) as f32, baseline_f, color)
                } else {
                    place_general(routed.face, routed.advance, &found, [pen, baseline_px], size, drawn_size, color)
                };
            }
            drawn.quads = drawn.quads.saturating_add(1);
        }
        Found::Missing => {}
        Found::NoRoom => drawn.left_out = drawn.left_out.saturating_add(1),
    }
    drawn
}

/// Fast-path quad placement for 1:1 non-emoji text (eliminates four saturating float-to-int conversions per glyph).
#[inline]
fn place_text_1x(found: &RasterMetrics, pen_f: f32, baseline_f: f32, color: u32) -> GlyphQuad {
    let slot = found.slot;
    let border2 = BORDER.saturating_mul(2);
    let w = slot.w.saturating_sub(border2);
    let h = slot.h.saturating_sub(border2);
    GlyphQuad {
        pos: [pen_f + f32::from(found.bearing_x), baseline_f - f32::from(found.bearing_y)],
        size: [f32::from(w), f32::from(h)],
        uv_pos: [slot.x.saturating_add(BORDER), slot.y.saturating_add(BORDER)],
        uv_size: [w, h],
        color,
        flags: if slot.kind == AtlasKind::ColorRgba { IS_COLOR } else { 0 },
    }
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
    found: &RasterMetrics,
    [pen, baseline]: [f32; 2],
    size: f32,
    drawn_size: u16,
    color: u32,
) -> GlyphQuad {
    let (slot, drawn_size) = (found.slot, f32::from(drawn_size));
    let [w, h] = [slot.w, slot.h].map(|side| side.saturating_sub(BORDER.saturating_mul(2)));
    let [wide, high, left, above] =
        [f32::from(w), f32::from(h), f32::from(found.bearing_x), f32::from(found.bearing_y)];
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
        uv_pos: [slot.x, slot.y].map(|at| at.saturating_add(BORDER)),
        uv_size: [w, h],
        color,
        flags: if slot.kind == AtlasKind::ColorRgba { IS_COLOR } else { 0 },
    }
}

/// The nearest whole pixel as an integer.
#[inline]
fn whole_i32(at: f32) -> i32 {
    (at + 0.5_f32.copysign(at)) as i32
}

/// The nearest whole pixel.
#[inline]
fn whole(at: f32) -> f32 {
    whole_i32(at) as f32
}
