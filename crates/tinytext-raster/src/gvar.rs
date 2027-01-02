//! How the outlines of a font change with its weight, which is the only thing that they change with.

use crate::glyf::Point;
use crate::sfnt::{Cursor, range_of};

const WEIGHT: u32 = u32::from_be_bytes(*b"wght");

// In what says how many tuples a glyph has.
const HAS_SHARED_POINTS: u16 = 0x8000;
const TUPLE_COUNT: u16 = 0x0fff;
// In what says which tuple it is.
const HAS_OWN_PEAK: u16 = 0x8000;
const HAS_ENDS: u16 = 0x4000;
const HAS_OWN_POINTS: u16 = 0x2000;
const TUPLE_INDEX: u16 = 0x0fff;

/// Besides the points of a glyph there are four that say how wide and high it is.
const MORE_POINTS: usize = 4;

/// Where a weight is between the lightest (-1), the usual one (0) and the boldest (1). Nothing if the font does not have it, or changes with
/// something else as well.
pub(crate) fn normalized(fvar: &[u8], avar: Option<&[u8]>, weight: f32) -> Option<f32> {
    let mut header = Cursor::at(fvar, 4)?;
    let axes = header.u16()?;
    header.u16()?;
    if header.u16()? != 1 {
        return None;
    }
    let mut axis = Cursor::at(fvar, axes.into())?;
    let is_weight = axis.u32()? == WEIGHT;
    let mut fixed = || axis.u32().map(|value| value.cast_signed() as f32 / 65_536.0);
    let (least, usual, most) = (fixed()?, fixed()?, fixed()?);
    if !is_weight || !(least..=most).contains(&weight) || !(least..=most).contains(&usual) {
        return None;
    }
    let side = if weight < usual { usual - least } else { most - usual };
    let at = if side > 0.0 { (weight - usual) / side } else { 0.0 };
    // These stay where they are.
    if at == 0.0 || at.abs() == 1.0 {
        return Some(at);
    }
    let Some(avar) = avar else { return Some(at) };
    let mut map = Cursor::at(avar, 8)?;
    let mut before: Option<[f32; 2]> = None;
    for _ in 0..map.u16()? {
        let [from, to] = [map.f2dot14()?, map.f2dot14()?];
        if at <= from {
            return Some(match before {
                Some([x, y]) if from > x => y + (to - y) * (at - x) / (from - x),
                _ => to,
            });
        }
        before = Some([from, to]);
    }
    Some(at)
}

/// The numbers of some points.
#[derive(Clone, Copy)]
struct Numbers<'f> {
    data: Cursor<'f>,
    /// How many there still are.
    left: u16,
    /// How many of them are next to each other in `data`, and whether each takes two bytes.
    run: u8,
    is_wide: bool,
    last: u16,
}

impl<'f> Numbers<'f> {
    /// Reads how many there are, and goes on behind the last one. Nothing in it if it is all of them.
    fn read(data: &mut Cursor<'f>) -> Option<Option<Self>> {
        let mut left = u16::from(data.u8()?);
        if left & 0x80 != 0 {
            left = (left & 0x7f) << 8 | u16::from(data.u8()?);
        }
        if left == 0 {
            return Some(None);
        }
        let numbers = Self { data: *data, left, run: 0, is_wide: false, last: 0 };
        let mut end = numbers;
        for _ in 0..left {
            end.next()?;
        }
        *data = end.data;
        Some(Some(numbers))
    }

    fn next(&mut self) -> Option<u16> {
        self.left = self.left.checked_sub(1)?;
        if self.run == 0 {
            let control = self.data.u8()?;
            (self.run, self.is_wide) = ((control & 0x7f).saturating_add(1), control & 0x80 != 0);
        }
        self.run = self.run.saturating_sub(1);
        let more = if self.is_wide { self.data.u16()? } else { self.data.u8()?.into() };
        self.last = self.last.checked_add(more)?;
        Some(self.last)
    }
}

/// How far some points move in one direction.
#[derive(Clone, Copy)]
struct Deltas<'f> {
    data: Cursor<'f>,
    control: u8,
    run: u8,
}

impl Deltas<'_> {
    fn next(&mut self) -> Option<i16> {
        if self.run == 0 {
            self.control = self.data.u8()?;
            self.run = (self.control & 0x3f).saturating_add(1);
        }
        self.run = self.run.saturating_sub(1);
        match self.control >> 6 {
            0 => self.data.i8().map(i16::from),
            1 => self.data.i16(),
            2 => Some(0),
            // Nothing in an outline moves that far.
            _ => None,
        }
    }
}

/// How a glyph changes towards one weight.
struct Tuple<'f> {
    /// How much of it there is at the weight that is asked for.
    share: f32,
    /// Nothing if it is all of them.
    numbers: Option<Numbers<'f>>,
    deltas: Deltas<'f>,
}

impl Tuple<'_> {
    /// Calls `each` with the number of each point that moves, and how far it does to the right and up.
    fn for_each(&self, count: usize, mut each: impl FnMut(usize, [i16; 2])) -> Option<()> {
        let (mut numbers, mut right) = (self.numbers, self.deltas);
        let count = numbers.map_or(count, |numbers| numbers.left.into());
        // First all that is to the right, then all that is up.
        let mut up = right;
        for _ in 0..count {
            up.next()?;
        }
        // Whatever comes next begins a run of its own.
        up.run = 0;
        for at in 0..count {
            let number = match &mut numbers {
                Some(numbers) => numbers.next()?.into(),
                None => at,
            };
            each(number, [right.next()?, up.next()?]);
        }
        Some(())
    }
}

/// The table that says so.
#[derive(Clone, Copy)]
pub(crate) struct Gvar<'f> {
    /// The weights that more than one glyph changes towards.
    peaks: &'f [u8],
    offsets: &'f [u8],
    is_long: bool,
    data: &'f [u8],
}

impl<'f> Gvar<'f> {
    pub fn new(table: &'f [u8], glyphs: u16) -> Option<Self> {
        let mut header = Cursor(table);
        let (version, axes) = (header.u32()?, header.u16()?);
        let (peak_count, peaks, count) = (header.u16()?, header.offset()?, header.u16()?);
        let (flags, data) = (header.u16()?, header.offset()?);
        if version >> 16 != 1 || axes != 1 || count != glyphs {
            return None;
        }
        let is_long = flags & 1 != 0;
        let size = usize::from(count).saturating_add(1).saturating_mul(if is_long { 4 } else { 2 });
        let peaks = table.get(peaks..)?.get(..usize::from(peak_count).saturating_mul(2))?;
        Some(Self { peaks, offsets: header.take(size)?, is_long, data: table.get(data..)? })
    }

    /// Calls `each` with all ways in which a glyph changes that have a share in a weight.
    fn tuples(&self, glyph: u16, weight: f32, mut each: impl FnMut(Tuple<'f>) -> Option<()>) -> Option<()> {
        let data = self.data.get(range_of(self.offsets, self.is_long, glyph)?)?;
        if data.is_empty() {
            return Some(());
        }
        let mut headers = Cursor(data);
        let (count, serialized) = (headers.u16()?, headers.u16()?);
        let mut serialized = Cursor::at(data, serialized.into())?;
        let shared = if count & HAS_SHARED_POINTS != 0 { Numbers::read(&mut serialized)? } else { None };
        for _ in 0..count & TUPLE_COUNT {
            let (size, index) = (headers.u16()?, headers.u16()?);
            let peak = if index & HAS_OWN_PEAK != 0 {
                headers.f2dot14()?
            } else {
                Cursor::at(self.peaks, usize::from(index & TUPLE_INDEX).saturating_mul(2))?.f2dot14()?
            };
            let ends = if index & HAS_ENDS != 0 { Some([headers.f2dot14()?, headers.f2dot14()?]) } else { None };
            let mut data = Cursor(serialized.take(size.into())?);
            let share = share(weight, peak, ends);
            if share == 0.0 {
                continue;
            }
            let numbers = if index & HAS_OWN_POINTS != 0 { Numbers::read(&mut data)? } else { shared };
            each(Tuple { share, numbers, deltas: Deltas { data, control: 0, run: 0 } })?;
        }
        Some(())
    }

    /// Moves the points of a glyph to where they are at a weight. They are all of its points, and nothing else.
    pub fn apply(&self, glyph: u16, weight: f32, points: &mut [Point]) -> Option<()> {
        let count = points.len().checked_add(MORE_POINTS)?;
        self.tuples(glyph, weight, |tuple| {
            points.iter_mut().for_each(|point| point.moved = None);
            tuple.for_each(count, |at, delta| {
                if let Some(point) = points.get_mut(at) {
                    point.moved = Some(delta);
                }
            })?;
            for contour in points.split_inclusive_mut(|point| point.is_last) {
                move_contour(contour, tuple.share);
            }
            Some(())
        })
    }

    /// How far a part of a glyph moves that is made of `count` other ones.
    pub fn part(&self, glyph: u16, weight: f32, count: usize, part: usize) -> Option<[f32; 2]> {
        let (count, mut sum) = (count.checked_add(MORE_POINTS)?, [0.0; 2]);
        self.tuples(glyph, weight, |tuple| {
            tuple.for_each(count, |at, delta| {
                if at == part {
                    let [right, up] = delta.map(|delta| f32::from(delta) * tuple.share);
                    sum = [sum[0] + right, sum[1] + up];
                }
            })
        })?;
        Some(sum)
    }
}

/// How much of a change there is at a weight, if it is all there at `peak`, and there is none left at both ends.
fn share(weight: f32, peak: f32, ends: Option<[f32; 2]>) -> f32 {
    if peak == 0.0 || weight == peak {
        return 1.0;
    }
    let [from, to] = ends.unwrap_or([peak.min(0.0), peak.max(0.0)]);
    if weight <= from || weight >= to {
        // Beyond the peak there is nothing if it says nothing else, and that is as far as it goes.
        0.0
    } else if weight < peak {
        (weight - from) / (peak - from)
    } else {
        (to - weight) / (to - peak)
    }
}

/// Moves a contour, of which only some points may say how far. What is between two of those goes along with them.
fn move_contour(points: &mut [Point], share: f32) {
    let count = points.len();
    let Some(first) = points.iter().position(|point| point.moved.is_some()) else { return };
    let after = |at: usize| at.checked_add(1).filter(|next| *next < count).unwrap_or(0);
    // Once around, from one that says so to the next.
    let mut from = first;
    loop {
        let mut to = after(from);
        while points.get(to).is_some_and(|point| point.moved.is_none()) {
            to = after(to);
        }
        let (Some(&one), Some(&other)) = (points.get(from), points.get(to)) else { return };
        let mut at = after(from);
        while at != to {
            if let Some(point) = points.get_mut(at) {
                let [right, up] = [0, 1].map(|axis| between(point.from, one, other, axis));
                point.to = [point.to[0] + right * share, point.to[1] + up * share];
            }
            at = after(at);
        }
        if let (Some(point), Some([right, up])) = (points.get_mut(from), one.moved) {
            point.to = [point.to[0] + f32::from(right) * share, point.to[1] + f32::from(up) * share];
        }
        if to == first {
            return;
        }
        from = to;
    }
}

/// How far a point moves along an axis that is between two others, or beyond both, and was at `at` before.
fn between(at: [i16; 2], one: Point, other: Point, axis: usize) -> f32 {
    let of = |pair: [i16; 2]| pair.get(axis).copied().map_or(0.0, f32::from);
    let end = |point: Point| (of(point.from), point.moved.map_or(0.0, of));
    let (at, one, other) = (of(at), end(one), end(other));
    let (low, high) = if one.0 <= other.0 { (one, other) } else { (other, one) };
    if low.0 == high.0 {
        // There is no saying which of them it goes with.
        if low.1 == high.1 { low.1 } else { 0.0 }
    } else if at <= low.0 {
        low.1
    } else if at >= high.0 {
        high.1
    } else {
        low.1 + (high.1 - low.1) * (at - low.0) / (high.0 - low.0)
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn points(from: &[(i16, Option<i16>)]) -> Vec<Point> {
        let last = from.len() - 1;
        let point = |(at, &(x, moved)): (usize, &(i16, Option<i16>))| Point {
            from: [x, 0],
            to: [x.into(), 0.0],
            moved: moved.map(|x| [x, 0]),
            is_on: true,
            is_last: at == last,
        };
        from.iter().enumerate().map(point).collect()
    }

    fn moved(from: &[(i16, Option<i16>)], share: f32) -> Vec<f32> {
        let mut points = points(from);
        move_contour(&mut points, share);
        points.iter().map(|point| point.to[0]).collect()
    }

    #[test]
    fn points_that_say_nothing_go_along_with_their_neighbours() {
        // Halfway between two, and beyond either. The last one is between the last and the first that say something.
        let all = [(0, Some(10)), (50, None), (100, Some(30)), (120, None), (-20, None)];
        assert_eq!(moved(&all, 1.0), [10.0, 70.0, 130.0, 150.0, -10.0]);
        assert_eq!(moved(&all, 0.5), [5.0, 60.0, 115.0, 135.0, -15.0]);
        // All go along with the only one, and nothing moves without one.
        assert_eq!(moved(&[(0, None), (7, Some(-3)), (9, None)], 1.0), [-3.0, 4.0, 6.0]);
        assert_eq!(moved(&[(0, None), (7, None)], 1.0), [0.0, 7.0]);
        // Two in the same place that do not agree.
        assert_eq!(moved(&[(5, Some(1)), (5, None), (5, Some(2))], 1.0), [6.0, 5.0, 7.0]);
        assert_eq!(moved(&[(5, Some(2)), (8, None), (5, Some(2))], 1.0), [7.0, 10.0, 7.0]);
    }

    #[test]
    fn a_change_has_a_share_that_grows_towards_its_peak() {
        assert_eq!([0.0, 0.25, 0.5, 1.0].map(|at| share(at, 1.0, None)), [0.0, 0.25, 0.5, 1.0]);
        assert_eq!([-0.5, 0.5].map(|at| share(at, -1.0, None)), [0.5, 0.0]);
        let ends = Some([0.25, 1.0]);
        assert_eq!([0.25, 0.375, 0.5, 0.75, 1.0].map(|at| share(at, 0.5, ends)), [0.0, 0.5, 1.0, 0.5, 0.0]);
    }

    #[test]
    fn packed_numbers_and_deltas_are_read_as_they_are_written() {
        // Five numbers: a run of three in a byte each, and one of two in two bytes each.
        let mut data = Cursor(&[5, 2, 1, 2, 3, 0x81, 1, 0, 0, 1, 99]);
        let mut numbers = Numbers::read(&mut data).unwrap().unwrap();
        assert_eq!(data.0, [99]);
        assert_eq!([(); 6].map(|()| numbers.next()), [Some(1), Some(3), Some(6), Some(262), Some(263), None]);
        assert!(Numbers::read(&mut Cursor(&[0])).unwrap().is_none());
        assert!(Numbers::read(&mut Cursor(&[3, 2, 1])).is_none());

        let mut deltas = Deltas { data: Cursor(&[1, 5, 0xfb, 0x81, 0x40, 1, 0, 0xc0]), control: 0, run: 0 };
        let read = [(); 6].map(|()| deltas.next());
        assert_eq!(read, [Some(5), Some(-5), Some(0), Some(0), Some(256), None]);
    }

    #[test]
    fn weights_are_where_the_font_says() {
        let fvar = |axis: &[u8; 4], ends: [u16; 3], count: u8| {
            let mut table = vec![0, 1, 0, 0, 0, 16, 0, 2, 0, count, 0, 20, 0, 0, 0, 0];
            table.extend(axis);
            ends.iter().for_each(|end| table.extend([end.to_be_bytes(), [0; 2]].concat()));
            table
        };
        let all = fvar(b"wght", [100, 400, 900], 1);
        assert_eq!([100.0, 400.0, 650.0, 900.0].map(|at| normalized(&all, None, at)), [-1.0, 0.0, 0.5, 1.0].map(Some));
        assert_eq!(normalized(&all, None, 901.0), None);
        // Half of the way is a quarter of the change.
        let pairs = [-16_384, -16_384, 0, 0, 8_192, 4_096, 16_384, 16_384_i16];
        let mut avar = vec![0, 1, 0, 0, 0, 0, 0, 1, 0, 4];
        avar.extend(pairs.iter().flat_map(|value| value.to_be_bytes()));
        let at = [400.0, 525.0, 650.0, 775.0, 900.0].map(|at| normalized(&all, Some(&avar), at).unwrap());
        assert_eq!(at, [0.0, 0.125, 0.25, 0.625, 1.0]);

        assert_eq!(normalized(&fvar(b"opsz", [100, 400, 900], 1), None, 400.0), None);
        assert_eq!(normalized(&fvar(b"wght", [100, 400, 900], 2), None, 400.0), None);
        assert_eq!(normalized(&all[..30], None, 400.0), None);
        assert_eq!(normalized(&fvar(b"wght", [900, 400, 100], 1), None, 400.0), None);
    }
}
