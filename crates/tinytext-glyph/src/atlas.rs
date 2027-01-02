//! Two large pictures with all letters that were drawn, so that each is drawn only once.

use crate::router::FontFace;

/// How many pixels around a letter are kept clear. Where a picture is made larger or smaller, each pixel takes something of those next to it.
pub const BORDER: u16 = 1;

/// Text is drawn no larger than this. What is to be larger is stretched.
pub(crate) const LARGEST_TEXT: u16 = 256;
const EMOJI_SIZES: [u16; 4] = [32, 64, 128, 256];

/// The heights of shelves are multiples of this, so that letters of about the same height are on the same shelf.
const STEP: u16 = 4;
/// As many as it takes to fill 4096 pixels with the text of a dense screen.
const SHELVES: usize = 256;

/// How far from either place where it should be something can be.
const REACH: usize = 32;

/// One of the two pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AtlasKind {
    /// A byte for each pixel, for how much of it is covered. Text goes here.
    MaskR8,
    /// Colours that are multiplied with their alpha. Emoji go here.
    ColorRgba,
}

/// A part of a picture that is for one letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasSlot {
    /// Which picture.
    pub kind: AtlasKind,
    /// Its left edge.
    pub x: u16,
    /// Its top edge.
    pub y: u16,
    /// Its width, with a [`BORDER`] on both sides.
    pub w: u16,
    /// Its height, with a [`BORDER`] above and below.
    pub h: u16,
}

/// Where a letter was drawn, and where it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RasterMetrics {
    /// What `alloc` gave.
    pub slot: AtlasSlot,
    /// How far right of the pen the letter begins, without its border and with its `shift`. Emoji are put in the middle of their room, whatever
    /// this is.
    pub bearing_x: i16,
    /// How far above the baseline the letter begins, without its border.
    pub bearing_y: i16,
}

/// Draws letters into the two pictures. There is one of these for each platform.
pub trait GlyphBackend {
    /// Draws a letter that is in neither picture yet.
    ///
    /// Find out how many pixels it takes, and ask `alloc` for as many. It gives a slot that is larger by a [`BORDER`] on each side. Write all of
    /// that slot: the letter in its middle, and nothing around it, as there may be something else there from before. If `alloc` gives nothing,
    /// give back nothing as well (`alloc(kind, w, h)?`). There may be room in a moment, and you are asked again.
    ///
    /// If you can not draw the letter, give back nothing without having asked. You are not asked for it again until
    /// [`Atlas::forget_missing`].
    ///
    /// `shift` is how far right of a whole pixel the letter begins: 0, 0.25, 0.5 or 0.75. Draw it there, and count that in when you find out which
    /// pixels it takes. It is for small letters, which would be too close to one neighbour and too far from the other on whole pixels.
    ///
    /// What is written has to be there before the quads are drawn, and in the order in which it was written.
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics>;

    /// Everything in one of the pictures has just been thrown away, in the middle of [`Atlas::frame`]. What is asked for next may go where something
    /// else was.
    ///
    /// Nothing has to be done if letters are written to the picture at once. If they wait somewhere, those for this picture can be forgotten.
    /// [`Atlas::clear`] does not call this, as it knows of no backend.
    fn on_atlas_reset(&mut self, _kind: AtlasKind) {}
}

/// The size at which something is drawn into a picture, in pixels. Text is drawn as large as it is seen, and emoji are made smaller from there.
#[inline]
pub(crate) fn size_in_atlas(face: FontFace, size: f32) -> u16 {
    if face == FontFace::Emoji {
        return EMOJI_SIZES.into_iter().find(|large| f32::from(*large) >= size).unwrap_or(LARGEST_TEXT);
    }
    ((size + 0.5) as u16).clamp(1, LARGEST_TEXT)
}

/// Letters of about the same height next to each other.
#[derive(Clone, Copy)]
struct Shelf {
    y: u16,
    height: u16,
    /// Up to where there is something on it.
    end: u16,
}

/// What is where in one picture.
struct Sheet {
    /// How many pixels wide and high it is.
    side: u16,
    shelves: [Shelf; SHELVES],
    count: usize,
    /// Below the last shelf.
    bottom: u16,
    /// Another number whenever everything in it is thrown away.
    age: u32,
    /// Another number whenever there may be room for what there was none for.
    room_age: u32,
    /// How many pixels are taken, by whatever it is.
    taken: u32,
    /// How many of them are for what has been asked for since [`Sheet::begin`].
    seen: u32,
    /// How many more it would take for what there was no room for.
    lacking: u32,
    /// Whether what is on the screen takes all of it, or nearly so.
    is_small: bool,
}

impl Sheet {
    const fn new(side: u16) -> Self {
        Self {
            side,
            shelves: [Shelf { y: 0, height: 0, end: 0 }; SHELVES],
            count: 0,
            bottom: 0,
            age: 0,
            room_age: 0,
            taken: 0,
            seen: 0,
            lacking: 0,
            is_small: false,
        }
    }

    fn clear(&mut self) {
        (self.count, self.bottom, self.taken) = (0, 0, 0);
        (self.age, self.room_age) = (self.age.wrapping_add(1), self.room_age.wrapping_add(1));
        self.begin();
    }

    /// Nothing has been asked for yet.
    fn begin(&mut self) {
        (self.seen, self.lacking) = (0, 0);
    }

    fn grow(&mut self, side: u16) {
        (self.side, self.room_age, self.is_small) = (self.side.max(side), self.room_age.wrapping_add(1), false);
        self.begin();
    }

    /// There is no room for something.
    fn lack(&mut self, w: u16, h: u16) {
        if w.max(h) > self.side {
            // However empty it is.
            self.is_small = true;
        } else {
            self.lacking = self.lacking.saturating_add(area(w, h));
        }
    }

    /// Throws everything away if there was no room for something and that is of help. Says whether it did.
    ///
    /// It is if what nobody asked for takes as much as is lacking. If that is not enough, it still is if it is a good part of the picture, as
    /// there is something else on the screen then. What it must never do is to throw the same letters away in each frame, only to draw them again:
    /// afterwards there is nothing that nobody asked for, and it does nothing until there is.
    fn make_room(&mut self) -> bool {
        if self.lacking == 0 {
            return false;
        }
        let unseen = self.taken.saturating_sub(self.seen);
        // It would be full again before long.
        self.is_small |= self.seen.saturating_add(self.lacking) > self.taken.saturating_sub(self.taken / 4);
        let helps = self.lacking <= unseen || unseen > self.taken / 4;
        if helps {
            self.clear();
        }
        helps
    }

    /// Finds room for something that is so many pixels wide and high.
    fn place(&mut self, w: u16, h: u16) -> Option<(u16, u16)> {
        let side = self.side;
        if w > side {
            return None;
        }
        let fits = |shelf: &&mut Shelf| shelf.height >= h && side.saturating_sub(shelf.end) >= w;
        let best = self.shelves.iter_mut().take(self.count).filter(fits).min_by_key(|shelf| shelf.height);
        let height = h.checked_next_multiple_of(STEP).unwrap_or(h).min(side.saturating_sub(self.bottom));
        let can_add = height >= h && self.count < SHELVES;
        if let Some(shelf) = best
            // Do not waste a high shelf on something small while there is room for another.
            && (!can_add || shelf.height <= h.saturating_add(h / 2).saturating_add(STEP))
        {
            let x = shelf.end;
            shelf.end = x.saturating_add(w);
            self.taken = self.taken.saturating_add(area(w, h));
            return Some((x, shelf.y));
        }
        let shelf = self.shelves.get_mut(self.count).filter(|_| can_add)?;
        *shelf = Shelf { y: self.bottom, height, end: w };
        (self.count, self.bottom) = (self.count.saturating_add(1), self.bottom.saturating_add(height));
        self.taken = self.taken.saturating_add(area(w, h));
        Some((0, shelf.y))
    }
}

fn area(w: u16, h: u16) -> u32 {
    u32::from(w).saturating_mul(h.into())
}

/// Where a letter is in a picture and where it goes, as a quad has it: without its border, and with everything in the order that it is copied in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    /// How far right of the pen it begins and how far below the baseline, and how wide and high it is.
    pub place: [i16; 4],
    /// Its top-left corner in the picture.
    pub corner: [u16; 2],
    pub kind: AtlasKind,
}

impl Placed {
    fn new(found: RasterMetrics) -> Self {
        let AtlasSlot { kind, x, y, w, h } = found.slot;
        // No picture is so large that a letter could be larger than this.
        let [w, h] =
            [w, h].map(|side| i16::try_from(side.saturating_sub(BORDER.saturating_mul(2))).unwrap_or(i16::MAX));
        Self {
            place: [found.bearing_x, found.bearing_y.saturating_neg(), w, h],
            corner: [x, y].map(|at| at.saturating_add(BORDER)),
            kind,
        }
    }

    /// Its width and height.
    #[inline]
    pub fn size(&self) -> [u16; 2] {
        let [_, _, w, h] = self.place;
        [w as u16, h as u16]
    }

    /// How many pixels it takes, with its border.
    #[inline]
    fn area(&self) -> u32 {
        // It is less than 2^15 each way, and so this is never too large.
        let [w, h] = self.size().map(|side| u32::from(side).wrapping_add(u32::from(BORDER).wrapping_mul(2)));
        w.wrapping_mul(h)
    }
}

/// What is known of a letter.
#[derive(Clone, Copy)]
enum Known {
    Drawn(Placed),
    Missing,
    /// There was no room for it, and how much it takes.
    NoRoom(AtlasKind, u16, u16),
}

/// What is known of a letter at a size.
#[derive(Clone, Copy)]
struct Entry {
    /// Nothing else has this number. It is 0 if there is nothing here.
    key: u64,
    /// What [`Atlas::age_of`] was. If that is another number by now, there is nothing here either.
    age: u32,
    /// When it was asked for last. See [`Atlas::pass`].
    seen: u32,
    known: Known,
}

const _: () = assert!(size_of::<Entry>() == 32);

/// What came of looking for a letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Drawn(Placed),
    Missing,
    NoRoom,
}

/// Knows what is where in the two pictures. The pictures themselves are kept by whatever draws them.
///
/// It remembers up to `GLYPHS` letters, and takes 32 bytes for each. It needs no allocator, and can be a `static`.
///
/// A letter counts once for each face and size, and up to four times if it is 18 pixels high or less, as it is drawn at up to four places between
/// two pixels. A screen full of tables has one or two thousand of those, and twice as many is a good number. If there are more than it can remember,
/// those that were not seen for longest give way, and the pictures stay as they are.
///
/// When a picture is full, all of it is thrown away, but nothing of the other one. See [`Atlas::frame`].
pub struct Atlas<const GLYPHS: usize> {
    mask: Sheet,
    color: Sheet,
    missing_age: u32,
    generation: u64,
    /// Another number each time that a frame is gone through.
    pass: u32,
    entries: [Entry; GLYPHS],
}

impl<const GLYPHS: usize> Atlas<GLYPHS> {
    /// Two empty pictures, each so many pixels wide and high.
    pub const fn new(side: u16) -> Self {
        let nothing = Entry { key: 0, age: 0, seen: 0, known: Known::Missing };
        Self {
            mask: Sheet::new(side),
            color: Sheet::new(side),
            missing_age: 0,
            generation: 0,
            pass: 1,
            entries: [nothing; GLYPHS],
        }
    }

    /// How many pixels wide and high a picture is.
    pub fn side(&self, kind: AtlasKind) -> u16 {
        match kind {
            AtlasKind::MaskR8 => self.mask.side,
            AtlasKind::ColorRgba => self.color.side,
        }
    }

    /// Another number whenever letters are no longer where they were. Quads from before that are of no use then.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Throws everything away, for when the pictures are lost.
    pub fn clear(&mut self) {
        self.mask.clear();
        self.color.clear();
        self.forget_missing();
        self.generation = self.generation.wrapping_add(1);
    }

    /// Asks again for letters that could not be drawn. Call this when a font has been loaded, and draw anew.
    pub fn forget_missing(&mut self) {
        self.missing_age = self.missing_age.wrapping_add(1);
    }

    /// Which picture was too small for the last frame, and how large it should be: twice as large as it is, but no larger than `limit`.
    ///
    /// Something was left out then, or would be before long. Nothing comes of this if there is no such picture, or if it is as large as `limit`
    /// already. What to do about it is to make the picture larger, and to draw the frame again:
    ///
    /// ```
    /// # use tinytext_glyph::{Atlas, AtlasKind, Drawn};
    /// # fn frame(atlas: &mut Atlas<256>) -> Drawn { Drawn::default() }
    /// # fn make_larger(kind: AtlasKind, side: u16) {}
    /// # let mut atlas = Atlas::<256>::new(1024);
    /// let mut drawn = frame(&mut atlas);
    /// while let Some((kind, side)) = atlas.too_small(4096) {
    ///     make_larger(kind, side); // A new picture, with the old one in its top-left corner.
    ///     atlas.grow(kind, side);
    ///     drawn = frame(&mut atlas);
    /// }
    /// ```
    pub fn too_small(&self, limit: u16) -> Option<(AtlasKind, u16)> {
        let sheets = [(AtlasKind::MaskR8, &self.mask), (AtlasKind::ColorRgba, &self.color)];
        let small = |(_, sheet): &(AtlasKind, &Sheet)| (sheet.is_small || sheet.lacking > 0) && sheet.side < limit;
        sheets.into_iter().find(small).map(|(kind, sheet)| (kind, sheet.side.max(1).saturating_mul(2).min(limit)))
    }

    /// Says that a picture is larger now. It never gets smaller.
    ///
    /// All letters are where they were, and so are the quads that show them. So copy what is in the old picture to the same place in the new one,
    /// or call [`Atlas::clear`] as well if you can not. What is right of it and below has not been written yet.
    pub fn grow(&mut self, kind: AtlasKind, side: u16) {
        self.sheet(kind).grow(side);
    }

    /// A frame begins. What was too small for the last one may do for this one.
    pub(crate) fn begin_frame(&mut self) {
        (self.mask.is_small, self.color.is_small) = (false, false);
    }

    /// Nothing has been asked for yet.
    pub(crate) fn begin_pass(&mut self) {
        self.mask.begin();
        self.color.begin();
        self.pass = self.pass.wrapping_add(1);
    }

    /// Throws those pictures away that had no room for something, if that is of help. Says whether there are any, and the pass has to be done anew.
    pub(crate) fn make_room(&mut self, backend: &mut dyn GlyphBackend) -> bool {
        let mut made = false;
        for kind in [AtlasKind::MaskR8, AtlasKind::ColorRgba] {
            if self.sheet(kind).make_room() {
                backend.on_atlas_reset(kind);
                made = true;
            }
        }
        if made {
            self.generation = self.generation.wrapping_add(1);
        }
        made
    }

    fn sheet(&mut self, kind: AtlasKind) -> &mut Sheet {
        match kind {
            AtlasKind::MaskR8 => &mut self.mask,
            AtlasKind::ColorRgba => &mut self.color,
        }
    }

    /// Until this is another number, what is known is right.
    fn age_of(&self, known: Known) -> u32 {
        match known {
            Known::Drawn(Placed { kind: AtlasKind::MaskR8, .. }) => self.mask.age,
            Known::Drawn(_) => self.color.age,
            Known::NoRoom(AtlasKind::MaskR8, ..) => self.mask.room_age,
            Known::NoRoom(..) => self.color.room_age,
            Known::Missing => self.missing_age,
        }
    }

    /// What [`Atlas::find_fast`] has to be told, which stays the same for a whole pass.
    #[inline]
    pub(crate) fn now(&self) -> (u32, u32) {
        (self.mask.age, self.pass)
    }

    /// Where a letter of text is, if it is at the first place that it may be at. Most are, and for all others there is [`Atlas::find_glyph`].
    #[inline(always)]
    pub(crate) fn find_fast(&mut self, key: u64, (mask_age, pass): (u32, u32)) -> Option<&Placed> {
        let at = ((key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) as usize).checked_rem(GLYPHS)?;
        let Entry { key: other, age, seen, known } = self.entries.get_mut(at)?;
        let Known::Drawn(found @ Placed { kind: AtlasKind::MaskR8, .. }) = known else { return None };
        if *other != key || *age != mask_age {
            return None;
        }
        if *seen != pass {
            // The same as in `ask_first`. Much of what is on a screen is there only once.
            *seen = pass;
            self.mask.seen = self.mask.seen.saturating_add(found.area());
        }
        Some(found)
    }

    /// Where a letter is in the pictures. If it is in neither, it is drawn.
    #[inline(never)]
    pub(crate) fn find_glyph(
        &mut self,
        face: FontFace,
        glyph: u32,
        text: &str,
        size: u16,
        quarters: u8,
        backend: &mut dyn GlyphBackend,
    ) -> Found {
        if GLYPHS == 0 {
            return Found::NoRoom;
        }
        let key = u64::from(glyph) << 32 | u64::from(size) << 8 | u64::from(quarters & 3) << 4 | u64::from(face as u8);
        let steps = REACH.min(GLYPHS);
        let first = ((key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) as usize).checked_rem(GLYPHS).unwrap_or(0);
        let mut at = first;
        let mut rem = steps;
        while rem > 0 {
            if let Some(&Entry { key: other, age, seen, known }) = self.entries.get(at) {
                if other == key {
                    if let Known::Drawn(metrics) = known {
                        let expected = if metrics.kind == AtlasKind::MaskR8 { self.mask.age } else { self.color.age };
                        if age == expected {
                            if seen != self.pass {
                                self.ask_first(at, known);
                            }
                            return Found::Drawn(metrics);
                        }
                    } else if age == self.age_of(known) {
                        return self.ask(at, seen, known);
                    }
                } else if other == 0 {
                    break;
                }
            }
            at = at.wrapping_add(1);
            if at == GLYPHS {
                at = 0;
            }
            rem = rem.wrapping_sub(1);
        }
        self.find_slow(key, face, text, size, quarters, backend)
    }

    /// Second-probe lookup and cold rasterization path.
    #[cold]
    #[inline(never)]
    fn find_slow(
        &mut self,
        key: u64,
        face: FontFace,
        text: &str,
        size: u16,
        quarters: u8,
        backend: &mut dyn GlyphBackend,
    ) -> Found {
        // Check hash 2 only if hash 1 filled its entire probe window without an empty slot.
        let steps = REACH.min(GLYPHS);
        let first1 = ((key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) as usize).checked_rem(GLYPHS).unwrap_or(0);
        let mut check_second = true;
        let mut at = first1;
        for _ in 0..steps {
            if let Some(entry) = self.entries.get(at)
                && entry.key == 0
            {
                check_second = false;
                break;
            }
            at = at.wrapping_add(1);
            if at == GLYPHS {
                at = 0;
            }
        }
        if check_second {
            let mut at = ((key.wrapping_mul(0xc2b2_ae3d_27d4_eb4f) >> 32) as usize).checked_rem(GLYPHS).unwrap_or(0);
            for _ in 0..steps {
                match self.entries.get(at) {
                    Some(&Entry { key: other, age, seen, known }) if other == key && age == self.age_of(known) => {
                        return self.ask(at, seen, known);
                    }
                    Some(entry) if entry.key != 0 => {}
                    _ => break,
                }
                at = at.wrapping_add(1);
                if at == GLYPHS {
                    at = 0;
                }
            }
        }
        // All have been asked for in this pass if there is nothing. The same ones will be in the next, so nobody changes places.
        let Some(at) = self.place_for(key) else { return Found::NoRoom };
        let mut lacking = None;
        let found = backend.rasterize_into_atlas(face, text, size, f32::from(quarters & 3) / 4.0, &mut |kind, w, h| {
            let border = BORDER.saturating_mul(2);
            let (w, h) = (w.saturating_add(border), h.saturating_add(border));
            let place = self.sheet(kind).place(w, h);
            lacking = if place.is_none() { Some(Known::NoRoom(kind, w, h)) } else { lacking };
            place.map(|(x, y)| AtlasSlot { kind, x, y, w, h })
        });
        let known = found.map_or(lacking.unwrap_or(Known::Missing), |found| Known::Drawn(Placed::new(found)));
        let (age, seen) = (self.age_of(known), self.pass.wrapping_sub(2));
        if let Some(entry) = self.entries.get_mut(at) {
            *entry = Entry { key, age, seen, known };
        }
        self.ask(at, seen, known)
    }

    /// Where a letter that is not there can be remembered.
    fn place_for(&self, key: u64) -> Option<usize> {
        let (mut old, mut recent) = (None, None);
        for at in places::<GLYPHS>(key) {
            let entry = self.entries.get(at)?;
            if entry.key == 0 || entry.age != self.age_of(entry.known) {
                return Some(at);
            }
            if entry.seen != self.pass {
                // What was seen in the frame before is likely to be asked for again in this one, and gives way last.
                let spare = if entry.seen == self.pass.wrapping_sub(1) { &mut recent } else { &mut old };
                *spare = spare.or(Some(at));
            }
        }
        old.or(recent)
    }

    /// What is known of a letter that is asked for.
    #[inline]
    fn ask(&mut self, at: usize, seen: u32, known: Known) -> Found {
        if seen != self.pass {
            self.ask_first(at, known);
        }
        match known {
            Known::Drawn(found) => Found::Drawn(found),
            Known::Missing => Found::Missing,
            Known::NoRoom(..) => Found::NoRoom,
        }
    }

    /// Counts a letter in, once in each pass.
    #[cold]
    #[inline(never)]
    fn ask_first(&mut self, at: usize, known: Known) {
        if let Some(entry) = self.entries.get_mut(at) {
            entry.seen = self.pass;
        }
        match known {
            Known::Drawn(found) => {
                let sheet = self.sheet(found.kind);
                sheet.seen = sheet.seen.saturating_add(found.area());
            }
            Known::NoRoom(kind, w, h) => self.sheet(kind).lack(w, h),
            Known::Missing => {}
        }
    }
}

/// Where something may be among so many: next to one place, or next to another if that is too crowded.
fn places<const GLYPHS: usize>(key: u64) -> impl Iterator<Item = usize> {
    let near = move |factor: u64| {
        let mut at = ((key.wrapping_mul(factor) >> 32) as usize).checked_rem(GLYPHS).unwrap_or(0);
        let mut rem = REACH.min(GLYPHS);
        core::iter::from_fn(move || {
            if rem == 0 {
                return None;
            }
            let out = at;
            at = at.wrapping_add(1);
            if at == GLYPHS {
                at = 0;
            }
            rem = rem.wrapping_sub(1);
            Some(out)
        })
    };
    near(0x9e37_79b9_7f4a_7c15).chain(near(0xc2b2_ae3d_27d4_eb4f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_whole_and_emoji_come_in_few() {
        let text = |size| size_in_atlas(FontFace::InterRegular, size);
        assert_eq!([13.4, 13.5, 0.0, -3.0, 9_000.0, f32::NAN].map(text), [13, 14, 1, 1, 256, 1]);
        let emoji = |size| size_in_atlas(FontFace::Emoji, size);
        assert_eq!([1.0, 32.0, 32.1, 100.0, 200.0, 300.0].map(emoji), [32, 32, 64, 128, 256, 256]);
    }

    #[test]
    fn nothing_is_on_top_of_anything_else() {
        let (mut sheet, mut dice, mut taken) = (Sheet::new(256), 7_u64, vec![false; 256 * 256]);
        let mut roll = |below: u64| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % below) as u16
        };
        let (mut placed, mut area) = (0, 0);
        loop {
            let (w, h) = (3 + roll(20), 3 + roll(24));
            let Some((x, y)) = sheet.place(w, h) else { break };
            assert!(x + w <= 256 && y + h <= 256);
            for at in (y..y + h).flat_map(|y| (x..x + w).map(move |x| usize::from(y) * 256 + usize::from(x))) {
                assert!(!std::mem::replace(&mut taken[at], true));
            }
            (placed, area) = (placed + 1, area + usize::from(w) * usize::from(h));
        }
        assert!(placed > 200 && area > 256 * 256 * 6 / 10, "{placed} letters take {area}");
        sheet.clear();
        assert_eq!(sheet.place(256, 256), Some((0, 0)));
        assert_eq!(sheet.place(1, 1), None);
    }
}
