//! Two large pictures with all letters that were drawn, so that each is drawn only once.

use crate::router::{Cluster, FontFace};

/// How many pixels around a letter are kept clear. Where a picture is made larger or smaller, each pixel takes something of those next to it.
pub const BORDER: u16 = 1;

/// Text is drawn no larger than this. What is to be larger is stretched.
pub(crate) const LARGEST_TEXT: u16 = 256;
const EMOJI_SIZES: [u16; 4] = [32, 64, 128, 256];

/// The heights of shelves are multiples of this, so that letters of about the same height are on the same shelf.
const STEP: u16 = 4;
const SHELVES: usize = 128;

/// How far from where it should be something can be.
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
    /// How far right of the pen the letter begins, without its border. Emoji are put in the middle of their room, whatever this is.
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
    /// What is written has to be there before the quads are drawn, and in the order in which it was written.
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics>;
}

/// The size at which something is drawn into a picture, in pixels. Text is drawn as large as it is seen, and emoji are made smaller from there.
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
    shelves: [Shelf; SHELVES],
    count: usize,
    /// Below the last shelf.
    bottom: u16,
    /// Another number whenever everything in it is thrown away.
    age: u32,
    /// Whether there was no room for something.
    is_full: bool,
}

impl Sheet {
    const fn new() -> Self {
        Self { shelves: [Shelf { y: 0, height: 0, end: 0 }; SHELVES], count: 0, bottom: 0, age: 0, is_full: false }
    }

    fn clear(&mut self) {
        (self.count, self.bottom, self.age, self.is_full) = (0, 0, self.age.wrapping_add(1), false);
    }

    /// Finds room in a picture that is so many pixels wide and high.
    fn place(&mut self, side: u16, w: u16, h: u16) -> Option<(u16, u16)> {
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
            return Some((x, shelf.y));
        }
        let shelf = self.shelves.get_mut(self.count).filter(|_| can_add)?;
        *shelf = Shelf { y: self.bottom, height, end: w };
        (self.count, self.bottom) = (self.count.saturating_add(1), self.bottom.saturating_add(height));
        Some((0, shelf.y))
    }
}

/// What is known of a letter at a size.
#[derive(Clone, Copy)]
struct Entry {
    /// Nothing else has this number. It is 0 if there is nothing here.
    key: u64,
    /// How old the picture was, or [`Atlas::missing_age`] for what can not be drawn. If that is older by now, there is nothing here either.
    age: u32,
    found: Option<RasterMetrics>,
}

/// What came of looking for a letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Drawn(RasterMetrics),
    Missing,
    NoRoom,
}

/// Knows what is where in the two pictures. The pictures themselves are kept by whatever draws them.
///
/// It remembers up to `GLYPHS` letters, where a letter counts once for each size and face. Twice as many as you have at a time is a good
/// number, and it takes about 32 bytes for each. It needs no allocator, and can be a `static`.
///
/// When a picture is full, all of it is thrown away, but nothing of the other one. See [`Atlas::frame`].
pub struct Atlas<const GLYPHS: usize> {
    side: u16,
    mask: Sheet,
    color: Sheet,
    missing_age: u32,
    generation: u64,
    entries: [Entry; GLYPHS],
}

impl<const GLYPHS: usize> Atlas<GLYPHS> {
    /// Two empty pictures, each so many pixels wide and high.
    pub const fn new(side: u16) -> Self {
        let nothing = Entry { key: 0, age: 0, found: None };
        Self {
            side,
            mask: Sheet::new(),
            color: Sheet::new(),
            missing_age: 0,
            generation: 0,
            entries: [nothing; GLYPHS],
        }
    }

    /// How many pixels wide and high each picture is.
    pub fn side(&self) -> u16 {
        self.side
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

    /// Throws those pictures away that had no room for something. Says whether there are any.
    pub(crate) fn clear_full(&mut self) -> bool {
        let full = [&mut self.mask, &mut self.color].into_iter().filter(|sheet| sheet.is_full);
        let cleared = full.map(Sheet::clear).count();
        if cleared > 0 {
            self.generation = self.generation.wrapping_add(1);
        }
        cleared > 0
    }

    /// Forgets that there was no room.
    pub(crate) fn forgive_full(&mut self) {
        (self.mask.is_full, self.color.is_full) = (false, false);
    }

    fn sheet(&mut self, kind: AtlasKind) -> &mut Sheet {
        match kind {
            AtlasKind::MaskR8 => &mut self.mask,
            AtlasKind::ColorRgba => &mut self.color,
        }
    }

    fn is_current(&self, entry: &Entry) -> bool {
        let age = match entry.found.map(|found| found.slot.kind) {
            Some(AtlasKind::MaskR8) => self.mask.age,
            Some(AtlasKind::ColorRgba) => self.color.age,
            None => self.missing_age,
        };
        entry.key != 0 && entry.age == age
    }

    /// Where a letter is in the pictures. If it is in neither, it is drawn.
    pub(crate) fn find(&mut self, cluster: &Cluster<'_>, size: u16, backend: &mut dyn GlyphBackend) -> Found {
        let key = u64::from(cluster.glyph) << 32 | u64::from(size) << 8 | cluster.face as u64;
        let mut free = None;
        for at in places::<GLYPHS>(key) {
            let Some(entry) = self.entries.get(at) else { break };
            if !self.is_current(entry) {
                free = free.or(Some(at));
                if entry.key == 0 {
                    break;
                }
            } else if entry.key == key {
                return entry.found.map_or(Found::Missing, Found::Drawn);
            }
        }
        let Some(free) = free else {
            // There is room in the pictures, but not for knowing what is in them.
            (self.mask.is_full, self.color.is_full) = (true, true);
            return Found::NoRoom;
        };
        let (side, mut failed_kind) = (self.side, None);
        let found = backend.rasterize_into_atlas(cluster.face, cluster.text, size, &mut |kind, w, h| {
            let border = BORDER.saturating_mul(2);
            let (w, h) = (w.checked_add(border)?, h.checked_add(border)?);
            if w > side || h > side {
                // There never will be room for this, so it is as if it could not be drawn.
                return None;
            }
            let at = self.sheet(kind).place(side, w, h);
            failed_kind = if at.is_none() { Some(kind) } else { failed_kind };
            at.map(|(x, y)| AtlasSlot { kind, x, y, w, h })
        });
        if let (None, Some(kind)) = (found, failed_kind) {
            self.sheet(kind).is_full = true;
            return Found::NoRoom;
        }
        let age = found.map_or(self.missing_age, |found| self.sheet(found.slot.kind).age);
        if let Some(entry) = self.entries.get_mut(free) {
            *entry = Entry { key, age, found };
        }
        found.map_or(Found::Missing, Found::Drawn)
    }
}

/// Where something may be among so many.
fn places<const GLYPHS: usize>(key: u64) -> impl Iterator<Item = usize> {
    let first = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) as usize;
    (0..REACH.min(GLYPHS)).filter_map(move |step| first.wrapping_add(step).checked_rem(GLYPHS))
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
        let (mut sheet, mut dice, mut taken) = (Sheet::new(), 7_u64, vec![false; 256 * 256]);
        let mut roll = |below: u64| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % below) as u16
        };
        let (mut placed, mut area) = (0, 0);
        loop {
            let (w, h) = (3 + roll(20), 3 + roll(24));
            let Some((x, y)) = sheet.place(256, w, h) else { break };
            assert!(x + w <= 256 && y + h <= 256);
            for at in (y..y + h).flat_map(|y| (x..x + w).map(move |x| usize::from(y) * 256 + usize::from(x))) {
                assert!(!std::mem::replace(&mut taken[at], true));
            }
            (placed, area) = (placed + 1, area + usize::from(w) * usize::from(h));
        }
        assert!(placed > 200 && area > 256 * 256 * 6 / 10, "{placed} letters take {area}");
        sheet.clear();
        assert_eq!(sheet.place(256, 256, 256), Some((0, 0)));
        assert_eq!(sheet.place(256, 1, 1), None);
    }
}
