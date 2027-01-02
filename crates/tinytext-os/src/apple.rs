//! macOS and iOS. CoreText draws everything, and finds a font of the system for what is not in those that text was measured with.

#[allow(unsafe_code)]
mod coretext;

use crate::letter::{LARGEST_LETTER, emoji_text};
use crate::native::{Drawn, Format, Raster, Rasterize};
use crate::{Error, FontBlobs};
use coretext::{Canvas, Font};
use tinytext_glyph::FontFace;

pub(crate) struct Rasterizer {
    /// Inter and Inter Tnum at 400, both at 600, JetBrains Mono, and emoji.
    fonts: [Font; 6],
    /// Where text is drawn.
    mask: Canvas,
    /// Where emoji are drawn.
    colors: Canvas,
    /// What an emoji is asked for with.
    text: String,
}

impl Rasterizer {
    pub fn new(fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        let fonts = [
            Font::new(fonts.inter, Some(400.0))?,
            Font::new(fonts.inter_tnum, Some(400.0))?,
            Font::new(fonts.inter, Some(600.0))?,
            Font::new(fonts.inter_tnum, Some(600.0))?,
            Font::new(fonts.jetbrains_mono, None)?,
            Font::of_system("Apple Color Emoji"),
        ];
        let [mask, colors] = [Format::Coverage, Format::Rgba].map(|format| Canvas::new(format, 128));
        Ok(Self { fonts, mask: mask?, colors: colors?, text: String::new() })
    }
}

impl Rasterize for Rasterizer {
    fn draw(&mut self, face: FontFace, cluster: &str, size_px: u16, shift: f32) -> Option<Raster<'_>> {
        let (places, text, canvas): (&[usize], &str, &mut Canvas) = match face {
            FontFace::InterRegular => (&[0], cluster, &mut self.mask),
            FontFace::InterRegularTnum => (&[1, 0], cluster, &mut self.mask),
            FontFace::InterSemiBold => (&[2], cluster, &mut self.mask),
            FontFace::InterSemiBoldTnum => (&[3, 2], cluster, &mut self.mask),
            FontFace::MonoRegular => (&[4], cluster, &mut self.mask),
            FontFace::Emoji => (&[5], emoji_text(cluster, &mut self.text), &mut self.colors),
        };
        // If none has it, the last one knows best which font of the system goes with it.
        let mut fonts = places.iter().filter_map(|place| self.fonts.get(*place));
        let font = fonts.clone().find(|font| font.has_start_of(text)).or_else(|| fonts.next_back())?;
        let line = font.line(text, size_px)?;

        // Nothing says for sure how far it reaches, so there is half of its size around it.
        let ([w, above, below], margin) = (line.size(), size_px.div_ceil(2));
        let down = f32::from(margin) + above.ceil();
        let [w, h] = [f32::from(margin) + shift + w, down + below].map(|side| side.ceil() + f32::from(margin));
        let drawn = Drawn { w: w as u16, h: h as u16, right: margin, down: down as u16 };
        let side = drawn.w.max(drawn.h);
        if side > LARGEST_LETTER {
            return None;
        }
        if side > canvas.side() {
            *canvas = Canvas::new(canvas.format(), side.checked_next_power_of_two()?).ok()?;
        }
        canvas.draw(&line, f32::from(margin) + shift, drawn.down, drawn.h);
        let (stride, format) = (canvas.stride(), canvas.format());
        drawn.find(canvas.rows(drawn.h), stride, format)
    }
}
