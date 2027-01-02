//! Tiny text layout and editing, for anything that can measure and draw text.
//!
//! A browser canvas can say how wide a piece of text is, and can draw it. It knows nothing of lines, paragraphs, carets or selections. That
//! is what this is for: you implement [`Measure`], or give two closures to [`MeasureWith`], and get
//!
//! - [`Text`]: text in one style or several, broken into lines and aligned. It can stream lines through [`Text::lay_out_with`] with no
//!   allocator at all, or come back as a `Layout` when the default `alloc` feature is enabled.
//! - `Editor` (with `alloc`): text with a caret and a selection, which moves and edits as people expect of a text box.
//! - [`breaks`] and [`ellipsis_end`] (plus `ellipsis` with `alloc`), which those are made of, for when they are all you need.
//!
//! It is made for English and emoji, from left to right. See [`breaks`] for where lines are broken.
//!
//! There is no need for a standard library, and with `default-features = false` no need for an allocator either. With the default `alloc`
//! feature, memory is asked for only to keep a `Layout`, a label or the text of an `Editor`, and `Text::lay_out_into` and `ellipsis_into` use
//! what is there already.
//!
//! ```
//! use core::ops::ControlFlow;
//! use tinytext_layout::{Align, Extent, Measure, Text};
//!
//! /// Every letter is as wide as every other, as in a terminal.
//! struct Terminal;
//!
//! impl Measure for Terminal {
//!     type Style = ();
//!     fn width(&self, text: &str, _: &()) -> f32 {
//!         text.chars().count() as f32
//!     }
//!     fn extent(&self, _: &()) -> Extent {
//!         Extent { above: 1.0, below: 0.0 }
//!     }
//! }
//!
//! let text = Text::new("The quick brown fox", &(), &Terminal);
//! let mut lines = Vec::new();
//! let _ = text.lay_out_with(Some(10.0), Align::Start, |_, pieces| {
//!     for piece in pieces {
//!         lines.push((piece.baseline, piece.text(text.text)));
//!     }
//!     ControlFlow::<()>::Continue(())
//! });
//! assert_eq!(lines, [(1.0, "The quick "), (2.0, "brown fox")]);
//! ```
//!
//! # Images and other things in a line
//!
//! A style is whatever you make it, so it can just as well be a picture. Put a character in the text for it, such as U+FFFC, give that a
//! [`Run`] with a style that says so, and have [`Measure`] answer with the picture's size. The line makes room for it, and you draw it where
//! its [`Piece`] is.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(all(feature = "canvas", target_arch = "wasm32"))]
extern crate std;

mod breaks;
#[cfg(all(feature = "canvas", target_arch = "wasm32"))]
pub mod canvas;
#[cfg(feature = "alloc")]
mod editor;
mod layout;
mod letters;
#[cfg(test)]
mod testing;

/// What the README says compiles.
#[cfg(all(doctest, feature = "alloc"))]
#[doc = include_str!("../README.md")]
struct Readme;

#[cfg(feature = "alloc")]
use alloc::boxed::Box;
#[cfg(feature = "alloc")]
use alloc::rc::Rc;
#[cfg(all(feature = "alloc", target_has_atomic = "ptr"))]
use alloc::sync::Arc;
pub use breaks::breaks;
use core::marker::PhantomData;
#[cfg(feature = "alloc")]
pub use editor::{Editor, Erase, Motion, Pick};
pub use layout::{Align, Ending, Line, Piece, Pieces, Run, Size, Text, ellipsis_end};
#[cfg(feature = "alloc")]
pub use layout::{Layout, ellipsis, ellipsis_into};

/// Something that draws text, and says how much room that takes.
pub trait Measure {
    /// What text looks like: a font and its size, for the most part. It can hold anything else you want to know when you draw it.
    type Style;

    /// How wide a piece of text is, with all spaces in it. There are no line breaks in it.
    fn width(&self, text: &str, style: &Self::Style) -> f32;

    /// How far a line with text in a style reaches above its baseline and below it.
    fn extent(&self, style: &Self::Style) -> Extent;
}

/// Measures text with two closures, for when there is no type to implement [`Measure`] for. One says how wide text is, and the other how far a line
/// reaches above its baseline and below it.
///
/// ```
/// use tinytext_layout::{Extent, MeasureWith, Text};
///
/// // A style is whatever the closures take. Here it is how wide a letter is.
/// let measure = MeasureWith::new(
///     |text: &str, wide: &f32| text.chars().count() as f32 * wide,
///     |wide: &f32| Extent { above: wide * 2.0, below: 0.0 },
/// );
/// assert_eq!(Text::new("The quick brown fox", &8.0, &measure).longest_word(), 40.0);
/// ```
///
/// Closures have no names, but functions do. That is of use to keep an `Editor` somewhere:
///
/// ```
/// use tinytext_layout::{Extent, MeasureWith};
///
/// type Terminal = MeasureWith<(), fn(&str, &()) -> f32, fn(&()) -> Extent>;
/// let measure: Terminal = MeasureWith::new(|text, _| text.chars().count() as f32, |_| Extent { above: 1.0, below: 0.0 });
/// ```
pub struct MeasureWith<S, W, E> {
    width: W,
    extent: E,
    style: PhantomData<fn(&S)>,
}

impl<S, W: Fn(&str, &S) -> f32, E: Fn(&S) -> Extent> MeasureWith<S, W, E> {
    /// Takes what [`Measure::width`] and [`Measure::extent`] are to do.
    pub const fn new(width: W, extent: E) -> Self {
        Self { width, extent, style: PhantomData }
    }
}

impl<S, W: Fn(&str, &S) -> f32, E: Fn(&S) -> Extent> Measure for MeasureWith<S, W, E> {
    type Style = S;

    fn width(&self, text: &str, style: &S) -> f32 {
        (self.width)(text, style)
    }

    fn extent(&self, style: &S) -> Extent {
        (self.extent)(style)
    }
}

macro_rules! measure_through {
    ($($pointer:ty),*) => {$(
        impl<M: Measure + ?Sized> Measure for $pointer {
            type Style = M::Style;

            fn width(&self, text: &str, style: &M::Style) -> f32 {
                (**self).width(text, style)
            }

            fn extent(&self, style: &M::Style) -> Extent {
                (**self).extent(style)
            }
        }
    )*};
}
measure_through!(&M);
#[cfg(feature = "alloc")]
measure_through!(Box<M>, Rc<M>);
#[cfg(all(feature = "alloc", target_has_atomic = "ptr"))]
measure_through!(Arc<M>);

/// How far a line reaches above its baseline and below it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extent {
    /// Up from the baseline.
    pub above: f32,
    /// Down from the baseline.
    pub below: f32,
}

impl Extent {
    /// For a font with this ascent and descent in lines that are `leading` high. What a line is higher than its font is above and below it in
    /// equal parts.
    pub fn of_font(ascent: f32, descent: f32, leading: f32) -> Self {
        let above = (leading + ascent - descent) / 2.0;
        Self { above, below: leading - above }
    }

    /// What takes both.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self { above: self.above.max(other.above), below: self.below.max(other.below) }
    }
}

/// A place, from the top-left corner of the text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// To the right.
    pub x: f32,
    /// Down.
    pub y: f32,
}

/// A box, from the top-left corner of the text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Its left edge.
    pub x: f32,
    /// Its top edge.
    pub y: f32,
    /// Its width.
    pub w: f32,
    /// Its height.
    pub h: f32,
}

impl Rect {
    /// Its right edge.
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    /// Its bottom edge.
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// The smallest box around both.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self { x, y, w: self.right().max(other.right()) - x, h: self.bottom().max(other.bottom()) - y }
    }
}
