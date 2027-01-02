//! Which font each letter of a text is drawn with, and how far it is from there to the next.
//!
//! Measuring and drawing both go through [`clusters`], so text ends where it was said to end.

use crate::generated_tables::{INTER_REGULAR, INTER_SEMI_BOLD, MONO};
use crate::tables::{
    ASCII_REGULAR, ASCII_SEMI_BOLD, Ascii, EmojiNode, Inter, is_blank, is_pictographic, place_of, with_accent,
};
use core::iter::FusedIterator;
use core::ops::Range;

/// All distances in fonts are in so many parts of the font's size.
pub const UNITS_PER_EM: f32 = 2048.0;

const TEXT_STYLE: char = '\u{fe0e}';
const EMOJI_STYLE: char = '\u{fe0f}';
const JOINER: char = '\u{200d}';

/// How far it is from an emoji to what comes after it. Every platform has other emoji, and those are made to fit into this.
const EMOJI_WIDTH: i32 = 2560;

/// Sentinel for `Found::place` when a cluster cannot be kerned.
pub(crate) const NO_PLACE: u16 = u16::MAX;

/// What text is set in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Font {
    /// Inter.
    InterRegular {
        /// Whether figures are all of one width, for numbers below each other.
        tnum: bool,
    },
    /// Inter with a weight of 600.
    InterSemiBold {
        /// Whether figures are all of one width, for numbers below each other.
        tnum: bool,
    },
    /// JetBrains Mono, for code.
    MonoRegular,
}

impl Font {
    /// How much closer two letters are to each other than their widths say, or farther apart, given where they are in the tables. Nothing if either is at
    /// [`NO_PLACE`].
    #[inline]
    pub(crate) fn kern(self, left: u16, right: u16) -> i32 {
        match self.inter() {
            Some((inter, ..)) if left != NO_PLACE && right != NO_PLACE => inter.kern(left.into(), right.into()).into(),
            _ => 0,
        }
    }

    #[inline]
    pub(crate) fn inter(self) -> Option<(&'static Inter, [FontFace; 2], bool)> {
        match self {
            Self::InterRegular { tnum } => {
                Some((&INTER_REGULAR, [FontFace::InterRegular, FontFace::InterRegularTnum], tnum))
            }
            Self::InterSemiBold { tnum } => {
                Some((&INTER_SEMI_BOLD, [FontFace::InterSemiBold, FontFace::InterSemiBoldTnum], tnum))
            }
            Self::MonoRegular => None,
        }
    }
}

/// What a letter is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontFace {
    /// Inter.
    InterRegular,
    /// Inter with the feature `tnum`. Only characters that look different with it are drawn with this.
    InterRegularTnum,
    /// Inter with a weight of 600.
    InterSemiBold,
    /// Inter with a weight of 600 and the feature `tnum`, likewise.
    InterSemiBoldTnum,
    /// JetBrains Mono.
    MonoRegular,
    /// Whatever emoji the platform has.
    Emoji,
}

/// What text looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// What it is set in.
    pub font: Font,
    /// How large it is.
    pub size: f32,
    /// Its colour, as red, green, blue and alpha from the lowest byte to the highest. Emoji only take the alpha.
    pub color: u32,
}

impl Style {
    /// How wide a line of text is, with all spaces in it.
    #[inline]
    pub fn width(&self, text: &str) -> f32 {
        let units = match self.font {
            Font::MonoRegular => width_mono(text),
            Font::InterRegular { tnum: false } => width_inter::<false>(text, &INTER_REGULAR, &ASCII_REGULAR, self.font),
            Font::InterRegular { tnum: true } => width_inter::<true>(text, &INTER_REGULAR, &ASCII_REGULAR, self.font),
            Font::InterSemiBold { tnum: false } => {
                width_inter::<false>(text, &INTER_SEMI_BOLD, &ASCII_SEMI_BOLD, self.font)
            }
            Font::InterSemiBold { tnum: true } => {
                width_inter::<true>(text, &INTER_SEMI_BOLD, &ASCII_SEMI_BOLD, self.font)
            }
        };
        self.units(units)
    }

    /// How far the font reaches above the baseline.
    #[inline]
    pub fn ascent(&self) -> f32 {
        self.units(self.font.inter().map_or(MONO.above, |(inter, ..)| inter.above).into())
    }

    /// How far the font reaches below the baseline.
    #[inline]
    pub fn descent(&self) -> f32 {
        self.units(self.font.inter().map_or(MONO.below, |(inter, ..)| inter.below).into())
    }

    #[inline]
    fn units(&self, units: i32) -> f32 {
        units as f32 * (self.size * (1.0 / UNITS_PER_EM))
    }
}

/// Maximum string length for which summing glyph advances in `i32` cannot overflow (`i32::MAX / 4096 > 524_000`).
pub(crate) const SAFE_I32_LEN: usize = 500_000;

/// Fast width calculation for `Font::MonoRegular`: every printable ASCII byte has width `MONO.width` and no kerning.
#[inline]
fn width_mono(text: &str) -> i32 {
    const LO: u64 = 0x0101_0101_0101_0101;
    let bytes = text.as_bytes();
    if bytes.len() > SAFE_I32_LEN {
        return width_slow_all(text, Font::MonoRegular);
    }
    // The eight bytes from there on, with zeros after the end.
    let eight = |at: usize| match (bytes.get(at..).and_then(<[u8]>::first_chunk), bytes.last_chunk()) {
        (Some(eight), _) => u64::from_le_bytes(*eight),
        (None, Some(last)) => {
            let missing = at.wrapping_add(8).wrapping_sub(bytes.len());
            u64::from_le_bytes(*last).checked_shr((missing as u32).wrapping_mul(8)).unwrap_or(0)
        }
        _ => bytes.iter().skip(at).rev().fold(0, |all, byte| all << 8 | u64::from(*byte)),
    };
    // Nearly all letters are of one width. `more` is for the others.
    let (mut letters, mut more, mut at) = (0_usize, 0_i32, 0_usize);
    while at < bytes.len() {
        let from = at;
        at = loop {
            let all = eight(at);
            // The lowest bit that is set is in the first byte that is not printable ASCII.
            let others = (all | all.wrapping_sub(LO.wrapping_mul(0x20)) | all.wrapping_add(LO)) & LO.wrapping_mul(0x80);
            if others != 0 {
                break at.wrapping_add((others.trailing_zeros() / 8) as usize);
            }
            at = at.wrapping_add(8);
        };
        let next = bytes.get(at).copied();
        if at > from && next.is_some_and(may_combine_after_ascii) {
            // The last one may be another letter with what comes after it.
            at = at.wrapping_sub(1);
        }
        letters = letters.wrapping_add(at.wrapping_sub(from));
        if next.is_none() {
            break;
        }
        if let Some(spaces) = control_at(bytes, at) {
            letters = letters.wrapping_add(spaces.into());
            at = at.wrapping_add(1);
            continue;
        }
        let Some(found) = Found::first_of_any(text.get(at..).unwrap_or_default(), Font::MonoRegular) else { break };
        more = more.wrapping_add(found.advance);
        at = at.wrapping_add(found.len as usize);
    }
    i32::from(MONO.width).wrapping_mul(letters as i32).wrapping_add(more)
}

/// Whether a leading UTF-8 byte `>= 0x80` can start an accent, joiner, variation selector, or keycap mark that combines with a preceding ASCII byte.
#[inline]
pub(crate) fn may_combine_after_ascii(b: u8) -> bool {
    matches!(b, 0xCC | 0xCD | 0xE2 | 0xEF | 0xF3)
}

/// How many spaces wide the control character at a place is, if there is one. A tab is four, and none of the others is seen.
#[inline]
fn control_at(bytes: &[u8], at: usize) -> Option<u8> {
    match bytes.get(at..)? {
        [0..0x20 | 0x7f, next, ..] if may_combine_after_ascii(*next) => None,
        [b'\t', ..] => Some(4),
        [0..0x20 | 0x7f, ..] => Some(0),
        _ => None,
    }
}

/// Fast width calculation for Inter, in columns of figures or not.
#[inline]
fn width_inter<const TNUM: bool>(text: &str, inter: &'static Inter, ascii: &'static Ascii, font: Font) -> i32 {
    let bytes = text.as_bytes();
    if bytes.len() > SAFE_I32_LEN {
        return width_slow_all(text, font);
    }
    let letter_at = |at: usize| bytes.get(at).and_then(|byte| ascii.letters.get(usize::from(byte.wrapping_sub(b' '))));
    // Where a letter of ASCII is in the tables, if it is kerned.
    let kerned = |at: usize| match (letter_at(at), bytes.get(at)) {
        (Some(letter), Some(byte)) if !TNUM || letter.tabular == 0 => u16::from(byte.wrapping_sub(b' ')),
        _ => NO_PLACE,
    };
    let space =
        ascii.letters.first().map_or(0, |space| if TNUM && space.tabular != 0 { space.tabular } else { space.width });
    let space = i32::from(space);
    // `before` is where the letter before `at` is in the tables.
    let (mut total, mut before, mut at) = (0_i32, NO_PLACE, 0_usize);
    while at < bytes.len() {
        let (from, so_far) = (at, total);
        let (mut without_last, mut row) = (total, 0_usize);
        // The first letter may come after something that is not ASCII. The others are after one that is.
        total = total.wrapping_add(font.kern(before, kerned(at)));
        for byte in bytes.get(at..).unwrap_or_default() {
            let Some(letter) = ascii.letters.get(usize::from(byte.wrapping_sub(b' '))) else { break };
            without_last = total;
            if TNUM && letter.tabular != 0 {
                (total, row) = (total.wrapping_add(letter.tabular.into()), 0);
            } else {
                total = total.wrapping_add(ascii.kern(row, letter)).wrapping_add(letter.width.into());
                row = letter.row.into();
            }
            at = at.wrapping_add(1);
        }
        let Some(next) = bytes.get(at) else { break };
        if at > from && *next >= 0x80 && may_combine_after_ascii(*next) {
            // The last one may be another letter with what comes after it.
            (total, at) = (without_last, at.wrapping_sub(1));
        }
        if at > from {
            before = kerned(at.wrapping_sub(1));
        } else {
            total = so_far;
        }
        // Curly quotes (`‘’‚‛“”„`, U+2018..=U+201E) are next to each other in the tables, and are the most frequent ones but ASCII.
        let (place, width, len) = match bytes.get(at..) {
            Some([0xe2, 0x80, third @ 0x98..=0x9e, rest @ ..])
                if rest.first().is_none_or(|next| *next < 0x80 || !may_combine_after_ascii(*next)) =>
            {
                let place = CURLY_QUOTES.wrapping_add(u16::from(third.wrapping_sub(0x98)));
                (place, inter.widths.get(usize::from(place)).copied().unwrap_or(0).into(), 3)
            }
            _ => match control_at(bytes, at) {
                Some(spaces) => (NO_PLACE, space.wrapping_mul(spaces.into()), 1),
                None => {
                    let Some(found) = Found::first_of_any(text.get(at..).unwrap_or_default(), font) else { break };
                    (found.place, found.advance, found.len as usize)
                }
            },
        };
        total = total.wrapping_add(font.kern(before, place)).wrapping_add(width);
        (before, at) = (place, at.wrapping_add(len));
    }
    total
}

/// Where the first of `‘’‚‛“”„` is in the tables.
const CURLY_QUOTES: u16 = 263;

#[cold]
#[inline(never)]
fn width_slow_all(text: &str, font: Font) -> i32 {
    clusters(text, font).fold(0_i32, |sum, cluster| sum.saturating_add(cluster.advance))
}

/// A piece of text that is drawn as one, from one font. It is never more than a grapheme cluster, and for the most part it is a whole one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cluster<'t> {
    /// What it is drawn with.
    pub face: FontFace,
    /// What to draw. A letter and the accent after it are one character here, and what nobody is to see is left out.
    pub text: &'t str,
    /// Which part of the text it is, in bytes. The next one begins where it ends.
    pub range: Range<usize>,
    /// How far it is to the next one, in [`UNITS_PER_EM`] and with kerning.
    pub advance: i32,
    /// Whether there is nothing to draw, as for a space.
    pub is_blank: bool,
    /// A number for what is drawn, which no other text has in this face.
    pub(crate) glyph: u32,
}

/// The letters of a text in a line, each with the font that has it.
///
/// - Most are in the font that is asked for. Inter has no boxes and sparklines, which are from JetBrains Mono then, and the other way round.
/// - Emoji are taken whole. `❤`, `✔` and `1` are text unless U+FE0F or U+20E3 comes after them. Of those that neither font has as text, such as
///   `✈` and `⌚`, the emoji is drawn whatever comes after them.
/// - Of a sequence that is no known emoji, all parts that are one are drawn next to each other. What held them together is not seen.
/// - What is in no font at all is left to what draws it, and takes as much room as such a letter has most often.
///
/// Nothing is allocated.
///
/// ```
/// use tinytext_glyph::{Font, FontFace, clusters};
///
/// let found: Vec<_> = clusters("+1 ▂ ❤\u{fe0f}", Font::InterRegular { tnum: true }).map(|c| (c.face, c.text)).collect();
/// assert_eq!(found, [
///     (FontFace::InterRegularTnum, "+"),
///     (FontFace::InterRegularTnum, "1"),
///     (FontFace::InterRegularTnum, " "),
///     (FontFace::MonoRegular, "▂"),
///     (FontFace::InterRegularTnum, " "),
///     (FontFace::Emoji, "❤\u{fe0f}"),
/// ]);
/// ```
#[inline]
pub fn clusters(text: &str, font: Font) -> Clusters<'_> {
    let (ahead, rest) = Found::take_first(text, font);
    Clusters { rest, font, at: 0, ahead }
}

/// What [`clusters`] gives.
#[derive(Clone, Debug)]
pub struct Clusters<'t> {
    rest: &'t str,
    font: Font,
    at: usize,
    /// What begins at `at`. It was looked up already, as what is before it may be kerned with it.
    ahead: Option<Found<'t>>,
}

impl<'t> Iterator for Clusters<'t> {
    type Item = Cluster<'t>;

    #[inline]
    fn next(&mut self) -> Option<Cluster<'t>> {
        let found = self.ahead.take()?;
        let start = self.at;
        let end = start.wrapping_add(found.len as usize);
        self.at = end;
        let (next, rest) = Found::take_first(self.rest, self.font);
        self.rest = rest;
        let kern = next.as_ref().map_or(0, |next| found.kern(next, self.font));
        self.ahead = next;
        Some(Cluster {
            face: found.face,
            text: found.drawn,
            range: start..end,
            advance: found.advance.saturating_add(kern),
            is_blank: found.is_blank,
            glyph: found.glyph,
        })
    }
}

impl FusedIterator for Clusters<'_> {}

/// What a text begins with.
#[derive(Clone, Debug)]
pub(crate) struct Found<'t> {
    pub(crate) face: FontFace,
    pub(crate) is_blank: bool,
    /// Where it is in the tables, if it can be kerned; otherwise [`NO_PLACE`].
    pub(crate) place: u16,
    pub(crate) glyph: u32,
    /// How many bytes of the text it takes.
    pub(crate) len: u32,
    pub(crate) advance: i32,
    pub(crate) drawn: &'t str,
}

// Above all characters, so that no two things have the same number.
const KNOWN_EMOJI: u32 = 1 << 30;
const ACCENTED: u32 = 1 << 31;
const FLAG: u32 = 1 << 29;

impl<'t> Found<'t> {
    #[inline]
    fn take_first(text: &'t str, font: Font) -> (Option<Self>, &'t str) {
        // Most of a text is ASCII, which nothing but an accent or the like can change.
        match text.as_bytes() {
            [b @ b' '..=b'~', next, ..] if *next < 0x80 => {
                if let Some((drawn, rest)) = text.split_at_checked(1) {
                    return (Some(Self::ascii_letter(*b, drawn, font)), rest);
                }
            }
            [b @ b' '..=b'~'] => {
                return (Some(Self::ascii_letter(*b, text, font)), "");
            }
            [] => return (None, ""),
            _ => {}
        }
        let Some(found) = Self::first_of_any(text, font) else {
            return (None, "");
        };
        let rest = text.get(found.len as usize..).unwrap_or_default();
        (Some(found), rest)
    }

    /// Fast inline constructor for printable ASCII (`0x20..=0x7E`), which is guaranteed present in all fonts.
    #[inline]
    fn ascii_letter(b: u8, drawn: &'t str, font: Font) -> Self {
        let p = usize::from(b.wrapping_sub(b' '));
        let (face, advance, place) = match font {
            Font::InterRegular { tnum: false } => {
                (FontFace::InterRegular, i32::from(INTER_REGULAR.widths.get(p).copied().unwrap_or(0)), p as u16)
            }
            Font::InterSemiBold { tnum: false } => {
                (FontFace::InterSemiBold, i32::from(INTER_SEMI_BOLD.widths.get(p).copied().unwrap_or(0)), p as u16)
            }
            Font::InterRegular { tnum: true } => {
                let tab = INTER_REGULAR.tabular.get(p).copied().unwrap_or(0);
                if tab != 0 {
                    (FontFace::InterRegularTnum, i32::from(tab), NO_PLACE)
                } else {
                    (FontFace::InterRegular, i32::from(INTER_REGULAR.widths.get(p).copied().unwrap_or(0)), p as u16)
                }
            }
            Font::InterSemiBold { tnum: true } => {
                let tab = INTER_SEMI_BOLD.tabular.get(p).copied().unwrap_or(0);
                if tab != 0 {
                    (FontFace::InterSemiBoldTnum, i32::from(tab), NO_PLACE)
                } else {
                    (FontFace::InterSemiBold, i32::from(INTER_SEMI_BOLD.widths.get(p).copied().unwrap_or(0)), p as u16)
                }
            }
            Font::MonoRegular => (FontFace::MonoRegular, i32::from(MONO.width), NO_PLACE),
        };
        Self { face, is_blank: b == b' ', place, glyph: u32::from(b), len: 1, advance, drawn }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn first_of_any(text: &'t str, font: Font) -> Option<Self> {
        let mut chars = text.chars();
        let (c, next) = (chars.next()?, chars.next());
        if let Some(emoji) = Self::emoji(text, c, next, font) {
            return Some(emoji);
        }
        let len = c.len_utf8();
        let mut found = Self::letter(c, text.get(..len)?, font);
        if c.is_control() || is_control_like(c) {
            return Some(found);
        }
        if let Some(accent) = next.filter(|next| is_accent(*next) && !is_joiner(c)) {
            found = match with_accent(c, accent) {
                Some((both, drawn)) => Self::letter(both, drawn, font),
                // What draws it may know where the accent goes.
                None => {
                    let above = u32::from(accent).wrapping_sub(0x300) << 21;
                    let drawn = text.get(..len.saturating_add(accent.len_utf8()))?;
                    Self { glyph: ACCENTED | above | u32::from(c), drawn, is_blank: false, place: NO_PLACE, ..found }
                }
            };
        }
        found.len = u32::try_from(len.saturating_add(joined(text.get(len..)?, is_joiner))).unwrap_or(u32::MAX);
        Some(found)
    }

    /// A single character that is not an emoji.
    #[inline]
    fn letter(c: char, drawn: &'t str, font: Font) -> Self {
        let place = place_of(c);
        let in_font = place.and_then(|place| text_face(place, font));
        let (face, advance) = in_font.unwrap_or_else(|| without_font(c, font));
        let is_kerned = matches!(face, FontFace::InterRegular | FontFace::InterSemiBold);
        let is_blank = !c.is_ascii_graphic() && (matches!(c, ' ' | '\t') || is_unseen(c) || is_blank(c));
        let place = match place {
            Some(p) if is_kerned => p as u16,
            _ => NO_PLACE,
        };
        Self { face, is_blank, place, glyph: c.into(), len: drawn.len() as u32, advance, drawn }
    }

    /// The longest emoji that a text begins with. Nothing if it begins with something else, or if this is to be text.
    fn emoji(text: &'t str, c: char, next: Option<char>, font: Font) -> Option<Self> {
        // No emoji root or pictographic character exists below U+203C other than `#`, `*`, `0`..=`9`, `©`, and `®`.
        if c < '\u{203c}' && !matches!(c, '#' | '*' | '0'..='9' | '\u{a9}' | '\u{ae}') {
            return None;
        }
        let root = EmojiNode::root(c);
        if root.is_none() && !is_pictographic(c) {
            return None;
        }
        let (mut len, mut glyph, mut is_sequence) = (c.len_utf8(), u32::from(c), false);
        if let Some((number, node)) = root {
            glyph = if node.is_whole() { KNOWN_EMOJI | number } else { glyph };
            let (mut at, mut node, mut before) = (len, node, c);
            for next in text.get(len..)?.chars().take_while(|_| next != Some(TEXT_STYLE)) {
                at = at.saturating_add(next.len_utf8());
                // This is only for what is seen. The letters of a flag have to be next to each other, and so does what is held together.
                let is_style = next == EMOJI_STYLE && before != JOINER && flag_letter(c).is_none();
                before = next;
                if is_style {
                    continue;
                }
                let Some((number, child)) = node.child(next) else { break };
                node = child;
                if node.is_whole() {
                    (len, glyph, is_sequence) = (at, KNOWN_EMOJI | number, true);
                }
            }
        }
        if let Some(letter) = next.and_then(flag_letter).filter(|_| !is_sequence)
            && let Some(first) = flag_letter(c)
        {
            // No country has this flag, but the two letters are one all the same.
            (len, glyph, is_sequence) = (len.saturating_mul(2), FLAG | first << 5 | letter, true);
        }
        if !is_sequence {
            let is_text = match next {
                Some(EMOJI_STYLE) => false,
                Some(TEXT_STYLE) => true,
                _ => root.is_none_or(|(_, node)| node.is_text()),
            };
            if is_text && place_of(c).is_some_and(|place| text_face(place, font).is_some()) {
                return None;
            }
        }
        if text.get(len..)?.starts_with(EMOJI_STYLE) {
            len = len.saturating_add(EMOJI_STYLE.len_utf8());
        }
        let rest = joined(text.get(len..)?, |c| is_joiner(c) || is_skin_tone(c));
        // Two letters wide in code, where things stand below each other.
        let advance = if font == Font::MonoRegular { mono_width().saturating_mul(2) } else { EMOJI_WIDTH };
        let (drawn, len) = (text.get(..len)?, u32::try_from(len.saturating_add(rest)).unwrap_or(u32::MAX));
        Some(Self { face: FontFace::Emoji, is_blank: false, place: NO_PLACE, glyph, len, advance, drawn })
    }

    #[inline]
    fn kern(&self, next: &Self, font: Font) -> i32 {
        if self.face == next.face { font.kern(self.place, next.place) } else { 0 }
    }
}

fn mono_width() -> i32 {
    MONO.width.into()
}

/// The face that has a character, and how wide it is there.
#[inline]
fn text_face(place: usize, font: Font) -> Option<(FontFace, i32)> {
    let mono = || MONO.has(place).then(|| (FontFace::MonoRegular, mono_width()));
    let Some((inter, [plain, tabular], tnum)) = font.inter() else {
        return mono().or_else(|| Some((FontFace::InterRegular, INTER_REGULAR.width(place)?.into())));
    };
    if let Some(width) = inter.tabular(place).filter(|_| tnum) {
        return Some((tabular, width.into()));
    }
    inter.width(place).map(|width| (plain, width.into())).or_else(mono)
}

/// What a character gets that is in no font.
#[cold]
#[inline(never)]
fn without_font(c: char, font: Font) -> (FontFace, i32) {
    let face = font.inter().map_or(FontFace::MonoRegular, |(_, [plain, _], _)| plain);
    let space = || place_of(' ').and_then(|place| text_face(place, font)).map_or(0, |(_, width)| width);
    let advance = match c {
        '\t' => space().saturating_mul(4),
        _ if is_unseen(c) => 0,
        // These are as wide as they are high, for the most part.
        '\u{1100}'..='\u{11ff}' | '\u{2460}'.. => mono_width().saturating_mul(2),
        _ => mono_width(),
    };
    (face, advance)
}

/// How many bytes at the start of a text belong to what is before them.
fn joined(text: &str, belongs: impl Fn(char) -> bool) -> usize {
    text.len().saturating_sub(text.trim_start_matches(belongs).len())
}

fn is_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}')
}

/// Whether a character belongs to the one before it, and is not seen if that does not know it.
fn is_joiner(c: char) -> bool {
    is_accent(c)
        || matches!(c, '\u{200c}' | '\u{200d}' | '\u{20d0}'..='\u{20f0}' | '\u{fe00}'..='\u{fe0f}')
        || matches!(c, '\u{e0020}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}')
}

fn is_skin_tone(c: char) -> bool {
    matches!(c, '\u{1f3fb}'..='\u{1f3ff}')
}

/// The number of a letter of a flag.
fn flag_letter(c: char) -> Option<u32> {
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}').then(|| u32::from(c) & 31)
}

/// Whether a character only says something about the text, such as where it may be broken. Nothing belongs to it.
fn is_control_like(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
        || matches!(c, '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e001f}')
}

/// Whether a character is never seen and takes no room.
fn is_unseen(c: char) -> bool {
    c.is_control() && c != '\t' || is_control_like(c) || is_joiner(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;

    const INTER: Font = Font::InterRegular { tnum: false };
    const COLUMNS: Font = Font::InterRegular { tnum: true };
    const SEMI_BOLD: Font = Font::InterSemiBold { tnum: false };
    const ALL: [Font; 5] = [INTER, COLUMNS, SEMI_BOLD, Font::InterSemiBold { tnum: true }, Font::MonoRegular];

    fn units(text: &str, font: Font) -> i32 {
        clusters(text, font).map(|cluster| cluster.advance).sum()
    }

    /// What is drawn with what, and how many bytes it takes.
    fn routed(text: &str, font: Font) -> Vec<(FontFace, &str, usize)> {
        clusters(text, font).map(|cluster| (cluster.face, cluster.text, cluster.range.len())).collect()
    }

    fn one(text: &str, font: Font) -> Cluster<'_> {
        let mut all = clusters(text, font);
        let first = all.next().unwrap();
        assert_eq!(all.next(), None, "{text:?}");
        first
    }

    #[test]
    fn ascii_is_one_letter_after_another() {
        let text: String = (' '..='~').collect();
        for (font, face) in [
            (INTER, FontFace::InterRegular),
            (SEMI_BOLD, FontFace::InterSemiBold),
            (Font::MonoRegular, FontFace::MonoRegular),
        ] {
            for (at, cluster) in clusters(&text, font).enumerate() {
                assert_eq!((cluster.face, cluster.text, cluster.range), (face, &text[at..=at], at..at + 1));
                assert_eq!(cluster.is_blank, at == 0);
            }
            assert_eq!(clusters(&text, font).count(), 95);
        }
        assert_eq!(units(&text, Font::MonoRegular), 95 * 1229);
    }

    #[test]
    fn figures_are_of_one_width_only_in_columns() {
        for font in [COLUMNS, Font::InterSemiBold { tnum: true }] {
            let wide = units("0", font);
            assert!(('0'..='9').all(|c| units(&c.to_string(), font) == wide));
            assert!(["+", "-", "−", "="].iter().all(|sign| units(sign, font) == wide));
            assert_eq!(units("1,111.11", font), units("7,407.74", font));
        }
        assert!(units("1", INTER) < units("0", INTER));
        // What looks the same is not kept twice.
        let faces: Vec<FontFace> = clusters("A1%", COLUMNS).map(|cluster| cluster.face).collect();
        assert_eq!(faces, [FontFace::InterRegular, FontFace::InterRegularTnum, FontFace::InterRegular]);
    }

    #[test]
    fn inter_is_kerned_and_mono_is_not() {
        for pair in ["AV", "To", "Ty", "P."] {
            for font in [INTER, SEMI_BOLD] {
                assert!(units(pair, font) < units(&pair[..1], font) + units(&pair[1..], font), "{pair}");
            }
            assert_eq!(units(pair, Font::MonoRegular), 2 * 1229);
        }
        // As HarfBuzz has it, for the font itself.
        assert_eq!(units("AV", INTER), 1413 + 1413 - 140);
        // What is kerned is the first of both, and the last of a text is as wide as it is alone.
        assert_eq!(clusters("AV", INTER).map(|cluster| cluster.advance).collect::<Vec<_>>(), [1273, 1413]);
    }

    #[test]
    fn a_line_is_as_wide_as_its_words_and_spaces() {
        let text = "To AV, WAVE. Yes… Type, “Tea” 1,234.50 +7% T 🚀 é";
        for font in ALL {
            assert_eq!(text.split_inclusive(' ').map(|word| units(word, font)).sum::<i32>(), units(text, font));
            let spaces = text.matches(' ').count() as i32 * units(" ", font);
            assert_eq!(text.split(' ').map(|word| units(word, font)).sum::<i32>() + spaces, units(text, font));
        }
    }

    #[test]
    fn symbols_are_text_until_told_otherwise() {
        for font in [INTER, COLUMNS] {
            for text in ["❤", "▲", "▼", "✓", "☀", "⚠", "↔", "©", "™", "1", "#"] {
                assert_ne!(one(text, font).face, FontFace::Emoji, "{text}");
            }
            for emoji in [
                "❤\u{fe0f}",
                "☀\u{fe0f}",
                "↔\u{fe0f}",
                "1\u{fe0f}",
                "1\u{fe0f}\u{20e3}",
                "1\u{20e3}",
                "#\u{fe0f}\u{20e3}",
            ] {
                assert_eq!((one(emoji, font).face, one(emoji, font).text), (FontFace::Emoji, emoji));
            }
        }
        assert_eq!(routed("12", INTER).len(), 2);
        assert_eq!(routed("❤\u{fe0e}", INTER), [(FontFace::InterRegular, "❤", 6)]);
        // No font has these as emoji.
        for sign in ["▲", "▼", "✓"] {
            assert_eq!(routed(&format!("{sign}\u{fe0f}"), INTER), [(FontFace::InterRegular, sign, 6)]);
        }
        // Neither Inter nor JetBrains Mono has these.
        for emoji in ["✈", "☎", "⌚", "⌚\u{fe0e}", "✔\u{fe0f}", "☑\u{fe0f}"] {
            assert_eq!(one(emoji, INTER).face, FontFace::Emoji, "{emoji}");
        }
        // Nor these, but they are made of what both have, for lists of things to do. They are of one size, and in the colour of the text.
        for (font, face) in [(INTER, FontFace::InterRegular), (Font::MonoRegular, FontFace::MonoRegular)] {
            for sign in ["☐", "☑", "☒", "✔", "✖", "✘"] {
                assert_eq!((one(sign, font).face, one(sign, font).is_blank), (face, false), "{sign}");
            }
            assert!(units("☐", font) == units("☑", font) && units("☐", font) == units("☒", font));
            assert_eq!(units("✔", font), units("✓", font));
        }
    }

    #[test]
    fn the_same_emoji_has_the_same_number() {
        assert_eq!(one("✈", INTER).glyph, one("✈\u{fe0f}", INTER).glyph);
        assert_eq!(one("1\u{20e3}", INTER).glyph, one("1\u{fe0f}\u{20e3}", INTER).glyph);
        assert_ne!(one("👍", INTER).glyph, one("👍🏽", INTER).glyph);
        assert_ne!(one("🇺🇸", INTER).glyph, one("🇬🇧", INTER).glyph);
        assert_ne!(one("🇽🇽", INTER).glyph, one("🇽🇾", INTER).glyph);
    }

    /// Letters are kept by their number, so one with the number of another would be drawn in its place. What no font has is no exception.
    #[test]
    fn no_two_letters_have_the_same_number() {
        let accents = || '\u{300}'..='\u{36f}';
        let accented = ('!'..='ʯ').chain(['漢', '\u{10ffff}']).flat_map(|c| accents().map(move |accent| [c, accent]));
        let flags = ('🇦'..='🇿').flat_map(|a| ('🇦'..='🇿').map(move |b| [a, b]));
        let pairs = || accented.clone().chain(flags.clone());
        for font in [COLUMNS, Font::MonoRegular] {
            let mut known = std::collections::HashMap::new();
            let mut kinds = 0;
            let texts =
                (0..=0x10_ffff).filter_map(char::from_u32).map(|c| ([c, '\0'], 1)).chain(pairs().map(|pair| (pair, 2)));
            for (chars, count) in texts {
                let mut bytes = [0; 8];
                let len = chars[..count].iter().fold(0, |at, c| at + c.encode_utf8(&mut bytes[at..]).len());
                let found = clusters(std::str::from_utf8(&bytes[..len]).unwrap(), font).next().unwrap();
                if found.is_blank {
                    continue;
                }
                let mut all = found.text.chars();
                let drawn = [all.next(), all.next()];
                kinds += usize::from(known.insert((found.face, found.glyph), drawn).is_none());
                assert_eq!(known.insert((found.face, found.glyph), drawn), Some(drawn), "{chars:?}");
            }
            assert!(kinds > 1_100_000, "{kinds}");
        }
    }

    #[test]
    fn emoji_are_taken_whole() {
        for emoji in [
            "🚀",
            "👍🏽",
            "👨\u{200d}👩\u{200d}👧",
            "👩\u{200d}💻",
            "❤\u{fe0f}\u{200d}🔥",
            "👩🏽\u{200d}❤\u{fe0f}\u{200d}💋\u{200d}👨🏽",
            "🏳\u{fe0f}\u{200d}🌈",
            "🇺🇸",
            "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "🇽🇽",
            "🇽",
        ] {
            for (font, wide) in [(INTER, 2560), (Font::MonoRegular, 2 * 1229)] {
                let found = one(emoji, font);
                assert_eq!((found.face, found.text, found.advance), (FontFace::Emoji, emoji, wide));
            }
        }
        // Flags are taken two letters at a time, whether there is such a flag or not.
        assert_eq!(routed("🇽🇺🇸🇬", INTER).iter().map(|found| found.1).collect::<Vec<_>>(), ["🇽🇺", "🇸🇬"]);
    }

    #[test]
    fn what_holds_unknown_sequences_together_is_not_seen() {
        let emoji = |text, len| (FontFace::Emoji, text, len);
        assert_eq!(routed("👩\u{200d}🦖", INTER), [emoji("👩", 7), emoji("🦖", 4)]);
        assert_eq!(routed("👩\u{200d}", INTER), [emoji("👩", 7)]);
        assert_eq!(routed("🚀🏽", INTER), [emoji("🚀", 8)]);
        assert_eq!(
            routed("🚀\u{fe0f}\u{200d}\u{200d}a", INTER),
            [emoji("🚀\u{fe0f}", 13), (FontFace::InterRegular, "a", 1)]
        );
        assert_eq!(routed("a\u{200d}b", INTER), [(FontFace::InterRegular, "a", 4), (FontFace::InterRegular, "b", 1)]);
        // Kept for emoji that are yet to come.
        assert_eq!(one("\u{1faff}", INTER).face, FontFace::Emoji);
        for unseen in ["\u{200d}", "\u{fe0f}", "\u{ad}", "\u{200b}", "\u{feff}", "\u{301}", "\r"] {
            assert_eq!((one(unseen, INTER).advance, one(unseen, INTER).is_blank), (0, true), "{unseen:?}");
        }
    }

    #[test]
    fn letters_and_their_accents_are_one() {
        for (apart, both) in
            [("e\u{301}", "é"), ("n\u{303}", "ñ"), ("U\u{308}", "Ü"), ("A\u{30a}", "Å"), ("c\u{327}", "ç")]
        {
            for font in ALL {
                let (found, wanted) = (one(apart, font), one(both, font));
                assert_eq!(
                    (found.face, found.text, found.advance, found.glyph),
                    (wanted.face, both, wanted.advance, wanted.glyph)
                );
                assert_eq!(found.range, 0..apart.len());
            }
        }
        // They are kerned as well.
        assert_eq!(units("Te\u{301}", INTER), units("Té", INTER));
        // Others are left to what draws them.
        let (x, found) = (one("x", INTER), one("x\u{301}", INTER));
        assert_eq!((found.text, found.advance), ("x\u{301}", x.advance));
        assert_ne!(found.glyph, one("x\u{302}", INTER).glyph);
    }

    #[test]
    fn what_a_font_lacks_comes_from_the_other() {
        assert_eq!(one("▃", INTER).face, FontFace::MonoRegular);
        assert_eq!(one("─", SEMI_BOLD).face, FontFace::MonoRegular);
        assert_eq!(one("❤", Font::MonoRegular).face, FontFace::InterRegular);
        // Nobody has these, but they are signs in the colour of the text.
        for sign in ["☓", "⚐"] {
            assert_eq!(routed(sign, INTER), [(FontFace::InterRegular, sign, 3)]);
        }
        assert_eq!((one("漢", INTER).face, one("漢", INTER).is_blank), (FontFace::InterRegular, false));
        assert_eq!(units("\t", Font::MonoRegular), units("    ", Font::MonoRegular));
    }

    /// Lines are broken between grapheme clusters, so no cluster may go across from one to the next.
    #[test]
    fn clusters_are_within_letters_whatever_the_text() {
        const PARTS: [&str; 36] = [
            "a",
            "AV",
            "“",
            "T",
            "let x = 12;",
            "\n",
            " ",
            "1",
            "#",
            "é",
            "e\u{301}",
            "\u{301}",
            "x\u{301}\u{302}",
            "\u{200d}",
            "\u{fe0f}",
            "\u{fe0e}",
            "\u{20e3}",
            "❤",
            "✔",
            "▲",
            "👩",
            "💻",
            "👩\u{200d}💻",
            "🏽",
            "👍🏽",
            "🇺",
            "🇸",
            "🇽",
            "🏴",
            "\u{e0067}",
            "\u{e007f}",
            "\u{ad}",
            "\u{200b}",
            "\t",
            "漢",
            "\u{feff}",
        ];
        let mut dice = 11_u64;
        let mut roll = |below: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % below as u64) as usize
        };
        for _ in 0..50_000 {
            let text: String = (0..roll(9)).map(|_| PARTS[roll(PARTS.len())]).collect();
            let font = ALL[roll(ALL.len())];
            let found: Vec<Cluster<'_>> = clusters(&text, font).collect();
            let style = Style { font, size: 2048.0, color: 0 };
            let sum: i32 = found.iter().map(|cluster| cluster.advance).sum();
            assert_eq!(style.width(&text), sum as f32, "{text:?} {font:?}");
            let starts: Vec<usize> = found.iter().map(|cluster| cluster.range.start).chain([text.len()]).collect();
            assert!(found.windows(2).all(|pair| pair[0].range.end == pair[1].range.start), "{text:?}");
            assert!(found.iter().all(|cluster| !cluster.range.is_empty() && cluster.advance >= 0), "{text:?}");
            for (at, letter) in text.grapheme_indices(true) {
                assert!(starts.contains(&at) && starts.contains(&(at + letter.len())), "{text:?} at {at}: {starts:?}");
            }
            for cluster in found.iter().filter(|cluster| !cluster.is_blank && cluster.face != FontFace::Emoji) {
                assert!(!cluster.text.contains(['\u{200d}', '\u{fe0f}', '\u{fe0e}', '\u{20e3}', '🏽']), "{text:?}");
            }
        }
    }
}
