//! Letters that wait until they are taken, for where there is an allocator.

use crate::backend::{Rasterizer, Scratch};
use crate::{Error, FontBlobs};
use alloc::boxed::Box;
use alloc::vec::Vec;
use tinytext_glyph::{AtlasKind, AtlasSlot, FontFace, GlyphBackend, RasterMetrics};

/// A letter that has to be copied into a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileUpload<'q> {
    /// Where it goes, and how large it is. All of that is to be written. It is always in [`MaskR8`](AtlasKind::MaskR8).
    pub slot: AtlasSlot,
    /// Its pixels row by row, a byte for each, with the clear ones around it and nothing between rows.
    pub pixels: &'q [u8],
}

impl TileUpload<'_> {
    /// From one row to the next.
    pub fn bytes_per_row(&self) -> u32 {
        self.slot.w.into()
    }
}

/// Draws letters, and keeps them until you take them with [`RasterBackend::drain_uploads`]. It is used like the `PlatformBackend` of `tinytext-os`.
pub struct RasterBackend<'f> {
    rasterizer: Rasterizer<'f>,
    scratch: Box<Scratch>,
    /// Where each letter goes, and where its pixels begin.
    tiles: Vec<(AtlasSlot, usize)>,
    /// Those of all letters. This only gets larger, so that nothing is allocated after a while.
    pixels: Vec<u8>,
    /// Whether all of this was given away already.
    is_drained: bool,
}

impl<'f> RasterBackend<'f> {
    /// Takes the fonts that text was measured with. They are not copied.
    pub fn new(fonts: &FontBlobs<'f>) -> Result<Self, Error> {
        let rasterizer = Rasterizer::new(fonts)?;
        Ok(Self { rasterizer, scratch: Box::default(), tiles: Vec::new(), pixels: Vec::new(), is_drained: false })
    }

    /// All letters that were drawn since this was last called, in the order that they have to be written in. Call it after
    /// [`Atlas::frame`](tinytext_glyph::Atlas::frame) and before the quads are drawn.
    ///
    /// They count as written from then on, also those that you leave in the iterator. The memory for them is kept, and used again.
    pub fn drain_uploads(&mut self) -> impl Iterator<Item = TileUpload<'_>> {
        self.forget_drained();
        self.is_drained = true;
        self.tiles.iter().filter_map(|(slot, start)| {
            let len = usize::from(slot.w).saturating_mul(slot.h.into());
            Some(TileUpload { slot: *slot, pixels: self.pixels.get(*start..start.saturating_add(len))? })
        })
    }

    /// Throws away what was drawn for one picture and not taken yet.
    ///
    /// Call this along with [`Atlas::clear`](tinytext_glyph::Atlas::clear), when a texture is lost. There is no need to when
    /// [`Atlas::frame`](tinytext_glyph::Atlas::frame) empties a picture by itself, as it says so to the backend before it draws anything anew.
    pub fn discard_pending_uploads(&mut self, kind: AtlasKind) {
        self.forget_drained();
        self.tiles.retain(|(slot, _)| slot.kind != kind);
        if self.tiles.is_empty() {
            self.pixels.clear();
        }
    }

    fn forget_drained(&mut self) {
        if core::mem::take(&mut self.is_drained) {
            self.tiles.clear();
            self.pixels.clear();
        }
    }
}

impl GlyphBackend for RasterBackend<'_> {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        let letter = self.rasterizer.find(face, cluster, size_px, shift, &mut self.scratch)?;
        let found = letter.place(alloc)?;
        self.forget_drained();
        let start = self.pixels.len();
        self.pixels.resize(start.saturating_add(letter.tile_len()), 0);
        letter.draw(&mut self.scratch, self.pixels.get_mut(start..).unwrap_or_default());
        self.tiles.push((found.slot, start));
        Some(found)
    }

    fn on_atlas_reset(&mut self, kind: AtlasKind) {
        self.discard_pending_uploads(kind);
    }
}
