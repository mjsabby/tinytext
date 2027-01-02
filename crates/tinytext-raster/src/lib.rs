//! Draws the letters of [`tinytext_glyph`] from the outlines in their fonts, in plain Rust.
//!
//! It takes the same three font files as `tinytext-os`, given as [`FontBlobs`], and needs no system, no other crate and no `unsafe` code:
//!
//! - [`Rasterizer::with_sink`] hands over each letter as soon as it is drawn. It needs no allocator, only some [`Scratch`] memory.
//! - `RasterBackend` keeps letters until they are taken, as the one for a system does. It needs the feature `alloc`.
//! - [`FallbackBackend`] asks another backend for what this one does not have, such as emoji.
//!
//! How much of each pixel is covered is given as it is, without hinting, gamma or contrast.
//!
//! Nothing that is in a font can make it panic or go on forever. A letter that makes no sense is not drawn.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![deny(clippy::todo, clippy::unimplemented)]

#[cfg(feature = "alloc")]
extern crate alloc;

mod backend;
mod fallback;
mod fonts;
mod glyf;
mod gvar;
#[cfg(feature = "alloc")]
mod queue;
mod raster;
mod sfnt;

/// What the README says compiles.
#[cfg(all(doctest, feature = "alloc"))]
#[doc = include_str!("../README.md")]
struct Readme;

pub use backend::{Rasterizer, Scratch};
pub use fallback::FallbackBackend;
pub use fonts::{Error, FontBlobs};
#[cfg(feature = "alloc")]
pub use queue::{RasterBackend, TileUpload};
