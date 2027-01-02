//! What is the same on every system that gives pixels: which picture a letter goes into, the border around it, and the queue it waits in.
//!
//! A system only has to draw a letter, and to say where it is. See [`Rasterize`].

use crate::letter::{Bounds, LARGEST_LETTER, kind_of};
use crate::{Error, FontBlobs};
use tinytext_glyph::{AtlasKind, AtlasSlot, BORDER, FontFace, GlyphBackend, RasterMetrics};

#[cfg(target_os = "android")]
use crate::android::Rasterizer;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use crate::apple::Rasterizer;
#[cfg(target_os = "linux")]
use crate::linux::Rasterizer;
#[cfg(windows)]
use crate::windows::Rasterizer;

/// How the pixels of a letter are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "no system has all of them")]
pub(crate) enum Format {
    /// How much of each pixel is covered.
    Coverage,
    /// Colours that are multiplied with their alpha.
    Rgba,
    /// The same, where each pixel is an `u32` with alpha in its highest byte and blue in its lowest.
    Argb32,
}

/// A letter as the system has drawn it, with nothing around it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Raster<'r> {
    pub bounds: Bounds,
    pub format: Format,
    /// From one row to the next, in bytes.
    pub stride: usize,
    /// The topmost row comes first.
    pub pixels: &'r [u8],
}

/// Where something was drawn in a picture, and in which part of it.
#[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "android"))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drawn {
    /// How many columns from the left may have something in them.
    pub w: u16,
    /// How many rows from the top may have something in them.
    pub h: u16,
    /// How many columns there are left of the pen.
    pub right: u16,
    /// How many rows there are above the baseline.
    pub down: u16,
}

#[cfg(any(windows, target_os = "macos", target_os = "ios", target_os = "android"))]
impl Drawn {
    /// Finds the letter. It has whatever is not clear, so nothing has to say beforehand how far it reaches, and nothing of it is cut off. Nothing if
    /// all is clear.
    pub fn find(self, pixels: &[u8], stride: usize, format: Format) -> Option<Raster<'_>> {
        let size = if format == Format::Coverage { 1 } else { 4_usize };
        let mut edges: Option<[usize; 4]> = None;
        for (y, row) in pixels.chunks(stride.max(1)).take(self.h.into()).enumerate() {
            let row = row.get(..size.saturating_mul(self.w.into())).unwrap_or_default();
            let is_inked = |value: &u8| *value != 0;
            let Some(first) = row.iter().position(is_inked) else { continue };
            let last = row.iter().rposition(is_inked).unwrap_or(first);
            let [first, last] = [first, last].map(|at| at.checked_div(size).unwrap_or(0));
            let (end, below) = (last.saturating_add(1), y.saturating_add(1));
            let [left, top, right, _] = edges.unwrap_or([first, y, end, below]);
            edges = Some([left.min(first), top, right.max(end), below]);
        }
        let [left, top, right, bottom] = edges?;
        let first = top.checked_mul(stride)?.checked_add(left.checked_mul(size)?)?;
        let [left, top, right, bottom] = [left, top, right, bottom].map(|at| i32::try_from(at).unwrap_or(i32::MAX));
        let bounds = Bounds::new(
            left.saturating_sub(self.right.into()),
            i32::from(self.down).saturating_sub(top),
            right.saturating_sub(left),
            bottom.saturating_sub(top),
        )?;
        Some(Raster { bounds, format, stride, pixels: pixels.get(first..)? })
    }
}

/// A letter of text that is put together from several parts, like an accent and what is below it.
#[cfg(any(windows, target_os = "linux"))]
#[derive(Default)]
pub(crate) struct Mixed(Vec<u8>);

#[cfg(any(windows, target_os = "linux"))]
impl Mixed {
    /// Asks for each part twice: for where it is, and then for its pixels once it is known how many there are.
    pub fn draw<'r, P>(
        &'r mut self,
        parts: &[P],
        mut draw: impl for<'p> FnMut(&'p P, &mut dyn FnMut(&Raster<'_>)),
    ) -> Option<Raster<'r>> {
        // Nothing in it is a letter that is too large.
        let mut all: Option<Option<Bounds>> = None;
        for part in parts {
            draw(part, &mut |one| {
                all = Some(all.map_or(Some(one.bounds), |all| all?.and(one.bounds)));
            });
        }
        let bounds = all??;
        let width = usize::from(bounds.w);
        self.0.clear();
        self.0.resize(width.saturating_mul(bounds.h.into()), 0);
        for part in parts {
            draw(part, &mut |one| {
                let Some([right, down]) = bounds.inset(one.bounds) else { return };
                let rows = self.0.chunks_exact_mut(width.max(1)).skip(down).zip(one.pixels.chunks(one.stride.max(1)));
                for (to, from) in rows.take(one.bounds.h.into()) {
                    for (to, from) in to.iter_mut().skip(right).zip(from.iter().take(one.bounds.w.into())) {
                        // Where there is something of both, no more shows through than both let through.
                        let through = u16::from(!*to).saturating_mul(u16::from(!*from)).saturating_add(127) / 255;
                        *to = !u8::try_from(through).unwrap_or(0);
                    }
                }
            });
        }
        Some(Raster { bounds, format: Format::Coverage, stride: width, pixels: &self.0 })
    }
}

/// Draws letters. There is one of these for each system.
pub(crate) trait Rasterize {
    /// Draws a letter that begins `shift` pixels right of the pen, in white if it has no colours of its own. Nothing if that can not be done, or if
    /// there is nothing to see.
    fn draw(&mut self, face: FontFace, cluster: &str, size_px: u16, shift: f32) -> Option<Raster<'_>>;
}

/// A letter that has to be copied into a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileUpload<'q> {
    /// Where it goes, and how large it is. All of that is to be written.
    pub slot: AtlasSlot,
    /// Its pixels row by row, with the clear ones around it and nothing between rows. One byte for each in
    /// [`MaskR8`](AtlasKind::MaskR8), and red, green, blue and alpha in [`ColorRgba`](AtlasKind::ColorRgba).
    pub pixels: &'q [u8],
}

impl TileUpload<'_> {
    /// From one row to the next.
    pub fn bytes_per_row(&self) -> u32 {
        u32::from(self.slot.w).saturating_mul(if self.slot.kind == AtlasKind::MaskR8 { 1 } else { 4 })
    }
}

/// Letters that were drawn, and are not in a texture yet.
#[derive(Debug, Default)]
struct Uploads {
    /// Where each goes, and where its pixels begin.
    tiles: Vec<(AtlasSlot, usize)>,
    /// Those of all tiles, and then whatever was there before. This only gets larger, so that nothing is allocated after a while.
    pixels: Vec<u8>,
    /// How many bytes of that are taken.
    taken: usize,
    /// Whether all of this was given away already.
    is_drained: bool,
}

impl Uploads {
    fn forget_drained(&mut self) {
        if std::mem::take(&mut self.is_drained) {
            self.tiles.clear();
            self.taken = 0;
        }
    }

    /// Queues what is in a slot.
    fn push(&mut self, slot: AtlasSlot, raster: &Raster<'_>) {
        self.forget_drained();
        let (start, tile) = (self.taken, TileUpload { slot, pixels: &[] });
        let row = tile.bytes_per_row() as usize;
        self.taken = start.saturating_add(row.saturating_mul(slot.h.into()));
        self.tiles.push((slot, start));
        if self.pixels.len() < self.taken {
            self.pixels.resize(self.taken, 0);
        }
        let to = self.pixels.get_mut(start..self.taken).unwrap_or_default();
        match slot.kind {
            AtlasKind::MaskR8 => write_tile::<1>(to, row, slot.kind, raster),
            AtlasKind::ColorRgba => write_tile::<4>(to, row, slot.kind, raster),
        }
    }

    /// Finds room for a letter, and queues it.
    fn add(
        &mut self,
        face: FontFace,
        raster: &Raster<'_>,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        let Bounds { left, above, w, h } = raster.bounds;
        let slot = alloc(kind_of(face), w, h)?;
        self.push(slot, raster);
        Some(RasterMetrics { slot, bearing_x: left, bearing_y: above })
    }

    fn discard(&mut self, kind: AtlasKind) {
        self.forget_drained();
        self.tiles.retain(|(slot, _)| slot.kind != kind);
        if self.tiles.is_empty() {
            self.taken = 0;
        }
    }

    fn drain(&mut self) -> impl Iterator<Item = TileUpload<'_>> {
        self.forget_drained();
        self.is_drained = true;
        self.tiles.iter().filter_map(|(slot, start)| {
            let tile = TileUpload { slot: *slot, pixels: &[] };
            let len = (tile.bytes_per_row() as usize).saturating_mul(slot.h.into());
            Some(TileUpload { pixels: self.pixels.get(*start..start.saturating_add(len))?, ..tile })
        })
    }
}

/// Writes all of a tile, whatever was there before: a letter, and the clear pixels around it, each of `SIZE` bytes.
fn write_tile<const SIZE: usize>(to: &mut [u8], row: usize, kind: AtlasKind, raster: &Raster<'_>) {
    const { assert!(BORDER == 1, "there is one pixel on each side") };
    let mut rows = to.chunks_exact_mut(row.max(1));
    rows.next().unwrap_or_default().fill(0);
    for (to, from) in rows.by_ref().zip(raster.pixels.chunks(raster.stride.max(1))).take(raster.bounds.h.into()) {
        let Some((first, rest)) = to.split_first_chunk_mut::<SIZE>() else { return };
        let Some((inside, last)) = rest.split_last_chunk_mut::<SIZE>() else { return };
        (*first, *last) = ([0; SIZE], [0; SIZE]);
        copy_row(inside, kind, from, raster.format);
    }
    rows.for_each(|to| to.fill(0));
}

/// Copies as many pixels as there is room for.
// `as_chunks` is slower: https://github.com/rust-lang/rust/issues/165050
#[allow(unknown_lints, clippy::chunks_exact_to_as_chunks)]
fn copy_row(to: &mut [u8], kind: AtlasKind, from: &[u8], format: Format) {
    match (kind, format) {
        (AtlasKind::MaskR8, Format::Coverage) | (AtlasKind::ColorRgba, Format::Rgba) => {
            to.iter_mut().zip(from).for_each(|(to, from)| *to = *from);
        }
        (AtlasKind::ColorRgba, Format::Argb32) => {
            for (to, from) in to.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
                // Red and blue change places. Written like this, many are done at once: with a pattern for the four bytes they are not.
                let argb = u32::from_ne_bytes(from.try_into().unwrap_or_default());
                let abgr = argb & 0xff00_ff00 | argb.rotate_left(16) & 0x00ff_00ff;
                to.copy_from_slice(&abgr.to_le_bytes());
            }
        }
        // Text has the colour that it is drawn with, and only its shape is kept.
        (AtlasKind::MaskR8, Format::Argb32) => {
            for (to, from) in to.iter_mut().zip(from.chunks_exact(4)) {
                [*to, ..] = u32::from_ne_bytes(from.try_into().unwrap_or_default()).to_be_bytes();
            }
        }
        (AtlasKind::MaskR8, Format::Rgba) => {
            for (to, from) in to.iter_mut().zip(from.chunks_exact(4)) {
                let [.., alpha]: [u8; 4] = from.try_into().unwrap_or_default();
                *to = alpha;
            }
        }
        (AtlasKind::ColorRgba, Format::Coverage) => {
            to.chunks_exact_mut(4).zip(from).for_each(|(to, covered)| to.fill(*covered));
        }
    }
}

/// Draws letters with what the system has, and keeps them until you take them with [`PlatformBackend::drain_uploads`].
///
/// It stays on the thread that it was made on.
pub struct PlatformBackend {
    rasterizer: Rasterizer,
    uploads: Uploads,
}

#[cfg(not(target_os = "android"))]
impl PlatformBackend {
    /// Takes the fonts that text was measured with. Nothing is installed, and no file is read.
    pub fn new(fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        Ok(Self { rasterizer: Rasterizer::new(fonts)?, uploads: Uploads::default() })
    }
}

#[cfg(target_os = "android")]
impl PlatformBackend {
    /// Takes the fonts that text was measured with. Nothing is installed, and no file is read.
    ///
    /// `context` is any `android.content.Context` of the app, such as its activity. `android/TinyTextOs.kt` has to be a part of the app. Neither
    /// `env` nor `context` is kept, and from then on the backend can be used on any thread.
    pub fn new(env: &jni::Env<'_>, context: &jni::objects::JObject<'_>, fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        Ok(Self { rasterizer: Rasterizer::new(env, context, fonts)?, uploads: Uploads::default() })
    }
}

impl PlatformBackend {
    /// All letters that were drawn since this was last called, in the order that they have to be written in. Call it after
    /// [`Atlas::frame`](tinytext_glyph::Atlas::frame) and before the quads are drawn.
    ///
    /// They count as written from then on, also those that you leave in the iterator. The memory for them is kept, and used again.
    pub fn drain_uploads(&mut self) -> impl Iterator<Item = TileUpload<'_>> {
        self.uploads.drain()
    }

    /// Throws away what was drawn for one picture and not taken yet.
    ///
    /// Call this along with [`Atlas::clear`](tinytext_glyph::Atlas::clear), when a texture is lost. There is no need to when
    /// [`Atlas::frame`](tinytext_glyph::Atlas::frame) empties a picture by itself, as it says so to the backend before it draws anything anew.
    ///
    /// Do not call it because [`Atlas::generation`](tinytext_glyph::Atlas::generation) has changed in a frame. What is queued by then is of the
    /// new generation, and the atlas takes it for drawn.
    pub fn discard_pending_uploads(&mut self, kind: AtlasKind) {
        self.uploads.discard(kind);
    }
}

impl GlyphBackend for PlatformBackend {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        // No atlas asks for anything else, and no system has to be told of it.
        let is_sane = (1..=LARGEST_LETTER).contains(&size_px) && (0.0..1.0).contains(&shift);
        let raster = is_sane.then(|| self.rasterizer.draw(face, cluster, size_px, shift))??;
        self.uploads.add(face, &raster, alloc)
    }

    fn on_atlas_reset(&mut self, kind: AtlasKind) {
        self.uploads.discard(kind);
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;

    #[test]
    fn a_letter_is_put_together_whole_or_not_at_all() {
        let part = |left, above, pixel| (Bounds::new(left, above, 2, 1).unwrap(), [pixel; 2]);
        let draw = |parts: &[(Bounds, [u8; 2])]| {
            let mut mixed = Mixed::default();
            let found = mixed.draw(parts, |(bounds, pixels), with| {
                with(&Raster { bounds: *bounds, format: Format::Coverage, stride: 2, pixels });
            });
            found.map(|found| (found.bounds, found.pixels.to_vec()))
        };
        // They share a pixel in the middle, of which each covers half.
        let all = draw(&[part(-1, 2, 128), part(0, 2, 128), part(-1, 1, 255)]);
        assert_eq!(all, Some((Bounds::new(-1, 2, 3, 2).unwrap(), vec![128, 192, 128, 255, 255, 0])));
        assert_eq!(draw(&[part(0, 1, 255), part(0, 1_200, 255)]), None);
        assert_eq!(draw(&[]), None);
    }
}
