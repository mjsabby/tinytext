//! Two backends that are one.

use tinytext_glyph::{AtlasKind, AtlasSlot, FontFace, GlyphBackend, RasterMetrics};

/// Draws with one backend, and with another one what the first does not have.
///
/// With a [`Rasterizer`](crate::Rasterizer) first and `tinytext-os` second, text is the same everywhere, and emoji and what the fonts lack are those of
/// the system. Each keeps what it has drawn, so take the letters from both. In which order does not matter.
#[derive(Clone, Copy, Debug, Default)]
pub struct FallbackBackend<P, F> {
    /// What is asked first. It is not asked for emoji.
    pub primary: P,
    /// What draws emoji, and what `primary` can not draw.
    pub fallback: F,
}

impl<P, F> FallbackBackend<P, F> {
    /// Puts two together.
    pub const fn new(primary: P, fallback: F) -> Self {
        Self { primary, fallback }
    }
}

impl<P: GlyphBackend, F: GlyphBackend> GlyphBackend for FallbackBackend<P, F> {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        if face != FontFace::Emoji {
            let mut has_asked = false;
            let found = self.primary.rasterize_into_atlas(face, cluster, size_px, shift, &mut |kind, w, h| {
                has_asked = true;
                alloc(kind, w, h)
            });
            // If it has asked for room it can draw the letter, and there was none. The same letter from somewhere else is not what is wanted then, and
            // the atlas asks again when there is room.
            if found.is_some() || has_asked {
                return found;
            }
        }
        self.fallback.rasterize_into_atlas(face, cluster, size_px, shift, alloc)
    }

    fn on_atlas_reset(&mut self, kind: AtlasKind) {
        self.primary.on_atlas_reset(kind);
        self.fallback.on_atlas_reset(kind);
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use tinytext_glyph::BORDER;

    /// Has only some letters, all so many pixels wide.
    struct Has(&'static str, u16, Vec<AtlasKind>);

    impl GlyphBackend for Has {
        fn rasterize_into_atlas(
            &mut self,
            _: FontFace,
            cluster: &str,
            _: u16,
            _: f32,
            alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
        ) -> Option<RasterMetrics> {
            let slot = self.0.contains(cluster).then(|| alloc(AtlasKind::MaskR8, self.1, 1))??;
            Some(RasterMetrics { slot, bearing_x: 0, bearing_y: 0 })
        }

        fn on_atlas_reset(&mut self, kind: AtlasKind) {
            self.2.push(kind);
        }
    }

    /// How wide the letter is that is drawn, and how wide those are that room was asked for.
    fn ask(face: FontFace, text: &str, room: u16) -> (Option<u16>, Vec<u16>) {
        let (mut both, mut asked) = (FallbackBackend::new(Has("ab", 20, vec![]), Has("bc🚀", 10, vec![])), vec![]);
        let found = both.rasterize_into_atlas(face, text, 14, 0.0, &mut |kind, w, h| {
            asked.push(w);
            (w <= room).then_some(AtlasSlot { kind, x: 0, y: 0, w: w + 2 * BORDER, h: h + 2 * BORDER })
        });
        (found.map(|found| found.slot.w - 2 * BORDER), asked)
    }

    #[test]
    fn the_second_is_asked_for_what_the_first_lacks() {
        let text = FontFace::InterRegular;
        assert_eq!(ask(text, "a", 50), (Some(20), vec![20]));
        assert_eq!(ask(text, "b", 50), (Some(20), vec![20]));
        assert_eq!(ask(text, "c", 50), (Some(10), vec![10]));
        assert_eq!(ask(text, "d", 50), (None, vec![]));
        // Not even if the first has it.
        assert_eq!(ask(FontFace::Emoji, "b", 50), (Some(10), vec![10]));
        assert_eq!(ask(FontFace::Emoji, "🚀", 50), (Some(10), vec![10]));
    }

    /// The letter of the second would fit, and would stay until the picture is emptied.
    #[test]
    fn a_letter_that_has_no_room_is_not_drawn_by_the_second() {
        assert_eq!(ask(FontFace::InterRegular, "b", 15), (None, vec![20]));
        assert_eq!(ask(FontFace::InterRegular, "c", 5), (None, vec![10]));
    }

    #[test]
    fn both_are_told_that_a_picture_was_emptied() {
        let mut both = FallbackBackend::new(Has("", 1, vec![]), Has("", 1, vec![]));
        both.on_atlas_reset(AtlasKind::MaskR8);
        both.on_atlas_reset(AtlasKind::ColorRgba);
        assert_eq!(both.primary.2, [AtlasKind::MaskR8, AtlasKind::ColorRgba]);
        assert_eq!(both.fallback.2, both.primary.2);
    }
}
