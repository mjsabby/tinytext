//! What a backend is made from, and what can go wrong with that.

use core::fmt;

/// The fonts that text was measured with, as `tools/build_tables.py --fonts` writes them.
///
/// These have to be the `.ttf` files, and only a browser takes the `.woff2` files as well. They are copied, and are of no more use once there is a
/// backend.
#[derive(Clone, Copy)]
pub struct FontBlobs<'a> {
    /// `Inter.ttf`, with all weights from 400 to 600.
    pub inter: &'a [u8],
    /// `InterTnum.ttf`, with what looks different in columns.
    pub inter_tnum: &'a [u8],
    /// `JetBrainsMono.ttf`.
    pub jetbrains_mono: &'a [u8],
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    what: &'static str,
    why: Option<String>,
}

impl Error {
    /// Something could not be done, and the system does not say why.
    #[allow(dead_code, reason = "not every system is silent")]
    pub(crate) fn new(what: &'static str) -> Self {
        Self { what, why: None }
    }

    /// Something could not be done, and this is what the system says.
    #[allow(dead_code, reason = "not every system says something")]
    pub(crate) fn because(what: &'static str, why: impl fmt::Display) -> Self {
        Self { what, why: Some(why.to_string()) }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.why {
            Some(why) => write!(f, "{}: {why}", self.what),
            None => f.write_str(self.what),
        }
    }
}

impl core::error::Error for Error {}
