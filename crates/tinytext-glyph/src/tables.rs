//! What the tables that `tools/build_tables.py` writes are made of, and how things are found in them.

use crate::generated_tables::{ACCENTS, BLANK, BLOCKS, COUNT, EMOJI, PICTOGRAPHIC, ROOTS};
use core::cmp::Ordering;

/// Stands for the width of a character that a font does not have.
const NOT_THERE: u16 = u16::MAX;

/// Number of printable ASCII characters (`' '..='~'`), which occupy places `0..ASCII_COUNT`.
pub(crate) const ASCII_COUNT: usize = 95;

/// A cut of Inter. Its widths are in 1/2048 of its size, as all others are.
pub(crate) struct Inter {
    pub above: u16,
    pub below: u16,
    pub widths: [u16; COUNT],
    /// The widths of characters that look different in columns of figures, and 0 for all others.
    pub tabular: [u16; COUNT],
    /// Which characters are kerned alike with what comes after them.
    pub left: [u8; COUNT],
    /// Which characters are kerned alike with what comes before them.
    pub right: [u8; COUNT],
    /// How many kinds of `right` there are.
    pub columns: u16,
    /// By how much letters are kerned at all.
    pub steps: &'static [i16],
    /// Which of the steps it is, for every kind of `left` and every kind of `right`.
    pub kerns: &'static [u8],
}

impl Inter {
    #[inline]
    pub fn width(&self, place: usize) -> Option<u16> {
        self.widths.get(place).copied().filter(|width| *width != NOT_THERE)
    }

    /// The width in columns of figures, if the character looks different there.
    #[inline]
    pub fn tabular(&self, place: usize) -> Option<u16> {
        self.tabular.get(place).copied().filter(|width| *width != 0)
    }

    /// Row offset into `self.kerns` for a left character's table place (0 is guaranteed to be a zero-kern row).
    #[inline]
    pub fn row_offset(&self, left: usize) -> usize {
        match self.left.get(left) {
            Some(&row) => usize::from(row).wrapping_mul(usize::from(self.columns)),
            None => 0,
        }
    }

    /// Kerning between a precomputed `row_offset` and a right character's table place.
    #[inline]
    pub fn kern_from_row(&self, row_off: usize, right: usize) -> i16 {
        let Some(&column) = self.right.get(right) else { return 0 };
        let Some(&step) = self.kerns.get(row_off.wrapping_add(usize::from(column))) else { return 0 };
        self.steps.get(usize::from(step)).copied().unwrap_or(0)
    }

    /// How much closer two characters are to each other than their widths say, or farther apart.
    #[inline]
    pub fn kern(&self, left: usize, right: usize) -> i16 {
        self.kern_from_row(self.row_offset(left), right)
    }
}

/// How many kinds of letters of ASCII there are that are kerned alike with what comes after them, and with what comes before them.
const KINDS: [usize; 2] = [57, 54];

/// What has to be known of a letter of ASCII to go through a text.
#[derive(Clone, Copy)]
pub(crate) struct Letter {
    pub width: u16,
    /// Its width in columns of figures if it looks different there, or 0.
    pub tabular: u16,
    /// Where the kerns with what comes after it begin.
    pub row: u16,
    /// Which one of them it is for what comes before it.
    column: u16,
}

/// The same as in [`Inter`], for letters of ASCII only. Nearly all text is that, and here it takes two steps to get to a kern and not five.
pub(crate) struct Ascii {
    pub letters: [Letter; ASCII_COUNT],
    kerns: [i16; KINDS[0] * KINDS[1]],
}

pub(crate) static ASCII_REGULAR: Ascii = Ascii::of(&crate::generated_tables::INTER_REGULAR);
pub(crate) static ASCII_SEMI_BOLD: Ascii = Ascii::of(&crate::generated_tables::INTER_SEMI_BOLD);

impl Ascii {
    /// The kern between the letter that a row is of and another one.
    #[inline]
    pub fn kern(&self, row: usize, letter: &Letter) -> i32 {
        self.kerns.get(row.wrapping_add(letter.column as usize)).copied().unwrap_or(0) as i32
    }

    /// This is done by the compiler. What goes wrong is an error there.
    #[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
    const fn of(inter: &Inter) -> Self {
        /// Numbers letters of a kind, from 0 on, in the order that they are first seen in.
        const fn number(kinds: &[u8; COUNT]) -> ([usize; ASCII_COUNT], usize) {
            let (mut numbers, mut count, mut at) = ([0; ASCII_COUNT], 0, 0);
            while at < ASCII_COUNT {
                let mut same = 0;
                while kinds[same] != kinds[at] {
                    same += 1;
                }
                if same == at {
                    numbers[at] = count;
                    count += 1;
                } else {
                    numbers[at] = numbers[same];
                }
                at += 1;
            }
            (numbers, count)
        }
        let ((rows, row_count), (columns, column_count)) = (number(&inter.left), number(&inter.right));
        assert!(row_count <= KINDS[0] && column_count <= KINDS[1]);
        let nothing = Letter { width: 0, tabular: 0, row: 0, column: 0 };
        let mut all = Self { letters: [nothing; ASCII_COUNT], kerns: [0; KINDS[0] * KINDS[1]] };
        let mut at = 0;
        while at < ASCII_COUNT {
            let row = rows[at] * KINDS[1];
            all.letters[at] = Letter {
                width: inter.widths[at],
                tabular: inter.tabular[at],
                row: row as u16,
                column: columns[at] as u16,
            };
            let mut after = 0;
            while after < ASCII_COUNT {
                let kern = inter.kerns[inter.left[at] as usize * inter.columns as usize + inter.right[after] as usize];
                all.kerns[row + columns[after]] = inter.steps[kern as usize];
                after += 1;
            }
            at += 1;
        }
        all
    }
}

/// A font with letters that are all of one width.
pub(crate) struct Mono {
    pub above: u16,
    pub below: u16,
    pub width: u16,
    /// A bit for each character, for whether the font has it.
    pub there: [u32; COUNT.div_ceil(32)],
}

impl Mono {
    #[inline]
    pub fn has(&self, place: usize) -> bool {
        self.there.get(place >> 5).is_some_and(|bits| bits >> (place & 31) & 1 == 1)
    }
}

/// A letter, the accent after it, and both in one.
pub(crate) struct Accent(pub char, pub char, pub char, pub &'static str);

/// A character of an emoji, after all those before it.
pub(crate) struct EmojiNode {
    /// The character, and two bits above it.
    bits: u32,
    first: u16,
    count: u16,
}

const IS_WHOLE: u32 = 1 << 30;
const IS_TEXT: u32 = 1 << 31;

impl EmojiNode {
    pub const fn new(c: u32, first: u16, count: u16, is_whole: bool, is_text: bool) -> Self {
        let bits = c | if is_whole { IS_WHOLE } else { 0 } | if is_text { IS_TEXT } else { 0 };
        Self { bits, first, count }
    }

    /// Whether an emoji may end here.
    pub fn is_whole(&self) -> bool {
        self.bits & IS_WHOLE != 0
    }

    /// Whether this is text unless something says that it is an emoji.
    pub fn is_text(&self) -> bool {
        self.bits & IS_TEXT != 0
    }

    /// What goes on from here with a character, and its place among all nodes.
    pub fn child(&self, c: char) -> Option<(u32, &'static Self)> {
        child(self.first, self.count, c)
    }

    /// What begins with a character.
    pub fn root(c: char) -> Option<(u32, &'static Self)> {
        child(0, ROOTS, c)
    }
}

fn child(first: u16, count: u16, c: char) -> Option<(u32, &'static EmojiNode)> {
    let (first, wanted) = (usize::from(first), u32::from(c));
    let nodes = EMOJI.get(first..first.saturating_add(count.into()))?;
    let at = nodes.binary_search_by_key(&wanted, |node| node.bits & !(IS_WHOLE | IS_TEXT)).ok()?;
    Some((u32::try_from(first.saturating_add(at)).ok()?, nodes.get(at)?))
}

/// Where a character is in the tables of the fonts.
#[inline]
pub(crate) fn place_of(c: char) -> Option<usize> {
    if matches!(c, ' '..='~') {
        // These are the first ones.
        return Some((c as usize).wrapping_sub(0x20));
    }
    place_of_non_ascii(c)
}

#[cold]
#[inline(never)]
fn place_of_non_ascii(c: char) -> Option<usize> {
    let (first, _, place) = BLOCKS.get(block_of(&BLOCKS, c, |block| (block.0, block.1))?)?;
    usize::from(*place).checked_add((c as usize).checked_sub(*first as usize)?)
}

/// Whether there is nothing to be seen of a character in the fonts.
#[cold]
#[inline(never)]
pub(crate) fn is_blank(c: char) -> bool {
    BLANK.binary_search(&c).is_ok()
}

/// Whether a character is an emoji, or is kept for one.
pub(crate) fn is_pictographic(c: char) -> bool {
    block_of(&PICTOGRAPHIC, c, |block| *block).is_some()
}

/// A letter and the accent after it in one.
pub(crate) fn with_accent(letter: char, accent: char) -> Option<(char, &'static str)> {
    let at = ACCENTS.binary_search_by_key(&(letter, accent), |known| (known.0, known.1)).ok()?;
    ACCENTS.get(at).map(|known| (known.2, known.3))
}

fn block_of<T>(blocks: &[T], c: char, ends: impl Fn(&T) -> (char, char)) -> Option<usize> {
    let order = |block: &T| match ends(block) {
        (_, last) if last < c => Ordering::Less,
        (first, _) if first > c => Ordering::Greater,
        _ => Ordering::Equal,
    };
    blocks.binary_search_by(order).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generated_tables::{INTER_REGULAR, INTER_SEMI_BOLD, MONO};

    #[test]
    fn every_character_is_in_a_font_and_has_a_place_of_its_own() {
        assert_eq!((BLOCKS[0].0, BLOCKS[0].2, place_of('~')), (' ', 0, Some(94)));
        let all: Vec<char> = (0..0x11_0000).filter_map(char::from_u32).filter(|c| place_of(*c).is_some()).collect();
        assert_eq!(all.len(), COUNT);
        for (place, c) in all.into_iter().enumerate() {
            assert_eq!(place_of(c), Some(place), "{c:?}");
            assert!(INTER_REGULAR.width(place).is_some() || MONO.has(place), "{c:?}");
            assert_eq!(INTER_REGULAR.width(place).is_some(), INTER_SEMI_BOLD.width(place).is_some(), "{c:?}");
        }
        // Every printable ASCII character is in all three fonts, and kerning row 0 is all zeros.
        for p in 0..ASCII_COUNT {
            assert!(INTER_REGULAR.width(p).is_some() && INTER_SEMI_BOLD.width(p).is_some() && MONO.has(p));
        }
        for inter in [&INTER_REGULAR, &INTER_SEMI_BOLD] {
            for c in 0..usize::from(inter.columns) {
                assert_eq!(inter.steps[usize::from(inter.kerns[c])], 0);
            }
            // Curly quotes U+2018..=U+201E are at places 263..=269 in both Inter cuts.
            for (off, ch) in ('\u{2018}'..='\u{201e}').enumerate() {
                assert_eq!(place_of(ch), Some(263 + off));
                assert!(inter.width(263 + off).is_some());
                assert_eq!(inter.tabular(263 + off), None);
            }
        }
        // Verify fast rejection bound in `Found::emoji`.
        for node in &EMOJI[..usize::from(ROOTS)] {
            let c = char::from_u32(node.bits & !(IS_WHOLE | IS_TEXT)).unwrap();
            assert!(c >= '\u{203c}' || matches!(c, '#' | '*' | '0'..='9' | '\u{a9}' | '\u{ae}'), "{c:?}");
        }
        for &(first, _) in &PICTOGRAPHIC {
            assert!(first >= '\u{203c}' || matches!(first, '#' | '*' | '0'..='9' | '\u{a9}' | '\u{ae}'), "{first:?}");
        }
    }

    #[test]
    fn what_is_looked_up_is_sorted() {
        assert!(BLANK.is_sorted() && PICTOGRAPHIC.is_sorted());
        assert!(ACCENTS.is_sorted_by_key(|known| (known.0, known.1)));
        for known in &ACCENTS {
            assert!(known.3.chars().eq([known.2]) && place_of(known.2).is_some());
        }
    }

    #[test]
    fn all_nodes_are_below_another_and_lead_to_an_emoji() {
        let mut below = vec![0; EMOJI.len()];
        below[..usize::from(ROOTS)].fill(1);
        for (at, node) in EMOJI.iter().enumerate() {
            assert!(node.count > 0 || node.is_whole());
            assert!(node.count == 0 || usize::from(node.first) > at);
            let (from, to) = (usize::from(node.first), usize::from(node.first) + usize::from(node.count));
            below[from..to].iter_mut().for_each(|times| *times += 1);
        }
        assert!(below.iter().all(|times| *times == 1));
    }
}
