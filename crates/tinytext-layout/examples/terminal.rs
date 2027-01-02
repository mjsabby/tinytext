//! Lays text out for a terminal, where every letter is one or two columns wide.
//!
//!     cargo run --example terminal -- 40 center "Some text to be laid out"

use tinytext_layout::{Align, Extent, Measure, Text};
use unicode_segmentation::UnicodeSegmentation;

struct Terminal;

impl Measure for Terminal {
    /// There is one font, and no more to say of it.
    type Style = ();

    fn width(&self, text: &str, _: &()) -> f32 {
        // Emoji take two columns, however many characters they are made of.
        let columns = |letter: &str| match letter.chars().next() {
            Some('\u{200b}' | '\u{ad}') | None => 0.0,
            Some('\u{1f000}'..) => 2.0,
            Some(_) => 1.0,
        };
        text.graphemes(true).map(columns).sum()
    }

    fn extent(&self, _: &()) -> Extent {
        Extent { above: 1.0, below: 0.0 }
    }
}

const SAMPLE: &str = "Text is broken into lines at spaces, and after the hyphens of well-known words. It keeps $1,234.50 and (-5%) in one \
    piece, and emoji such as 🎉 and 👍🏽 as well.\n\nA line break in the text ends a line, whatever room there is.";

fn main() {
    let mut given = std::env::args().skip(1);
    let width = given.next().and_then(|width| width.parse().ok()).unwrap_or(44);
    let align = match given.next().as_deref() {
        Some("center") => Align::Center,
        Some("end") => Align::End,
        _ => Align::Start,
    };
    let said = given.next().unwrap_or_else(|| SAMPLE.to_owned());
    let text = Text::new(&said, &(), &Terminal);
    let layout = text.lay_out(Some(width as f32), align);
    println!("┌{}┐", "─".repeat(width));
    for line in &layout.lines {
        let pieces = layout.pieces.iter().skip(line.pieces.start).take(line.pieces.len());
        let words: String = pieces.map(|piece| piece.text(&said)).collect();
        let (left, words) = (line.x.round() as usize, words.trim_end());
        let right = (width as f32 - line.x.round() - text_width(words)).max(0.0) as usize;
        println!("│{}{words}{}│", " ".repeat(left), " ".repeat(right));
    }
    println!("└{}┘", "─".repeat(width));
}

fn text_width(text: &str) -> f32 {
    Terminal.width(text, &())
}
