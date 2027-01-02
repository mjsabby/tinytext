//! How much of each pixel an outline covers.
//!
//! Every line adds to the cells that it goes through how much there is right of it, downwards as more and upwards as less. Added up from left to right
//! that is how much of a cell is inside, and it is exact: nothing is sampled. If outlines lie on top of each other, what is inside of two counts twice,
//! so no cell takes more than all of it. Where only the edges of both are in a cell it still gets too much, and cells are smaller than pixels for that.

use crate::glyf::{Point, Stroke, strokes};
use tinytext_glyph::BORDER;

/// Letters are no wider and no higher than this, so that nothing is above 1024 with its border.
pub(crate) const LARGEST_LETTER: u16 = 1022;

/// How many cells are worked on at a time. It has to be enough for a row of pixels of the widest letter, two cells wide and high each.
pub(crate) const CELLS: usize = 4096;

const _: () = assert!(row_len(LARGEST_LETTER as usize, 2) <= CELLS);

/// How far from a curve the lines may be that it is drawn as, in pixels.
const FLATNESS: f32 = 1.0 / 64.0;
/// How many lines a curve is drawn as at most.
const MOST_LINES: u16 = 256;

/// Which pixels a letter takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bounds {
    /// How far right of the pen they begin.
    pub left: i16,
    /// How far above the baseline they begin.
    pub above: i16,
    pub w: u16,
    pub h: u16,
}

impl Bounds {
    /// All pixels that an outline touches. Nothing if there are none, or too many.
    pub fn around(points: &[Point]) -> Option<Self> {
        let (mut least, mut most) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        strokes(points, |Stroke { from, towards, to }| {
            for (axis, (least, most)) in least.iter_mut().zip(&mut most).enumerate() {
                let [from, to] = [from, to].map(|point| point.get(axis).copied().unwrap_or(0.0));
                let (low, high) = (from.min(to), from.max(to));
                (*least, *most) = (least.min(low), most.max(high));
                // A curve goes beyond its ends if what it is drawn towards is there.
                if let Some(towards) = towards.and_then(|point| point.get(axis).copied())
                    && !(low..=high).contains(&towards)
                {
                    let farthest = from - (from - towards) * (from - towards) / (from - 2.0 * towards + to);
                    (*least, *most) = (least.min(farthest), most.max(farthest));
                }
            }
        });
        let ([left, below], [right, above]) = (least.map(floor), most.map(|edge| floor(-edge).saturating_neg()));
        let size = |from: i32, to: i32| {
            u16::try_from(to.saturating_sub(from)).ok().filter(|size| (1..=LARGEST_LETTER).contains(size))
        };
        let (w, h) = (size(left, right)?, size(below, above)?);
        Some(Self { left: left.try_into().ok()?, above: above.try_into().ok()?, w, h })
    }

    /// How many bytes the letter takes with the border around it.
    pub fn tile_len(self) -> usize {
        let [w, h] = [self.w, self.h].map(|side| usize::from(side.saturating_add(BORDER.saturating_mul(2))));
        w.saturating_mul(h)
    }
}

/// The next whole number below. There is no such thing without a standard library.
fn floor(x: f32) -> i32 {
    let whole = x as i32;
    if whole as f32 > x { whole.saturating_sub(1) } else { whole }
}

/// How many cells a row of so many pixels takes if each is `side` cells wide and high. There are two more columns at the end, for what is right of a
/// line that is at the last edge.
const fn row_len(w: usize, side: usize) -> usize {
    w.saturating_mul(side).saturating_add(2).saturating_mul(side)
}

/// Writes how much an outline covers of each pixel, from 0 to 255 and with the clear border around them. `may_overlap` is whether parts of it may lie
/// on top of each other.
pub(crate) fn fill(points: &[Point], bounds: Bounds, may_overlap: bool, cells: &mut [f32; CELLS], tile: &mut [u8]) {
    let (w, border) = (usize::from(bounds.w), usize::from(BORDER));
    // A pixel is one cell wide and high, or two or four.
    let bits = match may_overlap {
        false => 0_u32,
        true if row_len(w, 4) <= CELLS => 2,
        true => 1,
    };
    let add_up: fn(&[f32], &mut [u8]) = match bits {
        0 => add_up::<1>,
        1 => add_up::<2>,
        _ => add_up::<4>,
    };
    let side = 1_usize << bits;
    let (row, line) = (row_len(w, side), w.saturating_add(border.saturating_mul(2)));
    // As many rows at a time as there are cells for.
    let rows = CELLS.checked_div(row).unwrap_or(0).max(1);
    tile.fill(0);
    let inside = tile.chunks_exact_mut(line).skip(border).take(bounds.h.into());
    let mut inside = inside.filter_map(|line| line.get_mut(border..)?.get_mut(..w));
    for top in (0..bounds.h).step_by(rows) {
        let rows = rows.min(bounds.h.saturating_sub(top).into());
        let Some(cells) = cells.get_mut(..row.saturating_mul(rows)) else { return };
        cells.fill(0.0);
        let mut band = Band { cells, row, bits, w: w.saturating_mul(side) as f32, h: rows.saturating_mul(side) as f32 };
        let (left, above, side) = (f32::from(bounds.left), f32::from(bounds.above) - f32::from(top), side as f32);
        let place = |[x, y]: [f32; 2]| [(x - left) * side, (above - y) * side];
        strokes(points, |Stroke { from, towards, to }| band.stroke(place(from), towards.map(place), place(to)));
        for (cells, pixels) in cells.chunks_exact(row).zip(&mut inside) {
            add_up(cells, pixels);
        }
    }
}

/// Some rows of pixels that are worked on. Rows of cells that are in the same row of pixels take turns, cell by cell, so that what belongs to a pixel is
/// in one place.
struct Band<'c> {
    cells: &'c mut [f32],
    /// How many cells there are in a row of pixels.
    row: usize,
    /// A pixel is `1 << bits` cells wide and high.
    bits: u32,
    /// How many cells there are from left to right, and from top to bottom.
    w: f32,
    h: f32,
}

impl Band<'_> {
    /// Adds a line or a curve. All is counted in cells, to the right and downwards.
    fn stroke(&mut self, from: [f32; 2], towards: Option<[f32; 2]>, to: [f32; 2]) {
        let Some(towards) = towards else { return self.line(from, to) };
        let ys = [from[1], towards[1], to[1]];
        if ys.iter().all(|y| *y <= 0.0) || ys.iter().all(|y| *y >= self.h) {
            return;
        }
        let bend = [0, 1].map(|axis: usize| {
            let of = |point: [f32; 2]| point.get(axis).copied().unwrap_or(0.0);
            of(from) - 2.0 * of(towards) + of(to)
        });
        // In the middle a curve is a quarter of this from a straight line. Of `n` parts of it each is `n * n` times closer to one.
        let (bend_squared, close) =
            (bend[0] * bend[0] + bend[1] * bend[1], 4.0 * FLATNESS * (1_u32 << self.bits) as f32);
        let is_close = |lines: &u16| {
            let far = f32::from(*lines) * f32::from(*lines) * close;
            far * far >= bend_squared
        };
        let lines = (1..MOST_LINES).find(is_close).unwrap_or(MOST_LINES);
        let (step, mut last) = (1.0 / f32::from(lines), from);
        for line in 1..lines {
            let t = f32::from(line) * step;
            let at = [0, 1].map(|axis: usize| {
                let of = |point: [f32; 2]| point.get(axis).copied().unwrap_or(0.0);
                of(from) + t * (2.0 * (of(towards) - of(from)) + t * of(bend))
            });
            self.line(last, at);
            last = at;
        }
        self.line(last, to);
    }

    fn line(&mut self, from: [f32; 2], to: [f32; 2]) {
        let is_down = from[1] < to[1];
        let ([x, top], [end, bottom]) = if is_down { (from, to) } else { (to, from) };
        if bottom <= 0.0 || top >= self.h || top == bottom {
            return;
        }
        let slope = (end - x) / (bottom - top);
        // It never goes beyond its own ends, nor out of the picture.
        let (least, most) = (x.min(end).max(0.0), x.max(end).min(self.w));
        let x_at = |y: f32| (x + (y - top) * slope).max(least).min(most);
        let (top, bottom) = (top.max(0.0), bottom.min(self.h));
        let (mut y, mut x) = (top, x_at(top));
        let mut number = top as usize;
        while y < bottom {
            let below = (number as f32 + 1.0).min(bottom);
            let next = if below == bottom { x_at(bottom) } else { x_at(below) };
            let high = if is_down { below - y } else { y - below };
            self.piece(number, x.min(next), x.max(next), high);
            (y, x) = (below, next);
            number = number.saturating_add(1);
        }
    }

    /// Adds a piece of a line that is in one row of cells, from `left` to `right`, and is so high. That is below 0 if it goes up.
    #[inline]
    fn piece(&mut self, number: usize, left: f32, right: f32, high: f32) {
        let (side, first) = (1_usize << self.bits, left as usize);
        let (pixels, turn) = (number >> self.bits, number & side.wrapping_sub(1));
        let mut at = pixels.wrapping_mul(self.row).wrapping_add(turn).wrapping_add(first << self.bits);
        let mut add = |value: f32| {
            if let Some(cell) = self.cells.get_mut(at) {
                *cell += value;
            }
            at = at.wrapping_add(side);
        };
        let left_in = left - first as f32;
        let right_in = right - first as f32;
        if right_in <= 1.0 {
            // What is right of it in its own cell, and what the next one has more of.
            let later = high * (left_in + right_in) / 2.0;
            add(high - later);
            add(later);
            return;
        }
        // How much higher it gets in a whole cell, and how much of the cell before is right of it.
        let rise = high / (right - left);
        let mut before = rise * (1.0 - left_in) * (1.0 - left_in) / 2.0;
        add(before);
        let mut at = 1.0;
        while at + 1.0 < right_in {
            let covered = rise * (at + 0.5 - left_in);
            add(covered - before);
            (before, at) = (covered, at + 1.0);
        }
        // It ends in this one, and all that comes after has all of its height.
        let rest = right_in - at;
        let covered = high - rise * rest * rest / 2.0;
        add(covered - before);
        add(high - covered);
    }
}

/// Turns a row of cells into pixels, each of which is `SIDE` cells wide and high.
fn add_up<const SIDE: usize>(cells: &[f32], pixels: &mut [u8]) {
    let whole = 255.0 / (SIDE as f32 * SIDE as f32);
    let mut inside = [0.0_f32; SIDE];
    for (pixel, cells) in pixels.iter_mut().zip(cells.chunks_exact(SIDE.saturating_mul(SIDE))) {
        let mut sum = 0.0;
        for column in cells.as_chunks::<SIDE>().0 {
            for (inside, more) in inside.iter_mut().zip(column) {
                *inside += more;
                // Outlines may go around either way.
                sum += inside.abs().min(1.0);
            }
        }
        *pixel = (sum * whole + 0.5) as u8;
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    /// An outline of some contours, each of points that may be on it or not.
    fn outline(contours: &[&[(f32, f32, bool)]]) -> Vec<Point> {
        let contour = |points: &&[(f32, f32, bool)]| {
            let last = points.len() - 1;
            let point = |(at, &(x, y, is_on)): (usize, &(f32, f32, bool))| Point {
                from: [0; 2],
                to: [x, y],
                moved: None,
                is_on,
                is_last: at == last,
            };
            points.iter().enumerate().map(point).collect::<Vec<_>>()
        };
        contours.iter().flat_map(contour).collect()
    }

    /// Its pixels without the border, and where they are.
    fn draw(contours: &[&[(f32, f32, bool)]], may_overlap: bool) -> (Bounds, Vec<u8>) {
        let points = outline(contours);
        let bounds = Bounds::around(&points).unwrap();
        // Whatever was there before.
        let (mut cells, mut tile) = ([7.0; CELLS], vec![0xee; bounds.tile_len()]);
        fill(&points, bounds, may_overlap, &mut cells, &mut tile);
        let (w, h) = (usize::from(bounds.w), usize::from(bounds.h));
        let pixels = tile.chunks(w + 2).skip(1).take(h).flat_map(|row| row[1..=w].to_vec()).collect();
        (bounds, pixels)
    }

    fn rectangle(left: f32, bottom: f32, right: f32, top: f32) -> [(f32, f32, bool); 4] {
        [(left, bottom, true), (left, top, true), (right, top, true), (right, bottom, true)]
    }

    #[test]
    fn a_pixel_is_covered_by_as_much_as_is_in_it() {
        for may_overlap in [false, true] {
            let (bounds, pixels) = draw(&[&rectangle(-0.25, -0.5, 1.5, 1.0)], may_overlap);
            assert_eq!(bounds, Bounds { left: -1, above: 1, w: 3, h: 2 });
            assert_eq!(pixels, [64, 255, 128, 32, 128, 64]);
            // A triangle over four pixels: an eighth, and two more of them in each of the next.
            let (_, pixels) = draw(&[&[(0.0, 0.0, true), (4.0, 1.0, true), (4.0, 0.0, true)]], may_overlap);
            assert_eq!(pixels, [32, 96, 159, 223]);
            // Steep ones are as exact.
            let (_, pixels) = draw(&[&[(0.0, 0.0, true), (1.0, 4.0, true), (1.0, 0.0, true)]], may_overlap);
            assert_eq!(pixels, [32, 96, 159, 223]);
        }
    }

    #[test]
    fn what_lies_on_top_of_each_other_counts_once() {
        let (one, other) = (rectangle(0.0, 0.25, 2.0, 1.0), rectangle(1.0, 0.25, 3.0, 1.0));
        // Without smaller cells the pixel in the middle would be full.
        assert_eq!(draw(&[&one, &other], false).1, [191, 255, 191]);
        assert_eq!(draw(&[&one, &other], true).1, [191; 3]);
        // All inside of something, or a hole in it.
        let (outer, inner) = (rectangle(0.0, 0.0, 3.0, 3.0), rectangle(1.0, 1.0, 2.0, 2.0));
        assert_eq!(draw(&[&outer, &inner], false).1, [255; 9]);
        let mut hole = inner;
        hole.reverse();
        assert_eq!(draw(&[&outer, &hole], true).1, [255, 255, 255, 255, 0, 255, 255, 255, 255]);
    }

    #[test]
    fn a_curve_is_as_round_as_it_should_be_at_any_size() {
        // Most of these take more than one go, and the last two have cells of other sizes.
        for size in [1.0, 7.3, 90.0, 255.0, 256.0, 1_021.5_f32] {
            let corners = [(0.0, 0.0, false), (0.0, size, false), (size, size, false), (size, 0.0, false)];
            for may_overlap in [false, true] {
                let (bounds, pixels) = draw(&[&corners], may_overlap);
                assert_eq!((bounds.left, f32::from(bounds.w)), (0, size.ceil()));
                let found = pixels.iter().map(|pixel| f32::from(*pixel) / 255.0).sum::<f32>();
                // Four pieces of a parabola have five sixths of the square around them. What the lines cut off is next to the edge.
                let wanted = size * size * 5.0 / 6.0;
                assert!((found - wanted).abs() < size * 4.0 * FLATNESS, "{found} and not {wanted} at {size}");
            }
        }
    }

    #[test]
    fn bounds_are_of_what_is_drawn() {
        // What it is drawn towards is three above, and it only gets half as far.
        let arch = [(0.0, 0.0, true), (1.0, 3.0, false), (2.0, 0.0, true)];
        assert_eq!(Bounds::around(&outline(&[&arch])), Some(Bounds { left: 0, above: 2, w: 2, h: 2 }));
        let around = |left, bottom, right, top| Bounds::around(&outline(&[&rectangle(left, bottom, right, top)]));
        assert_eq!(around(-3.0, -2.0, 4.0, 5.0), Some(Bounds { left: -3, above: 5, w: 7, h: 7 }));
        assert_eq!(around(-3.5, -2.5, 4.5, 5.5), Some(Bounds { left: -4, above: 6, w: 9, h: 9 }));
        assert_eq!(around(0.0, 0.0, 1_022.0, 1_022.0).map(Bounds::tile_len), Some(1_024 * 1_024));
        for [left, bottom, right, top] in [
            [0.0, 0.0, 1_022.5, 1.0],
            [0.0, 0.0, 1.0, 1_023.0],
            [0.0, 0.0, 0.0, 5.0],
            [0.0, 0.0, 5.0, 0.0],
            [40_000.0, 0.0, 40_001.0, 1.0],
            [-3e9, 0.0, 3e9, 1.0],
            [f32::NAN, 0.0, f32::NAN, 1.0],
        ] {
            assert_eq!(around(left, bottom, right, top), None, "{left} {bottom} {right} {top}");
        }
        assert_eq!(Bounds::around(&[]), None);
    }
}
