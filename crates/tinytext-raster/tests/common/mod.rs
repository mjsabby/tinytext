//! What the tests have in common: the fonts, and a letter that is drawn on its own.
#![allow(dead_code, reason = "no test needs all of it")]
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use tinytext_glyph::{
    Atlas, AtlasKind, AtlasSlot, BORDER, Drawn, FontFace, GlyphBackend, GlyphQuad, IS_COLOR, Painter, RasterMetrics,
    Style, clusters,
};
use tinytext_raster::{Error, FontBlobs, Rasterizer, Scratch};

/// What has to be true of letters whatever draws them, with numbers from the outlines. The fonts are in there as well.
#[path = "../../../tinytext-os/tests/checks/mod.rs"]
pub mod checks;

pub const FONTS: FontBlobs<'_> =
    FontBlobs { inter: checks::INTER, inter_tnum: checks::INTER_TNUM, jetbrains_mono: checks::JETBRAINS_MONO };

pub const TEXT: [FontFace; 5] = [
    FontFace::InterRegular,
    FontFace::InterRegularTnum,
    FontFace::InterSemiBold,
    FontFace::InterSemiBoldTnum,
    FontFace::MonoRegular,
];
pub const SHIFTS: [f32; 4] = [0.0, 0.25, 0.5, 0.75];

/// Enough for a letter of 1022 by 1022 pixels.
pub const LARGEST_TILE: usize = 1024 * 1024;

/// A letter and where it is, without its border.
#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    pub left: i32,
    pub above: i32,
    pub w: usize,
    pub h: usize,
    pub pixels: Vec<u8>,
}

impl Letter {
    /// Takes the border off, and checks that there is nothing in it.
    pub fn new([left, above]: [i16; 2], slot: AtlasSlot, tile: &[u8]) -> Self {
        assert_eq!(slot.kind, AtlasKind::MaskR8);
        let ([w, h], border) = ([slot.w, slot.h].map(usize::from), usize::from(BORDER));
        assert_eq!(tile.len(), w * h);
        let is_inside =
            |at: usize| (border..w - border).contains(&(at % w)) && (border..h - border).contains(&(at / w));
        assert!(tile.iter().enumerate().all(|(at, value)| is_inside(at) || *value == 0), "the border is not clear");
        let pixels = tile.iter().enumerate().filter(|(at, _)| is_inside(*at)).map(|(_, value)| *value).collect();
        Self { left: left.into(), above: above.into(), w: w - 2 * border, h: h - 2 * border, pixels }
    }

    /// How much of a pixel is covered that is so far right of the pen and below the baseline.
    pub fn at(&self, x: i32, y: i32) -> u8 {
        let place = |at: i32, size: usize| usize::try_from(at).ok().filter(|at| *at < size);
        let (Some(x), Some(y)) = (place(x - self.left, self.w), place(y + self.above, self.h)) else { return 0 };
        self.pixels[y * self.w + x]
    }

    /// How many pixels are covered, all in all.
    pub fn ink(&self) -> f32 {
        self.pixels.iter().map(|value| f32::from(*value) / 255.0).sum()
    }
}

/// Asks a backend for a letter that is the only one in its picture, and checks that it asks for room once if it draws it, and never if not.
pub fn ask(
    backend: &mut dyn GlyphBackend,
    (face, text, size_px, shift): (FontFace, &str, u16, f32),
) -> Option<RasterMetrics> {
    let mut asked = 0;
    let found = backend.rasterize_into_atlas(face, text, size_px, shift, &mut |kind, w, h| {
        asked += 1;
        assert!((1..=1022).contains(&w) && (1..=1022).contains(&h));
        Some(AtlasSlot { kind, x: 7, y: 9, w: w + 2 * BORDER, h: h + 2 * BORDER })
    });
    assert_eq!(asked, usize::from(found.is_some()), "{text:?} in {face:?} at {size_px}");
    found
}

/// Draws letters one by one.
pub struct Pen<'f> {
    rasterizer: Rasterizer<'f>,
    scratch: Box<Scratch>,
    tile: Vec<u8>,
}

impl<'f> Pen<'f> {
    pub fn new(fonts: &FontBlobs<'f>) -> Result<Self, Error> {
        // Nothing may depend on what was there before.
        Ok(Self { rasterizer: Rasterizer::new(fonts)?, scratch: Box::default(), tile: vec![0xee; LARGEST_TILE] })
    }

    /// The same as `draw`, for the checks.
    pub fn check(&mut self, face: FontFace, text: &str, size_px: u16, shift: f32) -> Option<checks::Letter> {
        self.tile(face, text, size_px, shift)
            .map(|(at, slot, tile)| checks::Letter::new(slot.kind, at, [slot.w, slot.h], &tile))
    }

    pub fn draw(&mut self, face: FontFace, text: &str, size_px: u16, shift: f32) -> Option<Letter> {
        self.tile(face, text, size_px, shift).map(|(at, slot, tile)| Letter::new(at, slot, &tile))
    }

    fn tile(&mut self, face: FontFace, text: &str, size_px: u16, shift: f32) -> Option<([i16; 2], AtlasSlot, Vec<u8>)> {
        let mut given = vec![];
        let mut backend = self.rasterizer.with_sink(&mut self.scratch, &mut self.tile, |slot, pixels| {
            given.push((slot, pixels.to_vec()));
        });
        let found = ask(&mut backend, (face, text, size_px, shift));
        drop(backend);
        assert_eq!(given.len(), usize::from(found.is_some()));
        let (found, (slot, pixels)) = (found?, given.pop()?);
        assert_eq!(slot, found.slot);
        Some(([found.bearing_x, found.bearing_y], slot, pixels))
    }
}

/// Draws a frame, and gives its quads.
pub fn frame<const N: usize>(
    atlas: &mut Atlas<N>,
    backend: &mut dyn GlyphBackend,
    draw: impl FnMut(&mut Painter<'_, N>),
) -> (Drawn, Vec<GlyphQuad>) {
    let mut quads = vec![GlyphQuad::default(); 2_000];
    let drawn = atlas.frame(backend, 1.0, &mut quads, draw);
    quads.truncate(drawn.quads);
    (drawn, quads)
}

/// The two textures of an app.
pub struct Textures([(usize, Vec<u8>); 2]);

impl Textures {
    pub fn new(side: u16) -> Self {
        // Nothing is clear from the start.
        let side = usize::from(side);
        Self([(side, vec![0xee; side * side]), (side, vec![0xee; side * side * 4])])
    }

    /// Writes some letters. None of them may be on top of another.
    pub fn write<'t>(&mut self, tiles: impl Iterator<Item = (AtlasSlot, &'t [u8])>) {
        let mut slots: Vec<AtlasSlot> = vec![];
        for (slot, pixels) in tiles {
            let is_apart = |b: &AtlasSlot| {
                slot.kind != b.kind
                    || (slot.x + slot.w <= b.x || b.x + b.w <= slot.x)
                    || (slot.y + slot.h <= b.y || b.y + b.h <= slot.y)
            };
            assert!(slots.iter().all(is_apart), "{slot:?} is on top of something");
            slots.push(slot);
            let (side, texture) = &mut self.0[slot.kind as usize];
            let row = pixels.len() / usize::from(slot.h);
            let size = row / usize::from(slot.w);
            assert!(usize::from(slot.x + slot.w) <= *side && usize::from(slot.y + slot.h) <= *side);
            for (y, from) in pixels.chunks(row).enumerate() {
                let at = ((usize::from(slot.y) + y) * *side + usize::from(slot.x)) * size;
                texture[at..][..row].copy_from_slice(from);
            }
        }
    }

    /// Makes one larger, with what was in it in the corner.
    pub fn grow(&mut self, kind: AtlasKind, side: u16) {
        let (old, texture) = &mut self.0[kind as usize];
        let (size, side) = (texture.len() / (*old * *old), usize::from(side));
        let mut larger = vec![0xee; side * side * size];
        for (from, to) in texture.chunks(*old * size).zip(larger.chunks_mut(side * size)) {
            to[..from.len()].copy_from_slice(from);
        }
        (*old, *texture) = (side, larger);
    }

    /// What is seen of a quad, and around it.
    fn read(&self, quad: &GlyphQuad) -> Vec<u8> {
        let (side, texture) = &self.0[(quad.flags & IS_COLOR) as usize];
        let (size, border) = (texture.len() / (side * side), usize::from(BORDER));
        let [x, y] = quad.uv_pos.map(|at| usize::from(at) - border);
        let [w, h] = quad.uv_size.map(|at| usize::from(at) + 2 * border);
        (y..y + h).flat_map(|y| texture[(y * side + x) * size..][..w * size].to_vec()).collect()
    }

    /// Checks that a text that was drawn from 0.3 on at a height of 40 is as it is if `alone` draws nothing else.
    pub fn check<B: GlyphBackend>(
        &self,
        quads: &[GlyphQuad],
        text: &str,
        style: &Style,
        alone: &mut B,
        tiles: impl FnOnce(&mut B) -> Vec<(AtlasSlot, Vec<u8>)>,
    ) {
        let letters: Vec<_> = clusters(text, style.font).filter(|cluster| !cluster.is_blank).collect();
        assert_eq!(letters.len(), quads.len());
        let mut clean = Self::new(1024);
        let mut atlas = Box::new(Atlas::<1024>::new(1024));
        let (_, wanted) = frame(&mut atlas, alone, |painter| painter.text(text, style, 0.3, 40.0));
        clean.write(tiles(alone).iter().map(|(slot, pixels)| (*slot, pixels.as_slice())));
        for ((quad, wanted), letter) in quads.iter().zip(&wanted).zip(letters) {
            assert_eq!((quad.pos, quad.size), (wanted.pos, wanted.size), "{}", letter.text);
            assert!(self.read(quad) == clean.read(wanted), "{:?} is not what it should be", letter.text);
        }
    }
}
