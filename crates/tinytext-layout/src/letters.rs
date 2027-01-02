//! Letters and words, and where they begin and end.
//!
//! A letter is a grapheme cluster: what a reader takes for one, however many characters it is made of. Nothing is kept of where they are, as it
//! is found out from the text around a place.

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// Whether a character is a letter of its own wherever it is next to another one of these. Most English and emoji are, and have nothing to be
/// looked up in Unicode's tables.
#[inline]
pub(crate) fn is_plain(c: char) -> bool {
    c.is_ascii() && c != '\r'
        || matches!(c, '\u{80}'..='\u{2ff}' | '\u{2000}'..='\u{200b}' | '\u{2010}'..='\u{20cf}')
        || matches!(c, '\u{1f300}'..='\u{1f3fa}' | '\u{1f400}'..='\u{1faff}')
}

/// Whether a non-control character always forms a single cluster with a trailing `Extend` mark (accent, variation selector, or skin tone)
/// and breaks before any following `is_plain` character.
#[inline]
fn is_plain_base(c: char) -> bool {
    matches!(c, ' '..='~' | '\u{1f300}'..='\u{1f3fa}' | '\u{1f400}'..='\u{1faff}')
}

/// A letter that begins at a place: its first character, where it ends, and the first character of the letter after it.
#[inline]
pub(crate) fn letter_at(text: &str, at: usize) -> Option<(char, usize, Option<char>)> {
    let rest = text.get(at..)?;
    if let [b, next, ..] = rest.as_bytes()
        && *b < 0x80
        && *b != b'\r'
        && *next < 0x80
        && *next != b'\r'
    {
        return Some((char::from(*b), at.wrapping_add(1), Some(char::from(*next))));
    }
    let mut chars = rest.chars();
    let (c, next) = (chars.next()?, chars.next());
    if is_plain(c) && next.is_none_or(is_plain) {
        return Some((c, at.wrapping_add(c.len_utf8()), next));
    }
    // Common two-codepoint clusters (e.g. `👍🏽`, `e\u{301}`, `❤\u{fe0f}`) followed by plain text or end of text.
    if is_plain_base(c)
        && let Some(ext) = next
        && matches!(ext, '\u{300}'..='\u{36f}' | '\u{fe0e}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}')
    {
        let third = chars.next();
        if third.is_none_or(is_plain) {
            return Some((c, at.wrapping_add(c.len_utf8().wrapping_add(ext.len_utf8())), third));
        }
    }
    letter_at_grapheme(rest, at, c)
}

#[cold]
#[inline(never)]
fn letter_at_grapheme(rest: &str, at: usize, c: char) -> Option<(char, usize, Option<char>)> {
    let (letter, others) = rest.split_at_checked(rest.graphemes(true).next()?.len())?;
    Some((c, at.wrapping_add(letter.len()), others.chars().next()))
}

/// Where the letter ends that begins at a place.
#[inline]
pub(crate) fn letter_end(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    if let Some([b, next, ..]) = bytes.get(at..)
        && *b < 0x80
        && *b != b'\r'
        && *next < 0x80
        && *next != b'\r'
    {
        return at.wrapping_add(1);
    }
    letter_at(text, at).map_or(at, |(_, end, _)| end)
}

/// Where the letter begins that a place is in. Between two letters, that is the place itself.
#[inline]
pub(crate) fn letter_start(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    if at == 0 || at >= bytes.len() {
        return at.min(bytes.len());
    }
    if let (Some(&prev), Some(&curr)) = (bytes.get(at.wrapping_sub(1)), bytes.get(at))
        && prev < 0x80
        && prev != b'\r'
        && curr < 0x80
    {
        return at;
    }
    letter_start_slow(text, at)
}

#[cold]
#[inline(never)]
fn letter_start_slow(text: &str, at: usize) -> usize {
    let at = text.floor_char_boundary(at);
    let (before, after) = text.split_at_checked(at).unwrap_or_default();
    match (before.chars().next_back(), after.chars().next()) {
        (Some(before), Some(after)) if !is_plain(before) || !is_plain(after) => {
            let mut cursor = GraphemeCursor::new(at, text.len(), true);
            if cursor.is_boundary(text, 0) == Ok(true) {
                return at;
            }
            cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
        }
        _ => at,
    }
}

/// The last place between two letters of a text for which something is so, or else its start. It has to be so up to some place, and not after
/// that.
#[cfg(any(feature = "alloc", test))]
pub(crate) fn last_place(text: &str, mut is_so: impl FnMut(usize) -> bool) -> usize {
    // It is so at `low`, and not at `high`. Most of a very long text is far beyond the place, so do not go there at once.
    let (mut low, mut high, mut step) = (0_usize, text.len(), 32_usize);
    loop {
        let middle = letter_start(text, low.midpoint(high).min(low.saturating_add(step)));
        let at = if middle > low { middle } else { letter_end(text, low) };
        if at <= low || at >= high {
            return low;
        }
        if is_so(at) {
            (low, step) = (at, step.saturating_mul(2));
        } else {
            high = at;
        }
    }
}

/// Like [`last_place`], for a monotonic width measurement `width_at(len) <= room`. Uses linear interpolation with a binary-search fallback so
/// long words and labels finish in a few probes, and returns `(offset, width_at(offset))`.
#[inline]
pub(crate) fn last_place_within(
    text: &str,
    room: f32,
    hint: usize,
    mut width_at: impl FnMut(usize) -> f32,
) -> (usize, f32) {
    let len = text.len();
    if len == 0 {
        return (0, 0.0);
    }
    let (mut low, mut low_w) = (0_usize, 0.0_f32);
    let (mut high, mut high_w) = (len, f32::NAN);
    let (mut step, mut interp_streak) = (hint.max(1), 0_u8);
    loop {
        let span = high.wrapping_sub(low);
        let raw = if span >= 16 && high_w.is_finite() && high_w > low_w && room >= low_w && interp_streak < 2 {
            interp_streak = interp_streak.wrapping_add(1);
            let frac = (room - low_w) / (high_w - low_w);
            let delta = ((span as f32 * frac) as usize).clamp(1, span.saturating_sub(1).max(1));
            low.wrapping_add(delta)
        } else if span >= 16 && !high_w.is_finite() && low > 0 && low_w > 0.0 && room > low_w && interp_streak < 2 {
            interp_streak = interp_streak.wrapping_add(1);
            let est = ((low as f32) * (room / low_w)) as usize;
            // Slightly overshoot the estimate so the next probe brackets `high` tightly.
            let target = est.saturating_add(1).max(low.saturating_add(1));
            target.min(low.midpoint(high))
        } else {
            interp_streak = 0;
            low.midpoint(high).min(low.saturating_add(step))
        };
        let middle = letter_start(text, raw);
        let at = if middle > low { middle } else { letter_end(text, low) };
        if at <= low || at >= high {
            return (low, low_w);
        }
        let w = width_at(at);
        if w <= room {
            (low, low_w, step) = (at, w, step.saturating_mul(2));
        } else {
            (high, high_w) = (at, w);
        }
    }
}

/// Where words begin, and what is between words, with the end of the text as the last one. The first of these is at or before a place. Unless
/// that is the start of the text, a word begins there, and not a space.
#[cfg(any(feature = "alloc", test))]
pub(crate) fn words_from(text: &str, at: usize) -> impl Iterator<Item = usize> {
    // Whatever is before it, a word begins at an ASCII letter after a space.
    let begins = |at: &usize| {
        let pair = text.as_bytes().get(at.saturating_sub(1)..).and_then(<[u8]>::first_chunk);
        pair.is_some_and(|[before, after]| matches!(before, b' ' | b'\n') && after.is_ascii_alphanumeric())
    };
    let from = (1..=at).rev().find(begins).unwrap_or(0);
    let words = text.get(from..).unwrap_or_default().split_word_bound_indices();
    words.map(move |(at, _)| from.saturating_add(at)).chain([text.len()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Dice;

    #[test]
    fn plain_characters_are_letters_of_their_own() {
        for c in (0..0x20000).filter_map(char::from_u32).filter(|c| is_plain(*c)) {
            for text in [format!("{c}a"), format!("a{c}"), format!("{c}{c}"), format!("\n{c}\n"), format!("–{c}é")] {
                assert_eq!(text.graphemes(true).count(), text.chars().count(), "{text:?}");
            }
        }
    }

    /// Whatever the text, what is found out from around a place is what one would find by going through all of it.
    #[test]
    fn letters_and_words_are_where_they_are_in_the_whole_text() {
        const PARTS: [&str; 24] = [
            "a",
            "b1",
            " ",
            "  ",
            "\n",
            "\r",
            "\r\n",
            "é",
            "e\u{301}",
            "\u{301}",
            "👩\u{200d}💻",
            "\u{200d}",
            "💻",
            "🇺",
            "🇺🇸",
            "👍🏽",
            "\u{600}",
            "\u{ad}",
            "\u{a0}",
            "don't",
            "3.14",
            "“x”",
            "क्षि",
            "한국",
        ];
        let mut dice = Dice(11);
        for _ in 0..20_000 {
            let text: String = (0..dice.roll(10)).map(|_| PARTS[dice.roll(PARTS.len())]).collect();
            let letters: Vec<usize> = text.grapheme_indices(true).map(|(at, _)| at).chain([text.len()]).collect();
            let words: Vec<usize> = text.split_word_bound_indices().map(|(at, _)| at).chain([text.len()]).collect();
            for at in 0..=text.len() {
                let start = letters.iter().rev().copied().find(|letter| *letter <= at);
                assert_eq!(Some(letter_start(&text, at)), start, "{text:?} at {at}");
                let found = last_place(&text, |place| place <= at);
                assert_eq!(Some(found), letters.iter().rev().copied().find(|l| *l <= at && *l < text.len().max(1)));
                let (found, all) = (words_from(&text, at).collect::<Vec<_>>(), &words);
                assert!(all.ends_with(&found) && found[0] <= at, "{text:?} at {at}: {found:?}");
            }
            for pair in letters.windows(2) {
                assert_eq!(letter_end(&text, pair[0]), pair[1], "{text:?}");
            }
        }
    }
}
