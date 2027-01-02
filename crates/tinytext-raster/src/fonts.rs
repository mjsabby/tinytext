//! What a backend is made from, and what can go wrong with that.

use core::fmt;

/// The fonts that text was measured with, as `tools/build_tables.py --fonts` writes them.
///
/// These have to be the `.ttf` files, the same ones that `tinytext-os` takes. They are not copied, and letters are drawn from them for as long as
/// there is a backend.
#[derive(Clone, Copy)]
pub struct FontBlobs<'f> {
    /// `Inter.ttf`, with all weights from 400 to 600.
    pub inter: &'f [u8],
    /// `InterTnum.ttf`, with what looks different in columns.
    pub inter_tnum: &'f [u8],
    /// `JetBrainsMono.ttf`.
    pub jetbrains_mono: &'f [u8],
}

impl fmt::Debug for FontBlobs<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontBlobs")
            .field("inter", &self.inter.len())
            .field("inter_tnum", &self.inter_tnum.len())
            .field("jetbrains_mono", &self.jetbrains_mono.len())
            .finish()
    }
}

/// Why there is no backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    font: &'static str,
    what: &'static str,
}

impl Error {
    pub(crate) fn new(font: &'static str, what: &'static str) -> Self {
        Self { font, what }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.font, self.what)
    }
}

impl core::error::Error for Error {}
