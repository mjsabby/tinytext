//! What draws a letter: from the face that it is in to the pixels in its tile.

use crate::glyf::Outline;
use crate::raster::{Bounds, CELLS, LARGEST_LETTER, fill};
use crate::sfnt::Font;
use crate::{Error, FontBlobs};
use tinytext_glyph::{AtlasKind, AtlasSlot, BORDER, FontFace, GlyphBackend, RasterMetrics};

/// What a letter is drawn in, which takes 26 KB. It has nothing in it between two letters, and one is enough for a thread.
///
/// It can be a `static`, where there is little room on the stack.
pub struct Scratch {
    outline: Outline,
    cells: [f32; CELLS],
}

impl Scratch {
    /// Takes no time.
    pub const fn new() -> Self {
        Self { outline: Outline::new(), cells: [0.0; CELLS] }
    }
}

impl Default for Scratch {
    fn default() -> Self {
        Self::new()
    }
}

/// A letter that is about to be drawn. Its outline is in the [`Scratch`] that it was found with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Letter {
    bounds: Bounds,
    may_overlap: bool,
}

impl Letter {
    /// How many bytes it takes with its border.
    pub fn tile_len(self) -> usize {
        self.bounds.tile_len()
    }

    /// Finds room for it in a picture.
    pub fn place(self, alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>) -> Option<RasterMetrics> {
        let Bounds { left, above, w, h } = self.bounds;
        let slot = alloc(AtlasKind::MaskR8, w, h)?;
        let with_border = |side: u16| side.saturating_add(BORDER.saturating_mul(2));
        // Pixels for anything else would be of no use.
        let is_right = (slot.w, slot.h) == (with_border(w), with_border(h));
        is_right.then_some(RasterMetrics { slot, bearing_x: left, bearing_y: above })
    }

    /// Writes its pixels, and the clear ones around them.
    pub fn draw(self, scratch: &mut Scratch, tile: &mut [u8]) {
        fill(scratch.outline.points(), self.bounds, self.may_overlap, &mut scratch.cells, tile);
    }
}

/// The three fonts, and how to draw with them. It is small, and has nothing but references to the files.
#[derive(Clone, Copy)]
pub struct Rasterizer<'f> {
    inter: Font<'f>,
    inter_tnum: Font<'f>,
    jetbrains_mono: Font<'f>,
}

impl<'f> Rasterizer<'f> {
    /// Takes the fonts that text was measured with. Their outlines are only looked at when they are drawn.
    pub fn new(fonts: &FontBlobs<'f>) -> Result<Self, Error> {
        let font = |name, file, has_weights| Font::new(file, has_weights).map_err(|what| Error::new(name, what));
        Ok(Self {
            inter: font("Inter", fonts.inter, true)?,
            inter_tnum: font("Inter Tnum", fonts.inter_tnum, true)?,
            jetbrains_mono: font("JetBrains Mono", fonts.jetbrains_mono, false)?,
        })
    }

    /// What to call [`Atlas::frame`](tinytext_glyph::Atlas::frame) with.
    ///
    /// `sink` is called for each letter as soon as it is drawn, with the slot that it is for and its pixels: a byte for each, row by row, with the clear
    /// ones around it and nothing between rows. It has to copy them at once, as the next letter is drawn to the same place.
    ///
    /// That place is `tile`. A letter that does not fit into it with its border is not drawn. 128 KB are enough for all letters at 256 pixels, which is
    /// the largest size that an atlas asks for, and 8 KB for those up to 64.
    ///
    /// Nothing is allocated. All is lent for a frame only, so that the texture is yours again when
    /// [`Atlas::too_small`](tinytext_glyph::Atlas::too_small) wants a larger one.
    ///
    /// ```
    /// # use tinytext_glyph::{Atlas, AtlasSlot, Font, GlyphQuad, Style};
    /// # use tinytext_raster::{Error, FontBlobs, Rasterizer, Scratch};
    /// # fn frame(fonts: &FontBlobs<'_>, texture: &mut [u8]) -> Result<(), Error> {
    /// let rasterizer = Rasterizer::new(fonts)?;
    /// let (mut scratch, mut tile) = (Scratch::new(), [0; 8 * 1024]);
    /// let (mut atlas, mut quads) = (Atlas::<256>::new(512), [GlyphQuad::default(); 64]);
    /// let style = Style { font: Font::InterRegular { tnum: false }, size: 14.0, color: 0xffff_ffff };
    ///
    /// let mut backend = rasterizer.with_sink(&mut scratch, &mut tile, |slot: AtlasSlot, pixels: &[u8]| {
    ///     for (row, from) in (usize::from(slot.y)..).zip(pixels.chunks(slot.w.into())) {
    ///         texture[row * 512 + usize::from(slot.x)..][..from.len()].copy_from_slice(from);
    ///     }
    /// });
    /// atlas.frame(&mut backend, 2.0, &mut quads, |painter| painter.text("Hello", &style, 10.0, 20.0));
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_sink<'b>(
        &self,
        scratch: &'b mut Scratch,
        tile: &'b mut [u8],
        sink: impl FnMut(AtlasSlot, &[u8]) + 'b,
    ) -> impl GlyphBackend + 'b
    where
        'f: 'b,
    {
        WithSink { rasterizer: *self, scratch, tile, sink }
    }

    /// Finds the outline of a letter, and which pixels it takes. Nothing if there is nothing to see, or if the fonts do not have it.
    pub(crate) fn find(
        &self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        scratch: &mut Scratch,
    ) -> Option<Letter> {
        // No atlas asks for anything else.
        if !(1..=LARGEST_LETTER).contains(&size_px) || !(0.0..1.0).contains(&shift) {
            return None;
        }
        // What is made of more than one character is not in the fonts. Accents that are known to go onto a letter are one with it by now.
        let mut chars = cluster.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else { return None };
        // It is a hyphen in a font, and nothing in a text.
        if c == '\u{ad}' {
            return None;
        }
        let (fonts, is_bold): (&[&Font<'f>], bool) = match face {
            FontFace::InterRegular => (&[&self.inter], false),
            FontFace::InterRegularTnum => (&[&self.inter_tnum, &self.inter], false),
            FontFace::InterSemiBold => (&[&self.inter], true),
            FontFace::InterSemiBoldTnum => (&[&self.inter_tnum, &self.inter], true),
            FontFace::MonoRegular => (&[&self.jetbrains_mono], false),
            FontFace::Emoji => return None,
        };
        let (font, glyph) = fonts.iter().find_map(|font| Some((font, font.glyph(c)?)))?;
        let [regular, semi_bold] = font.weights;
        scratch.outline.load(font, glyph, if is_bold { semi_bold } else { regular })?;
        let size = f32::from(size_px);
        scratch.outline.map(|[x, y]| [x * size / font.units_per_em + shift, y * size / font.units_per_em]);
        let bounds = Bounds::around(scratch.outline.points())?;
        // Where a font has more than one weight, its strokes are left as they are, for them to get bolder on their own.
        Some(Letter { bounds, may_overlap: font.gvar.is_some() })
    }
}

struct WithSink<'f, 'b, S> {
    rasterizer: Rasterizer<'f>,
    scratch: &'b mut Scratch,
    tile: &'b mut [u8],
    sink: S,
}

impl<S: FnMut(AtlasSlot, &[u8])> GlyphBackend for WithSink<'_, '_, S> {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        let letter = self.rasterizer.find(face, cluster, size_px, shift, self.scratch)?;
        // Nobody may be asked for room for what can not be drawn.
        let tile = self.tile.get_mut(..letter.tile_len())?;
        let found = letter.place(alloc)?;
        letter.draw(self.scratch, tile);
        (self.sink)(found.slot, tile);
        Some(found)
    }
}
