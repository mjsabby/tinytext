//! What is the same everywhere, be it that pixels are given or a canvas.

use tinytext_glyph::{AtlasKind, FontFace};

/// Letters are no wider and no higher than this. Nothing is that large but ligatures of other scripts.
pub(crate) const LARGEST_LETTER: u16 = 1022;

/// Which picture a letter goes into. It is the one for text if it is no emoji, even if the system has colours for it.
pub(crate) fn kind_of(face: FontFace) -> AtlasKind {
    if face == FontFace::Emoji { AtlasKind::ColorRgba } else { AtlasKind::MaskR8 }
}

/// Which pixels a letter takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bounds {
    /// How far right of the pen they begin.
    pub left: i16,
    /// How far above the baseline they begin.
    pub above: i16,
    pub w: u16,
    pub h: u16,
}

impl Bounds {
    /// All whole pixels that something between these edges touches. `above` and `below` are counted from the baseline, both away from it. Nothing
    /// if there is nothing between them, or too much.
    #[cfg(any(target_os = "linux", target_arch = "wasm32"))]
    pub fn around(left: f32, above: f32, right: f32, below: f32) -> Option<Self> {
        let [left, above, right, below] = [left.floor(), above.ceil(), right.ceil(), below.ceil()];
        Self::new(left as i32, above as i32, (right - left) as i32, (above + below) as i32)
    }

    pub fn new(left: i32, above: i32, w: i32, h: i32) -> Option<Self> {
        let [w, h] = [w, h].map(|side| u16::try_from(side).ok().filter(|side| (1..=LARGEST_LETTER).contains(side)));
        Some(Self { left: left.try_into().ok()?, above: above.try_into().ok()?, w: w?, h: h? })
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl Bounds {
    /// The left, top, right and bottom edge, counted to the right and downwards.
    fn edges(self) -> [i32; 4] {
        let (left, top) = (i32::from(self.left), i32::from(self.above).saturating_neg());
        [left, top, left.saturating_add(self.w.into()), top.saturating_add(self.h.into())]
    }

    /// How far right of this and below something else begins that is inside of it.
    pub fn inset(self, inner: Self) -> Option<[usize; 2]> {
        let ([left, top, ..], [x, y, ..]) = (self.edges(), inner.edges());
        Some([x.checked_sub(left)?.try_into().ok()?, y.checked_sub(top)?.try_into().ok()?])
    }

    /// All pixels that either of two takes, and those between them.
    pub fn and(self, other: Self) -> Option<Self> {
        let ([left, top, right, bottom], [x, y, end, below]) = (self.edges(), other.edges());
        let (left, top) = (left.min(x), top.min(y));
        let [w, h] = [right.max(end).saturating_sub(left), bottom.max(below).saturating_sub(top)];
        Self::new(left, top.saturating_neg(), w, h)
    }
}

/// What to ask for an emoji with. Some of them are text unless they are told not to be.
pub(crate) fn emoji_text<'t>(cluster: &'t str, buffer: &'t mut String) -> &'t str {
    if cluster.chars().nth(1).is_some() {
        return cluster;
    }
    buffer.clear();
    buffer.push_str(cluster);
    buffer.push('\u{fe0f}');
    buffer
}
