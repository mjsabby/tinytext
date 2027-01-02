//! Font files: where their tables are, and which glyph a character has.

use crate::gvar::{Gvar, normalized};

/// Reads a font from front to back. All numbers in it have their highest byte first.
#[derive(Clone, Copy)]
pub(crate) struct Cursor<'f>(pub &'f [u8]);

impl<'f> Cursor<'f> {
    /// What begins so many bytes into a table.
    pub fn at(table: &'f [u8], at: usize) -> Option<Self> {
        table.get(at..).map(Self)
    }

    pub fn take(&mut self, len: usize) -> Option<&'f [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (taken, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*taken)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.array().map(u8::from_be_bytes)
    }

    pub fn i8(&mut self) -> Option<i8> {
        self.array().map(i8::from_be_bytes)
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn i16(&mut self) -> Option<i16> {
        self.array().map(i16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    /// A number from -2 to 2, in 1/16384.
    pub fn f2dot14(&mut self) -> Option<f32> {
        self.i16().map(|value| f32::from(value) / 16_384.0)
    }

    /// A place in a file, or how long something is.
    pub fn offset(&mut self) -> Option<usize> {
        self.u32()?.try_into().ok()
    }
}

/// The number at a place in a list of them.
pub(crate) fn u16_of(list: &[u8], at: usize) -> Option<u16> {
    Cursor::at(list, at.checked_mul(2)?)?.u16()
}

/// Where something begins and ends, from a list of where each of many begins. `is_long` says how it is written down.
pub(crate) fn range_of(list: &[u8], is_long: bool, at: u16) -> Option<core::ops::Range<usize>> {
    let (at, size) = (usize::from(at), if is_long { 4 } else { 2_usize });
    let mut ends = Cursor::at(list, at.checked_mul(size)?)?;
    let mut next = || if is_long { ends.offset() } else { Some(usize::from(ends.u16()?).saturating_mul(2)) };
    Some(next()?..next()?)
}

/// What says which glyph a character has.
#[derive(Clone, Copy)]
enum Cmap<'f> {
    /// For characters up to U+FFFF.
    Format4(&'f [u8]),
    /// For all.
    Format12(&'f [u8]),
}

impl<'f> Cmap<'f> {
    fn new(table: &'f [u8]) -> Option<Self> {
        let mut records = Cursor::at(table, 2)?;
        let mut found = None;
        for _ in 0..records.u16()? {
            let (platform, encoding, offset) = (records.u16()?, records.u16()?, records.offset()?);
            if !matches!((platform, encoding), (0, 0..=4 | 6) | (3, 1 | 10)) {
                continue;
            }
            let Some(one) = table.get(offset..) else { continue };
            match Cursor(one).u16() {
                Some(4) if found.is_none() => found = Some(Self::Format4(one)),
                Some(12) => return Some(Self::Format12(one)),
                _ => {}
            }
        }
        found
    }

    /// The glyph of a character. Nothing if there is none.
    fn glyph(&self, c: char) -> Option<u16> {
        let glyph = match self {
            Self::Format4(table) => {
                let c = u16::try_from(u32::from(c)).ok()?;
                // Four lists: the last character of each block, the first one, what to add, and where else to look.
                let size = usize::from(Cursor::at(table, 6)?.u16()?) & !1;
                let lasts = table.get(14..)?.get(..size)?;
                let at = first_that(size / 2, |at| u16_of(lasts, at).is_none_or(|last| last >= c));
                let list = |number: usize| Cursor::at(table, number.checked_mul(size)?.checked_add(16)?);
                let first = u16_of(list(1)?.0, at)?;
                let (add, elsewhere) = (u16_of(list(2)?.0, at)?, list(3)?.0);
                let right = usize::from(c.checked_sub(first)?);
                match u16_of(elsewhere, at)? {
                    0 => c.wrapping_add(add),
                    // It is counted from where it says so.
                    far => match u16_of(elsewhere, usize::from(far / 2).checked_add(at)?.checked_add(right)?)? {
                        0 => 0,
                        glyph => glyph.wrapping_add(add),
                    },
                }
            }
            Self::Format12(table) => {
                let c = u32::from(c);
                let mut groups = Cursor::at(table, 12)?;
                let count = groups.offset()?.min(groups.0.len() / 12);
                let group = |at: usize| Cursor::at(groups.0, at.checked_mul(12)?);
                let last = |at| Cursor::at(group(at)?.0, 4)?.u32();
                let mut group = group(first_that(count, |at| last(at).is_none_or(|last| last >= c)))?;
                let (first, last, glyph) = (group.u32()?, group.u32()?, group.u32()?);
                let right = c.checked_sub(first).filter(|_| c <= last)?;
                u16::try_from(glyph.checked_add(right)?).ok()?
            }
        };
        // The first one is the box for what is not there.
        (glyph != 0).then_some(glyph)
    }
}

/// The first of so many for which something is true, if it is for all after that as well. `count` if it is for none.
fn first_that(count: usize, is_true: impl Fn(usize) -> bool) -> usize {
    let (mut from, mut to) = (0, count);
    while from < to {
        let middle = from.midpoint(to);
        if is_true(middle) {
            to = middle;
        } else {
            from = middle.saturating_add(1);
        }
    }
    from
}

/// A font.
#[derive(Clone, Copy)]
pub(crate) struct Font<'f> {
    /// How many units it has to its size.
    pub units_per_em: f32,
    /// How outlines change with the weight, if they do.
    pub gvar: Option<Gvar<'f>>,
    /// Where a weight of 400 and one of 600 are, from -1 to 1.
    pub weights: [f32; 2],
    cmap: Cmap<'f>,
    loca: &'f [u8],
    glyf: &'f [u8],
    is_long: bool,
    glyphs: u16,
}

impl<'f> Font<'f> {
    /// Takes a font, and says what is wrong if it can not. `has_weights` is whether it has to have more than one.
    pub fn new(file: &'f [u8], has_weights: bool) -> Result<Self, &'static str> {
        let version = Cursor(file).u32();
        if !matches!(version, Some(0x0001_0000 | 0x7472_7565)) {
            return Err("this is no TrueType font");
        }
        let find = |tag: &[u8; 4]| -> Option<&'f [u8]> {
            let mut records = Cursor::at(file, 4)?;
            let count = records.u16()?;
            records.take(6)?;
            for _ in 0..count {
                let (name, _, offset, len) = (records.take(4)?, records.u32()?, records.offset()?, records.offset()?);
                if name == tag {
                    return file.get(offset..)?.get(..len);
                }
            }
            None
        };
        let head = find(b"head").ok_or("there is no table head")?;
        let units_per_em = Cursor::at(head, 18).and_then(|mut head| head.u16());
        let units_per_em = units_per_em.filter(|units| (16..=16_384).contains(units)).ok_or("it has no size")?;
        let is_long = match Cursor::at(head, 50).and_then(|mut head| head.u16()) {
            Some(0) => false,
            Some(1) => true,
            _ => return Err("the table head is broken"),
        };
        let maxp = find(b"maxp").and_then(|maxp| Cursor::at(maxp, 4)?.u16());
        let glyphs = maxp.ok_or("there is no table maxp")?;
        let (loca, glyf) = (find(b"loca"), find(b"glyf"));
        let (Some(loca), Some(glyf)) = (loca, glyf) else { return Err("there are no TrueType outlines") };
        let needed = usize::from(glyphs).saturating_add(1).saturating_mul(if is_long { 4 } else { 2 });
        if loca.len() < needed {
            return Err("the table loca is too short");
        }
        let cmap = find(b"cmap").and_then(Cmap::new).ok_or("it does not say which characters it has")?;
        let (mut gvar, mut weights) = (None, [0.0; 2]);
        if has_weights {
            let fvar = find(b"fvar").ok_or("it has only one weight")?;
            let avar = find(b"avar");
            let at = |weight| normalized(fvar, avar, weight);
            weights = at(400.0)
                .zip(at(600.0))
                .ok_or("it does not have all weights from 400 to 600, or not only those")?
                .into();
            gvar = find(b"gvar").and_then(|gvar| Gvar::new(gvar, glyphs));
            if gvar.is_none() {
                return Err("it does not say how its weights differ");
            }
        }
        Ok(Self { units_per_em: units_per_em.into(), gvar, weights, cmap, loca, glyf, is_long, glyphs })
    }

    /// The glyph of a character. Nothing if there is none.
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.cmap.glyph(c)
    }

    /// The outline of a glyph, as it is in the file. It is empty if there is nothing to see.
    pub fn outline(&self, glyph: u16) -> Option<&'f [u8]> {
        let range = range_of(self.loca, self.is_long, glyph).filter(|_| glyph < self.glyphs)?;
        self.glyf.get(range)
    }
}
