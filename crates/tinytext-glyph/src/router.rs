//! Which font each letter of a text is drawn with, and how far it is from there to the next.
//!
//! Measuring and drawing both go through [`clusters`], so text ends where it was said to end.

use crate::generated_tables::{INTER_REGULAR, INTER_SEMI_BOLD, MONO};
use crate::tables::{EmojiNode, Inter, is_blank, is_pictographic, place_of, with_accent};
use core::iter::FusedIterator;
use core::ops::Range;

/// All distances in fonts are in so many parts of the font's size.
pub const UNITS_PER_EM: f32 = 2048.0;

const TEXT_STYLE: char = '\u{fe0e}';
const EMOJI_STYLE: char = '\u{fe0f}';
const JOINER: char = '\u{200d}';

/// How far it is from an emoji to what comes after it. Every platform has other emoji, and those are made to fit into this.
const EMOJI_WIDTH: i32 = 2560;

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
    #[inline]
    fn inter(self) -> Option<(&'static Inter, [FontFace; 2], bool)> {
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
    pub fn width(&self, text: &str) -> f32 {
        self.units(clusters(text, self.font).fold(0_i32, |sum, cluster| sum.saturating_add(cluster.advance)))
    }

    /// How far the font reaches above the baseline.
    pub fn ascent(&self) -> f32 {
        self.units(self.font.inter().map_or(MONO.above, |(inter, ..)| inter.above).into())
    }

    /// How far the font reaches below the baseline.
    pub fn descent(&self) -> f32 {
        self.units(self.font.inter().map_or(MONO.below, |(inter, ..)| inter.below).into())
    }

    fn units(&self, units: i32) -> f32 {
        units as f32 * self.size / UNITS_PER_EM
    }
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
pub fn clusters(text: &str, font: Font) -> Clusters<'_> {
    Clusters { text, font, at: 0, ahead: Found::first_of(text, font) }
}

/// What [`clusters`] gives.
#[derive(Clone, Debug)]
pub struct Clusters<'t> {
    text: &'t str,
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
        let (start, end) = (self.at, self.at.saturating_add(found.len));
        self.at = end;
        self.ahead = Found::first_of(self.text.get(end..).unwrap_or_default(), self.font);
        let kern = self.ahead.as_ref().map_or(0, |next| found.kern(next, self.font));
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
struct Found<'t> {
    face: FontFace,
    glyph: u32,
    drawn: &'t str,
    /// How many bytes of the text it takes.
    len: usize,
    advance: i32,
    is_blank: bool,
    /// Where it is in the tables, if it can be kerned.
    place: Option<usize>,
}

// Above all characters, so that no two things have the same number.
const KNOWN_EMOJI: u32 = 1 << 30;
const ACCENTED: u32 = 1 << 31;
const FLAG: u32 = 1 << 29;

impl<'t> Found<'t> {
    #[inline]
    fn first_of(text: &'t str, font: Font) -> Option<Self> {
        // Most of a text is ASCII, which nothing but an accent or the like can change.
        match text.as_bytes() {
            [b' '..=b'~', next, ..] if !next.is_ascii() => {}
            [c @ b' '..=b'~', ..] => return Some(Self::letter(char::from(*c), text.get(..1)?, font)),
            _ => {}
        }
        Self::first_of_any(text, font)
    }

    #[inline(never)]
    fn first_of_any(text: &'t str, font: Font) -> Option<Self> {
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
                    Self { glyph: ACCENTED | above | u32::from(c), drawn, is_blank: false, place: None, ..found }
                }
            };
        }
        found.len = len.saturating_add(joined(text.get(len..)?, is_joiner));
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
        let place = place.filter(|_| is_kerned);
        Self { face, glyph: c.into(), drawn, len: drawn.len(), advance, is_blank, place }
    }

    /// The longest emoji that a text begins with. Nothing if it begins with something else, or if this is to be text.
    fn emoji(text: &'t str, c: char, next: Option<char>, font: Font) -> Option<Self> {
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
        let (drawn, len) = (text.get(..len)?, len.saturating_add(rest));
        Some(Self { face: FontFace::Emoji, glyph, drawn, len, advance, is_blank: false, place: None })
    }

    #[inline]
    fn kern(&self, next: &Self, font: Font) -> i32 {
        match (self.place, next.place) {
            (Some(left), Some(right)) if self.face == next.face => {
                font.inter().map_or(0, |(inter, ..)| inter.kern(left, right).into())
            }
            _ => 0,
        }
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
        const PARTS: [&str; 32] = [
            "a",
            "AV",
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
