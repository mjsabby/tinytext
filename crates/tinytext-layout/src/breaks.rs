//! Where a line may be broken, for English and emoji.
//!
//! This goes letter by letter, where a letter is a grapheme cluster: an emoji made of several characters is never taken apart.

use crate::letters::{letter_at, letter_start};
use core::iter;

/// Whether a line ends at a character whatever room there is.
#[inline]
pub(crate) fn is_line_break(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Whether a line may be broken after a character because it is a space. Spaces made to hold words together are not.
#[inline]
pub(crate) fn is_space(c: char) -> bool {
    c == '\u{200b}' || c.is_whitespace() && !holds_together(c)
}

#[inline]
fn holds_together(c: char) -> bool {
    matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}' | '\u{2060}' | '\u{feff}')
}

/// A hyphen that is only seen where a line is broken after it.
pub(crate) const SOFT_HYPHEN: char = '\u{ad}';

#[inline]
fn is_dash(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '–' | '—' | SOFT_HYPHEN)
}

/// Whether a character stays with what is next to it: punctuation, and signs such as those of currencies.
#[inline]
fn clings(c: char) -> bool {
    matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | '.' | ',' | '!' | '?' | ':' | ';' | '…' | '$' | '%')
        || matches!(c, '“' | '”' | '‘' | '’' | '€' | '£' | '¥' | '¢' | '‰')
        || holds_together(c)
}

#[inline]
fn is_ascii_clings(b: u8) -> bool {
    matches!(
        b,
        b'"' | b'\'' | b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'.' | b',' | b'!' | b'?' | b':' | b';' | b'$' | b'%'
    )
}

/// Whether a byte is printable ASCII other than `-` and `/`: it can never start a break or join with ASCII neighbours.
#[inline]
fn is_plain_word_byte(b: u8) -> bool {
    (b as i8) > (b' ' as i8) && b != b'-' && b != b'/'
}

/// Length of the leading run of plain word bytes. Short words finish inline; longer spans step in chunks on SIMD targets.
#[inline]
fn plain_word_len(bytes: &[u8]) -> usize {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_feature = "simd128"))]
    {
        let mut at = 0_usize;
        for &b in bytes.iter().take(16) {
            if !is_plain_word_byte(b) {
                return at;
            }
            at = at.saturating_add(1);
        }
        let rest = bytes.get(at..).unwrap_or_default();
        if rest.is_empty() { at } else { at.saturating_add(plain_word_len_long(rest)) }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_feature = "simd128")))]
    {
        bytes.iter().position(|&b| !is_plain_word_byte(b)).unwrap_or(bytes.len())
    }
}

/// Scans past a long run of plain word bytes in vector-friendly chunks.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_feature = "simd128"))]
#[inline(never)]
fn plain_word_len_long(bytes: &[u8]) -> usize {
    #[inline]
    fn branchless(b: u8) -> bool {
        ((b as i8) > (b' ' as i8)) & (b != b'-') & (b != b'/')
    }
    let mut at = 0_usize;
    // Keep `chunks_exact` rather than `as_chunks` (https://github.com/rust-lang/rust/issues/165050).
    #[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]
    let chunks = bytes.chunks_exact(32);
    for chunk in chunks {
        if !chunk.iter().fold(true, |ok, &b| ok & branchless(b)) {
            let offset = chunk.iter().position(|&b| !is_plain_word_byte(b)).unwrap_or(0);
            return at.saturating_add(offset);
        }
        at = at.saturating_add(32);
    }
    let tail = bytes.get(at..).unwrap_or_default();
    at.saturating_add(tail.iter().position(|&b| !is_plain_word_byte(b)).unwrap_or(tail.len()))
}

/// The places after which a line may be broken, as byte offsets, with the end of the text as the last one.
///
/// Lines are broken
///
/// - after spaces, and after a zero-width space (U+200B), but not at a space that does not break (U+00A0);
/// - after hyphens and dashes within a word: `well-|known`, `and—|then`. Not where the dash begins the word, as in `-5` and `--help`, not
///   between a hyphen and a digit, as in `2026-12-31`, and not next to punctuation or `$` and `%`;
/// - after a soft hyphen (U+00AD), which shows only then;
/// - after a slash between words of two letters or more: `and/|or`, but `N/A` and `1/2` stay whole;
/// - after line breaks, always.
///
/// ```
/// let text = "A well-known (and/or) $5-10 fix";
/// let ends: Vec<usize> = tinytext_layout::breaks(text).collect();
/// let parts: Vec<&str> = ends.iter().scan(0, |from, end| Some(&text[std::mem::replace(from, *end)..*end])).collect();
/// assert_eq!(parts, ["A ", "well-", "known ", "(and/", "or) ", "$5-10 ", "fix"]);
/// ```
pub fn breaks(text: &str) -> impl Iterator<Item = usize> {
    let bytes = text.as_bytes();
    // Whether the word so far is more than dashes and punctuation.
    let (mut at, mut is_inside) = (0_usize, false);
    iter::from_fn(move || {
        loop {
            if at >= bytes.len() {
                return None;
            }
            // Most of a text is printable ASCII between spaces. Scan past it in one pass.
            let rest = bytes.get(at..)?;
            let run = plain_word_len(rest);
            let after = at.saturating_add(run);
            let tail = rest.get(run..)?;
            match tail {
                [] => {
                    (at, is_inside) = (after, false);
                    return Some(after);
                }
                [b' ', next, ..] if (*next as i8) > (b' ' as i8) => {
                    (at, is_inside) = (after.saturating_add(1), false);
                    return Some(at);
                }
                [b'\n', ..] => {
                    (at, is_inside) = (after.saturating_add(1), false);
                    return Some(at);
                }
                [b'-', next, ..] if (*next as i8) > (b' ' as i8) => {
                    is_inside = is_inside || rest.get(..run).is_some_and(|s| s.iter().any(|&b| !is_ascii_clings(b)));
                    at = after.saturating_add(1);
                    if is_inside && !next.is_ascii_digit() && *next != b'-' && !is_ascii_clings(*next) {
                        return Some(at);
                    }
                    continue;
                }
                [b'/', n1, n2, ..] if n1.is_ascii() && n2.is_ascii() => {
                    let prev_ok = match after.checked_sub(2).and_then(|p| bytes.get(p..after)) {
                        Some([a, b]) if a.is_ascii() && b.is_ascii() => {
                            Some(a.is_ascii_alphabetic() && b.is_ascii_alphabetic())
                        }
                        None => Some(false),
                        _ => None,
                    };
                    if let Some(prev_alpha) = prev_ok {
                        is_inside = true;
                        at = after.saturating_add(1);
                        if prev_alpha && n1.is_ascii_alphabetic() && n2.is_ascii_alphabetic() {
                            return Some(at);
                        }
                        continue;
                    }
                    is_inside = is_inside || rest.get(..run).is_some_and(|s| s.iter().any(|&b| !is_ascii_clings(b)));
                    at = after;
                }
                [b] if b.is_ascii() => {
                    (at, is_inside) = (after.saturating_add(1), false);
                    return Some(at);
                }
                [next, ..] if next.is_ascii() => {
                    is_inside = is_inside || rest.get(..run).is_some_and(|s| s.iter().any(|&b| !is_ascii_clings(b)));
                    at = after;
                }
                // The last ASCII byte before non-ASCII can join with what comes next, such as an accent.
                _ => {
                    let skipped = run.saturating_sub(1);
                    is_inside =
                        is_inside || rest.get(..skipped).is_some_and(|s| s.iter().any(|&b| !is_ascii_clings(b)));
                    at = at.saturating_add(skipped);
                }
            }
            let (start, (c, end, next)) = (at, letter_at(text, at)?);
            at = end;
            let Some(next) = next else { return Some(at) };
            if is_space(c) {
                is_inside = false;
                // Several spaces are one, and a line break ends the line after them.
                if is_line_break(c) || !is_space(next) {
                    return Some(at);
                }
                continue;
            }
            let may_break = if is_dash(c) {
                let is_number = c == '-' && next.is_ascii_digit();
                is_inside && !is_number && !is_dash(next) && !is_space(next) && !clings(next)
            } else {
                c == '/' && is_between_words(text, start, at)
            };
            is_inside |= !is_dash(c) && !clings(c);
            if may_break {
                return Some(at);
            }
        }
    })
}

/// Whether there are two letters of the alphabet or more on both sides of something.
fn is_between_words(text: &str, start: usize, end: usize) -> bool {
    let rest = |at: usize| text.get(at..).unwrap_or_default();
    let before = |at: usize| {
        at.checked_sub(1).map(|at| letter_start(text, at)).filter(|at| rest(*at).starts_with(char::is_alphabetic))
    };
    before(start).and_then(before).is_some() && rest(end).chars().take(2).filter(|c| c.is_alphabetic()).count() == 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Dice;
    use unicode_segmentation::UnicodeSegmentation;

    /// Reference break finder going one grapheme cluster at a time, without ASCII fast paths.
    fn reference_breaks(text: &str) -> Vec<usize> {
        let mut letters = text.grapheme_indices(true).peekable();
        let (mut is_inside, mut run, mut out) = (false, 0_usize, Vec::new());
        while let Some((at, letter)) = letters.next() {
            let (end, c) = (at.saturating_add(letter.len()), letter.chars().next().unwrap());
            let Some(next) = letters.peek().and_then(|(_, next)| next.chars().next()) else {
                out.push(end);
                break;
            };
            if is_space(c) {
                (is_inside, run) = (false, 0);
                if is_line_break(c) || !is_space(next) {
                    out.push(end);
                }
                continue;
            }
            let may_break = if is_dash(c) {
                let is_number = c == '-' && next.is_ascii_digit();
                is_inside && !is_number && !is_dash(next) && !is_space(next) && !clings(next)
            } else {
                let goes_on = || {
                    text.get(end..).is_some_and(|rest| rest.chars().take(2).filter(|c| c.is_alphabetic()).count() == 2)
                };
                c == '/' && run >= 2 && goes_on()
            };
            is_inside |= !is_dash(c) && !clings(c);
            run = if c.is_alphabetic() { run.saturating_add(1) } else { 0 };
            if may_break {
                out.push(end);
            }
        }
        out
    }

    #[test]
    fn scanning_bytes_agrees_with_graphemes() {
        let mut dice = Dice(47);
        let parts = [
            " ",
            "  ",
            "-",
            "--",
            "/",
            "a",
            "ox",
            "3",
            "%",
            "$",
            "()",
            ":",
            "?",
            "'",
            "\n",
            "\r\n",
            "\t",
            "e\u{301}",
            "—",
            "👍",
            "abcdefghijklmnop",
            "abcdefghijklmnopqrstuvwxyz0123456789",
        ];
        for _ in 0..2_000 {
            let text: String = (0..dice.roll(120)).map(|_| parts[dice.roll(parts.len())]).collect();
            assert_eq!(breaks(&text).collect::<Vec<_>>(), reference_breaks(&text), "{text:?}");
        }
    }

    #[test]
    fn separators_at_the_edges_of_blocks_keep_their_context() {
        for n in [7_usize, 8, 15, 16, 31, 32, 47, 48, 63, 64, 511, 512] {
            for tail in ["  end", "-word", "/or", "/éé", "-(-x", "-.---👍", " \u{301}X", "\r\n", "-\t", "👩‍💻"]
            {
                for len in n.saturating_sub(4)..=n.saturating_add(1) {
                    let text = format!("{}{tail}", "a".repeat(len));
                    assert_eq!(breaks(&text).collect::<Vec<_>>(), reference_breaks(&text), "{text:?}");
                }
            }
        }
    }

    /// The text with a bar wherever it may be broken, but for its end.
    fn marked(text: &str) -> String {
        let (mut out, mut from) = (String::new(), 0);
        for end in breaks(text) {
            out.push_str(&text[from..end]);
            out.push_str(if end < text.len() { "|" } else { "" });
            from = end;
        }
        assert_eq!(from, text.len());
        out
    }

    #[test]
    fn lines_break_after_spaces() {
        for whole in [
            "one |two  |three ",
            "no\u{a0}break |here",
            "\u{2003}|wide\u{2003}|space",
            "zero\u{200b}|width",
            "tab\t|stop",
            "",
        ] {
            assert_eq!(marked(&whole.replace('|', "")), whole);
        }
    }

    #[test]
    fn lines_break_after_dashes_inside_words() {
        for whole in [
            "well-|known",
            "pages |10–|20",
            "and—|then",
            "two--|dashes",
            "ex\u{ad}|am\u{ad}|ple",
            "a |- |b |— |c",
            // A sign, an option, a date, a telephone number.
            "-5 |−5 |--help |-x |(-x) |2026-12-31 |555-0100",
        ] {
            assert_eq!(marked(&whole.replace('|', "")), whole);
        }
    }

    #[test]
    fn punctuation_and_signs_stay_with_what_they_are_next_to() {
        for whole in [
            "(pre-)market |\"well-\" |wait—\" |said—(so)",
            "US-$5 |$1,234.50 |(5-%) |[x], |y! |z?",
            "e.g. |“quoted-” |it’s |no-\u{a0}break",
        ] {
            assert_eq!(marked(&whole.replace('|', "")), whole);
        }
    }

    #[test]
    fn slashes_break_between_words_only() {
        let whole = "and/|or |N/A |w/o |1/2 |3M/1Y |https://example.com/|very/|long?a=b";
        assert_eq!(marked(&whole.replace('|', "")), whole);
    }

    #[test]
    fn line_breaks_always_break() {
        let whole = "a \n|\n|b\r\n|\r\n|c\u{2028}|d\n";
        assert_eq!(marked(&whole.replace('|', "")), whole);
    }

    #[test]
    fn emoji_stay_whole() {
        let whole = "👩\u{200d}💻 |👨\u{200d}👩\u{200d}👧 |🇺🇸🇬🇧 |❤\u{fe0f} |👍🏽 |1\u{fe0f}\u{20e3} |ok-|👍";
        assert_eq!(marked(&whole.replace('|', "")), whole);
    }
}
