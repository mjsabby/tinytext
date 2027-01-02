//! What the tests measure and draw lots with.
#![allow(clippy::arithmetic_side_effects)]

use crate::{Extent, Measure};
use unicode_segmentation::UnicodeSegmentation;

/// How wide every letter is, and how high a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub wide: f32,
    pub high: f32,
}

/// All letters are of one width, and what cannot be seen has none.
pub struct Typewriter;

impl Measure for Typewriter {
    type Style = Look;

    fn width(&self, text: &str, style: &Look) -> f32 {
        assert!(!text.contains(['\n', '\r']), "a line break was measured");
        text.graphemes(true).filter(|letter| *letter != "\u{ad}").count() as f32 * style.wide
    }

    fn extent(&self, style: &Look) -> Extent {
        Extent { above: style.high * 0.8, below: style.high * 0.2 }
    }
}

/// The same numbers every time.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
}
