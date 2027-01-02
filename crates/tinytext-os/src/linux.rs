//! Linux. Text is drawn by FreeType from the fonts that it was measured with, and all else by Pango and Cairo with those of the system.
//!
//! The libraries are found while the program runs, so what is called `-dev` is not needed.

#[allow(unsafe_code)]
mod library;

#[allow(unsafe_code)]
mod freetype;
#[allow(unsafe_code)]
mod harfbuzz;
#[allow(unsafe_code)]
mod pango;

use crate::letter::emoji_text;
use crate::native::{Mixed, Raster, Rasterize};
use crate::{Error, FontBlobs};
use core::ffi::CStr;
use freetype::{Face, Library};
use harfbuzz::{Glyph, Shaper};
use pango::Pen;
use std::rc::Rc;
use tinytext_glyph::FontFace;

/// One of the fonts that text was measured with, at a weight.
struct Font {
    shaper: Shaper,
    face: Face,
}

impl Font {
    fn new(library: &Rc<Library>, bytes: &Rc<[u8]>, weight: Option<f32>) -> Result<Self, Error> {
        let shaper = Shaper::new(bytes, weight)?;
        let face = Face::new(library, bytes, shaper.axes())?;
        Ok(Self { shaper, face })
    }
}

pub(crate) struct Rasterizer {
    /// Inter and Inter Tnum at 400, both at 600, and JetBrains Mono.
    fonts: [Font; 5],
    pen: Pen,
    /// What the letter is made of that is drawn.
    glyphs: Vec<Glyph>,
    /// A letter of more than one glyph.
    mixed: Mixed,
    /// What an emoji is asked for with.
    text: String,
}

impl Rasterizer {
    pub fn new(fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        let library = Library::new()?;
        let [inter, tnum, mono] = [fonts.inter, fonts.inter_tnum, fonts.jetbrains_mono].map(Rc::<[u8]>::from);
        let font = |bytes, weight| Font::new(&library, bytes, weight);
        let fonts = [
            font(&inter, Some(400.0))?,
            font(&tnum, Some(400.0))?,
            font(&inter, Some(600.0))?,
            font(&tnum, Some(600.0))?,
            font(&mono, None)?,
        ];
        Ok(Self { fonts, pen: Pen::new()?, glyphs: vec![], mixed: Mixed::default(), text: String::new() })
    }
}

impl Rasterize for Rasterizer {
    fn draw(&mut self, face: FontFace, cluster: &str, size_px: u16, shift: f32) -> Option<Raster<'_>> {
        // The fonts to look into, and what the system is asked for if none of them has the letter.
        let (places, family, weight): (&[usize], &'static CStr, i32) = match face {
            FontFace::InterRegular => (&[0], c"sans-serif", 400),
            FontFace::InterRegularTnum => (&[1, 0], c"sans-serif", 400),
            FontFace::InterSemiBold => (&[2], c"sans-serif", 600),
            FontFace::InterSemiBoldTnum => (&[3, 2], c"sans-serif", 600),
            FontFace::MonoRegular => (&[4], c"monospace", 400),
            FontFace::Emoji => (&[], c"emoji", 400),
        };
        for place in places {
            let Some(font) = self.fonts.get_mut(*place) else { continue };
            if font.shaper.shape(cluster, size_px, &mut self.glyphs) {
                // It is asked for again to have it borrowed for no longer than it takes.
                return draw_glyphs(
                    &mut self.fonts.get_mut(*place)?.face,
                    &self.glyphs,
                    size_px,
                    shift,
                    &mut self.mixed,
                );
            }
        }
        let text = if face == FontFace::Emoji { emoji_text(cluster, &mut self.text) } else { cluster };
        self.pen.draw(text, family, weight, size_px, shift)
    }
}

/// Draws all glyphs of a letter.
fn draw_glyphs<'r>(
    face: &'r mut Face,
    glyphs: &[Glyph],
    size_px: u16,
    shift: f32,
    mixed: &'r mut Mixed,
) -> Option<Raster<'r>> {
    let shift = (shift * 64.0) as i32;
    if let [glyph] = glyphs {
        return face.draw(glyph.id, size_px, glyph.right.saturating_add(shift), glyph.up);
    }
    mixed.draw(glyphs, |glyph, with| {
        if let Some(one) = face.draw(glyph.id, size_px, glyph.right.saturating_add(shift), glyph.up) {
            with(&one);
        }
    })
}
