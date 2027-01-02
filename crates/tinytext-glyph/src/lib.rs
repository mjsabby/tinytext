//! Measures text in Inter and JetBrains Mono, and turns it into quads for the GPU. For English, code and emoji.
//!
//! It knows how wide text is from tables made ahead of time, and has each letter drawn once by whatever the platform draws text with:
//!
//! - [`Style::width`] measures a line of text, with kerning and figures for columns.
//! - [`clusters`] takes text apart into letters and emoji, each with the font that has it. Measuring and drawing both go by this.
//! - [`Atlas`] keeps what was drawn in two pictures, one for text and one for emoji. A [`GlyphBackend`] draws it there: a browser's
//!   `OffscreenCanvas`, CoreText, DirectWrite, or whatever you have.
//! - [`Atlas::frame`] gives a [`GlyphQuad`] for each letter, for a single instanced draw call.
//!
//! It knows nothing of font files, GPUs, browsers or operating systems. It needs no other crate, no standard library and no allocator.
//!
//! Lines are not broken here. With the feature `layout`, `Fonts` measures text for `tinytext-layout`, which does that, and `Painter::pieces` draws
//! what it has laid out.
//!
//! ```
//! use tinytext_glyph::{Atlas, AtlasKind, AtlasSlot, Font, FontFace, GlyphBackend, GlyphQuad, RasterMetrics, Style};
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
//!
//! // Two cells, and the second one ends at 200.
//! let (mut atlas, mut quads) = (Atlas::<256>::new(512), [GlyphQuad::default(); 64]);
//! let drawn = atlas.frame(&mut Boxes, 2.0, &mut quads, |painter| {
//!     painter.text("AAPL 🚀", &name, 10.0, 20.0);
//!     painter.text("+1.46%", &change, 200.0 - change.width("+1.46%"), 20.0);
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
#[cfg(feature = "layout")]
mod layout;
mod quad;
mod router;
mod tables;

/// What the README says compiles.
#[cfg(all(doctest, feature = "layout"))]
#[doc = include_str!("../README.md")]
struct Readme;

pub use atlas::{Atlas, AtlasKind, AtlasSlot, BORDER, GlyphBackend, RasterMetrics};
#[cfg(feature = "layout")]
pub use layout::Fonts;
pub use quad::{Drawn, GlyphQuad, IS_COLOR, Painter};
pub use router::{Cluster, Clusters, Font, FontFace, Style, UNITS_PER_EM, clusters};
