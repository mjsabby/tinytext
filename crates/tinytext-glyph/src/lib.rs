//! Measures text in Inter and JetBrains Mono, and turns it into quads for the GPU. For English, code and emoji.
//!
//! [`tinytext_layout`] wants to know how wide text is, and says where it goes. This knows that for a few fonts from tables made ahead of time, and
//! has each letter drawn once by whatever the platform draws text with:
//!
//! - [`Fonts`] measures text in a [`Style`]. It is a [`Measure`](tinytext_layout::Measure), with kerning and figures for columns.
//! - [`clusters`] takes text apart into letters and emoji, each with the font that has it. Measuring and drawing both go by this.
//! - [`Atlas`] keeps what was drawn in two pictures, one for text and one for emoji. A [`GlyphBackend`] draws it there: a browser's
//!   `OffscreenCanvas`, CoreText, DirectWrite, or whatever you have.
//! - [`Atlas::frame`] gives a [`GlyphQuad`] for each letter, for a single instanced draw call.
//!
//! It knows nothing of font files, GPUs, browsers or operating systems. It needs no standard library and no allocator.
//!
//! ```
//! use core::ops::ControlFlow;
//! use tinytext_glyph::{Atlas, AtlasKind, AtlasSlot, Font, FontFace, Fonts, GlyphBackend, GlyphQuad, RasterMetrics, Style};
//! use tinytext_layout::{Align, Run, Text};
//!
//! /// Draws nothing, but says that every letter is a box.
//! struct Boxes;
//!
//! impl GlyphBackend for Boxes {
//!     fn rasterize_into_atlas(
//!         &mut self,
//!         face: FontFace,
//!         _cluster: &str,
//!         size_px: u16,
//!         alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
//!     ) -> Option<RasterMetrics> {
//!         let kind = if face == FontFace::Emoji { AtlasKind::ColorRgba } else { AtlasKind::MaskR8 };
//!         let slot = alloc(kind, size_px / 2, size_px)?;
//!         // Here the letter is written into the slot.
//!         Some(RasterMetrics { slot, bearing_x: 0, bearing_y: size_px as i16 })
//!     }
//! }
//!
//! let name = Style { font: Font::InterSemiBold { tnum: false }, size: 14.0, leading: 20.0, color: 0xffff_ffff };
//! let change = Style { font: Font::InterRegular { tnum: true }, color: 0xff50_c878, ..name };
//! let runs = [Run::new(4..11, change)];
//! let text = Text { runs: &runs, ..Text::new("AAPL +1.46% 🚀", &name, &Fonts) };
//!
//! let (mut atlas, mut quads) = (Atlas::<256>::new(512), [GlyphQuad::default(); 64]);
//! let drawn = atlas.frame(&mut Boxes, 2.0, &mut quads, |painter| {
//!     let _ = text.lay_out_with(Some(300.0), Align::Start, |_, pieces| {
//!         painter.pieces(&text, pieces, 10.0, 10.0);
//!         ControlFlow::<()>::Continue(())
//!     });
//! });
//! assert_eq!((drawn.quads, drawn.left_out), (11, 0));
//! ```
//!
//! What draws the letters has to use the same fonts as the tables were made from. Inter has to have `opsz` at 14, whatever its size: a browser
//! sets that by the size unless it is told not to, and letters are narrower then.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

mod atlas;
#[rustfmt::skip]
mod generated_tables;
mod quad;
mod router;
mod tables;

/// What the README says compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use atlas::{Atlas, AtlasKind, AtlasSlot, BORDER, GlyphBackend, RasterMetrics};
pub use quad::{Drawn, GlyphQuad, IS_COLOR, Painter};
pub use router::{Cluster, Clusters, Font, FontFace, Fonts, Style, UNITS_PER_EM, clusters};
