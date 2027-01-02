//! The outlines of glyphs, as points that are joined by lines and curves.

use crate::sfnt::{Cursor, Font};

/// No glyph may have more points than this, with all that it is made of. Those of the three fonts have 440 at most.
pub(crate) const MOST_POINTS: usize = 512;
/// How deep a glyph may be made of others that are made of others. In the three fonts they are not.
const DEEPEST: u8 = 6;
/// How many others a glyph may be made of, all in all.
const MOST_PARTS: u8 = 64;

// What is said of a point.
const IS_ON: u8 = 0x01;
const X_IS_SHORT: u8 = 0x02;
const Y_IS_SHORT: u8 = 0x04;
const REPEATS: u8 = 0x08;
/// That it is where the last one was or, if it is short, that it is not left of that or below it.
const X_IS_SAME: u8 = 0x10;
const Y_IS_SAME: u8 = 0x20;

// What is said of a part.
const IS_WIDE: u16 = 0x0001;
const IS_OFFSET: u16 = 0x0002;
const HAS_SCALE: u16 = 0x0008;
const HAS_MORE: u16 = 0x0020;
const HAS_TWO_SCALES: u16 = 0x0040;
const HAS_MATRIX: u16 = 0x0080;
const OFFSET_IS_SCALED: u16 = 0x0800;

/// A point of an outline, to the right and up.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Point {
    /// Where the font has it.
    pub from: [i16; 2],
    /// Where it is, at its weight and as a part of its glyph.
    pub to: [f32; 2],
    /// How far it moves towards another weight, if that is said of it.
    pub moved: Option<[i16; 2]>,
    /// Whether the outline goes through it, and is not only drawn towards it.
    pub is_on: bool,
    /// Whether it is the last one of its contour.
    pub is_last: bool,
}

/// All points of a glyph.
pub(crate) struct Outline {
    points: [Point; MOST_POINTS],
    len: usize,
    /// How many more parts there may be.
    parts: u8,
}

impl Outline {
    pub const fn new() -> Self {
        let point = Point { from: [0; 2], to: [0.0; 2], moved: None, is_on: false, is_last: false };
        Self { points: [point; MOST_POINTS], len: 0, parts: 0 }
    }

    pub fn points(&self) -> &[Point] {
        self.points.get(..self.len).unwrap_or_default()
    }

    /// Puts all points elsewhere.
    pub fn map(&mut self, to: impl Fn([f32; 2]) -> [f32; 2]) {
        self.map_from(0, to);
    }

    fn map_from(&mut self, first: usize, to: impl Fn([f32; 2]) -> [f32; 2]) {
        let points = self.points.get_mut(first..self.len).unwrap_or_default();
        points.iter_mut().for_each(|point| point.to = to(point.to));
    }

    /// Takes the outline of a glyph at a weight, in the units of its font. Nothing if it makes no sense, or has too many points.
    pub fn load(&mut self, font: &Font<'_>, glyph: u16, weight: f32) -> Option<()> {
        (self.len, self.parts) = (0, MOST_PARTS);
        self.add(font, glyph, weight, 0)
    }

    fn add(&mut self, font: &Font<'_>, glyph: u16, weight: f32, depth: u8) -> Option<()> {
        let mut data = Cursor(font.outline(glyph)?);
        if data.0.is_empty() {
            return Some(());
        }
        let contours = data.i16()?;
        // How far it reaches. That is not so at another weight.
        data.take(8)?;
        match usize::try_from(contours) {
            Ok(contours) => self.add_points(font, glyph, weight, contours, data),
            Err(_) => self.add_parts(font, glyph, weight, depth, data),
        }
    }

    /// Adds a glyph that has points.
    fn add_points(
        &mut self,
        font: &Font<'_>,
        glyph: u16,
        weight: f32,
        contours: usize,
        mut data: Cursor<'_>,
    ) -> Option<()> {
        let mut lasts = Cursor(data.take(contours.checked_mul(2)?)?);
        let Some(last) = contours.checked_sub(1).and_then(|last| Cursor::at(lasts.0, last.checked_mul(2)?)?.u16())
        else {
            return Some(());
        };
        let hints = data.u16()?;
        data.take(hints.into())?;

        let end = self.len.checked_add(usize::from(last))?.checked_add(1)?;
        let points = self.points.get_mut(self.len..end)?;
        // What is said of them stands in `moved` until it is known where they are.
        let (mut said, mut times) = (0, 0_u16);
        for point in &mut *points {
            if times == 0 {
                said = data.u8()?;
                times = if said & REPEATS != 0 { u16::from(data.u8()?).saturating_add(1) } else { 1 };
            }
            times = times.saturating_sub(1);
            *point = Point {
                from: [0; 2],
                to: [0.0; 2],
                moved: Some([said.into(), 0]),
                is_on: said & IS_ON != 0,
                is_last: false,
            };
        }
        let mut before = None;
        while let Some(last) = lasts.u16() {
            if before.is_some_and(|before| before >= last) {
                return None;
            }
            points.get_mut(usize::from(last))?.is_last = true;
            before = Some(last);
        }
        for (axis, is_short, is_same) in [(0, X_IS_SHORT, X_IS_SAME), (1, Y_IS_SHORT, Y_IS_SAME)] {
            let mut at = 0_i16;
            for point in &mut *points {
                let said = point.moved.map_or(0, |[said, _]| said);
                let is = |what: u8| said & i16::from(what) != 0;
                let step = match (is(is_short), is(is_same)) {
                    (true, true) => data.u8()?.into(),
                    (true, false) => i16::from(data.u8()?).saturating_neg(),
                    (false, true) => 0,
                    (false, false) => data.i16()?,
                };
                at = at.checked_add(step)?;
                *point.from.get_mut(axis)? = at;
                *point.to.get_mut(axis)? = at.into();
            }
        }
        if weight != 0.0
            && let Some(gvar) = &font.gvar
        {
            gvar.apply(glyph, weight, points)?;
        }
        self.len = end;
        Some(())
    }

    /// Adds a glyph that is made of others.
    fn add_parts(&mut self, font: &Font<'_>, glyph: u16, weight: f32, depth: u8, data: Cursor<'_>) -> Option<()> {
        let gvar = font.gvar.as_ref().filter(|_| weight != 0.0);
        let mut count = 0_usize;
        if gvar.is_some() {
            let mut parts = Parts { data, is_done: false };
            while !parts.is_done {
                parts.next()?;
                count = count.checked_add(1)?;
            }
        }
        let depth = depth.checked_add(1).filter(|depth| *depth <= DEEPEST)?;
        let mut parts = Parts { data, is_done: false };
        let mut number = 0_usize;
        while !parts.is_done {
            let Part { glyph: part, matrix: [xx, yx, xy, yy], mut offset } = parts.next()?;
            self.parts = self.parts.checked_sub(1)?;
            if let Some(gvar) = gvar {
                let [right, up] = gvar.part(glyph, weight, count, number)?;
                offset = [offset[0] + right, offset[1] + up];
            }
            let first = self.len;
            self.add(font, part, weight, depth)?;
            self.map_from(first, |[x, y]| [xx * x + xy * y + offset[0], yx * x + yy * y + offset[1]]);
            number = number.checked_add(1)?;
        }
        Some(())
    }
}

/// A glyph that another one is made of.
struct Part {
    glyph: u16,
    /// What is to the right of what was to the right, and up of that, and then the same for what was up.
    matrix: [f32; 4],
    offset: [f32; 2],
}

struct Parts<'f> {
    data: Cursor<'f>,
    is_done: bool,
}

impl Parts<'_> {
    /// Nothing if the data ends, or if something is said of a part that is in none of the three fonts: that it goes where two points meet, or is moved
    /// before it is scaled.
    fn next(&mut self) -> Option<Part> {
        let data = &mut self.data;
        let (said, glyph) = (data.u16()?, data.u16()?);
        let is = |what: u16| said & what != 0;
        self.is_done = !is(HAS_MORE);
        if !is(IS_OFFSET) || is(OFFSET_IS_SCALED) {
            return None;
        }
        let mut side = || if is(IS_WIDE) { data.i16().map(f32::from) } else { data.i8().map(f32::from) };
        let offset = [side()?, side()?];
        let matrix = if is(HAS_SCALE) {
            let scale = data.f2dot14()?;
            [scale, 0.0, 0.0, scale]
        } else if is(HAS_TWO_SCALES) {
            [data.f2dot14()?, 0.0, 0.0, data.f2dot14()?]
        } else if is(HAS_MATRIX) {
            [data.f2dot14()?, data.f2dot14()?, data.f2dot14()?, data.f2dot14()?]
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        Some(Part { glyph, matrix, offset })
    }
}

/// A line from one point to another, or a curve that is drawn towards a third.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stroke {
    pub from: [f32; 2],
    pub towards: Option<[f32; 2]>,
    pub to: [f32; 2],
}

/// Calls `each` with all lines and curves of an outline. Each contour ends where it began.
pub(crate) fn strokes(points: &[Point], mut each: impl FnMut(Stroke)) {
    let middle = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    for contour in points.split_inclusive(|point| point.is_last) {
        // There is nothing inside of a point or a line.
        let ([first, .., last], 3..) = (contour, contour.len()) else { continue };
        let start = match (first.is_on, last.is_on) {
            (true, _) => first.to,
            (false, true) => last.to,
            // Between two that it is drawn towards it goes through the middle.
            (false, false) => middle(first.to, last.to),
        };
        let (mut from, mut towards) = (start, None);
        for point in contour.get(usize::from(first.is_on)..).unwrap_or_default() {
            if point.is_on {
                each(Stroke { from, towards: towards.take(), to: point.to });
                from = point.to;
            } else if let Some(before) = towards.replace(point.to) {
                let to = middle(before, point.to);
                each(Stroke { from, towards: Some(before), to });
                from = to;
            }
        }
        each(Stroke { from, towards, to: start });
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn outline(points: &[(f32, f32, bool)]) -> Vec<Stroke> {
        let last = points.len() - 1;
        let point = |(at, &(x, y, is_on)): (usize, &(f32, f32, bool))| Point {
            from: [0; 2],
            to: [x, y],
            moved: None,
            is_on,
            is_last: at == last,
        };
        let (points, mut all) = (points.iter().enumerate().map(point).collect::<Vec<_>>(), vec![]);
        strokes(&points, |stroke| all.push(stroke));
        all
    }

    #[test]
    fn a_contour_goes_through_what_is_between_two_points_it_is_drawn_towards() {
        let corners = [[0.0, 0.0], [0.0, 2.0], [2.0, 2.0], [2.0, 0.0]];
        let middles = [[1.0, 0.0], [0.0, 1.0], [1.0, 2.0], [2.0, 1.0]];
        let round = outline(&corners.map(|[x, y]| (x, y, false)));
        assert_eq!(round.len(), 4);
        for (at, stroke) in round.iter().enumerate() {
            let wanted = Stroke { from: middles[at], towards: Some(corners[at]), to: middles[(at + 1) % 4] };
            assert_eq!(*stroke, wanted);
        }
        // It may begin with one that it is drawn towards, and end with one that it goes through.
        let half = outline(&[(0.0, 2.0, false), (2.0, 2.0, true), (0.0, 0.0, true)]);
        assert_eq!(half[0], Stroke { from: [0.0; 2], towards: Some([0.0, 2.0]), to: [2.0; 2] });
        assert_eq!((half[1].from, half[1].to), ([2.0; 2], [0.0; 2]));
        assert!(half[2..].iter().all(|stroke| stroke.from == stroke.to));
        // Nothing is inside of these.
        assert_eq!(outline(&[(0.0, 0.0, true), (5.0, 5.0, true)]), []);
    }
}
