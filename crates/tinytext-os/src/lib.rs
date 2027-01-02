//! Draws the letters of [`tinytext_glyph`] with what the system has: DirectWrite, CoreText, FreeType and Pango, Android's `Canvas`, or a browser's.
//!
//! [`PlatformBackend`] is the [`GlyphBackend`](tinytext_glyph::GlyphBackend) for whatever this is built for. It is made from the three fonts that text
//! was measured with, which are given as [`FontBlobs`]. Emoji are always those of the system, and so is what is in none of the three.
//!
//! It knows nothing of GPUs. What was drawn is yours to copy into two textures: `PlatformBackend::drain_uploads` gives the pixels, and in a browser
//! `PlatformBackend::with_sink` gives a canvas to copy from. The README has both.

#![deny(unsafe_op_in_unsafe_fn, clippy::todo, clippy::unimplemented, clippy::undocumented_unsafe_blocks)]

mod fonts;
mod letter;
#[cfg(not(target_arch = "wasm32"))]
mod native;

#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(windows)]
mod windows;

/// What the README says compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use fonts::{Error, FontBlobs};
/// What [`PlatformBackend::new`] takes is from this version of it.
#[cfg(target_os = "android")]
pub use jni;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{PlatformBackend, TileUpload};
#[cfg(target_arch = "wasm32")]
pub use web::PlatformBackend;
