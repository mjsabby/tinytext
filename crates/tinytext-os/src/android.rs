//! Android. Its own `Canvas` draws everything, and finds a font of the system for what is not in those that text was measured with.
//!
//! All of that is in `android/TinyTextOs.kt`, which has to be a part of the app. Here it is called.

#[allow(unsafe_code)]
mod bridge;

use crate::letter::emoji_text;
use crate::native::{Drawn, Format, Raster, Rasterize};
use crate::{Error, FontBlobs};
use bridge::Helper;
use jni::Env;
use jni::objects::JObject;
use tinytext_glyph::FontFace;

pub(crate) struct Rasterizer {
    helper: Helper,
    pixels: Vec<u8>,
    /// What an emoji is asked for with.
    text: String,
}

impl Rasterizer {
    pub fn new(env: &Env<'_>, context: &JObject<'_>, fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        Ok(Self { helper: Helper::new(env, context, fonts)?, pixels: vec![], text: String::new() })
    }
}

impl Rasterize for Rasterizer {
    fn draw(&mut self, face: FontFace, cluster: &str, size_px: u16, shift: f32) -> Option<Raster<'_>> {
        let (text, format) = match face {
            FontFace::Emoji => (emoji_text(cluster, &mut self.text), Format::Rgba),
            _ => (cluster, Format::Coverage),
        };
        let [w, h, right, down, stride] = self.helper.draw(face, text, size_px, shift, &mut self.pixels)?;
        let drawn = Drawn { w, h, right, down };
        drawn.find(&self.pixels, stride.into(), format)
    }
}
