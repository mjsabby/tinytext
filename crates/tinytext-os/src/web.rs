//! Browsers. An `OffscreenCanvas` draws all letters, and the GPU copies them from there. No pixel is read back.

use crate::letter::{Bounds, LARGEST_LETTER, emoji_text, kind_of};
use crate::{Error, FontBlobs};
use js_sys::Reflect;
use tinytext_glyph::{AtlasKind, AtlasSlot, BORDER, FontFace, GlyphBackend, RasterMetrics};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{FontFaceDescriptors, FontFaceSet, OffscreenCanvas, OffscreenCanvasRenderingContext2d};

// No page has fonts of these names, and its own stay as they are.
const INTER: &str = "tinytext Inter";
const INTER_TNUM: &str = "tinytext Inter Tnum";
const JETBRAINS_MONO: &str = "tinytext JetBrains Mono";

/// What a canvas's `font` has to be.
fn css(face: FontFace, size_px: u16) -> String {
    let size = format_args!("{size_px}px");
    match face {
        FontFace::InterRegular => format!("400 {size} '{INTER}', sans-serif"),
        FontFace::InterRegularTnum => format!("400 {size} '{INTER_TNUM}', '{INTER}', sans-serif"),
        FontFace::InterSemiBold => format!("600 {size} '{INTER}', sans-serif"),
        FontFace::InterSemiBoldTnum => format!("600 {size} '{INTER_TNUM}', '{INTER}', sans-serif"),
        FontFace::MonoRegular => format!("400 {size} '{JETBRAINS_MONO}', monospace"),
        FontFace::Emoji => format!("{size} 'Apple Color Emoji', 'Segoe UI Emoji', 'Noto Color Emoji', sans-serif"),
    }
}

/// Fonts that were given to the page or the worker, and are taken away again in the end.
struct Loaded {
    all: FontFaceSet,
    faces: Vec<web_sys::FontFace>,
}

impl Loaded {
    fn new() -> Result<Self, Error> {
        let global = js_sys::global();
        let of = |from: &JsValue| Reflect::get(from, &"fonts".into()).ok().filter(JsValue::is_object);
        // In a worker, and in a page.
        let all = of(&global).or_else(|| of(&Reflect::get(&global, &"document".into()).ok()?));
        let all = all.ok_or(Error::new("there is nowhere to put fonts"))?.unchecked_into();
        Ok(Self { all, faces: vec![] })
    }

    /// Waits until the browser has taken a font.
    async fn add(&mut self, name: &str, bytes: &[u8], weights: &str) -> Result<(), Error> {
        let why = |why: JsValue| Error::because("the browser does not take a font", format_args!("{why:?}"));
        let about = FontFaceDescriptors::new();
        about.set_weight(weights);
        let face = web_sys::FontFace::new_with_u8_array_and_descriptors(name, bytes, &about).map_err(why)?;
        JsFuture::from(face.load().map_err(why)?).await.map_err(why)?;
        self.all.add(&face).map_err(why)?;
        self.faces.push(face);
        Ok(())
    }
}

impl Drop for Loaded {
    fn drop(&mut self) {
        for face in &self.faces {
            self.all.delete(face);
        }
    }
}

/// Draws letters with the browser, in a page or in a worker.
///
/// It has nothing to do with the GPU. Lend it what copies from a canvas to a texture for each frame, with [`PlatformBackend::with_sink`].
pub struct PlatformBackend {
    canvas: OffscreenCanvas,
    context: OffscreenCanvasRenderingContext2d,
    /// What the canvas's font is now. The browser takes a while to read another one.
    font: Option<(FontFace, u16)>,
    /// What an emoji is asked for with.
    text: String,
    _fonts: Loaded,
}

impl PlatformBackend {
    /// Takes the fonts that text was measured with, and waits until the browser has them.
    pub async fn new(fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        let mut loaded = Loaded::new()?;
        loaded.add(INTER, fonts.inter, "400 600").await?;
        loaded.add(INTER_TNUM, fonts.inter_tnum, "400 600").await?;
        loaded.add(JETBRAINS_MONO, fonts.jetbrains_mono, "400").await?;

        let side = u32::from(LARGEST_LETTER.saturating_add(BORDER.saturating_mul(2)));
        let canvas = OffscreenCanvas::new(side, side).map_err(|_| Error::new("there is no OffscreenCanvas"))?;
        let context = canvas.get_context("2d").ok().flatten().ok_or(Error::new("an OffscreenCanvas has no context"))?;
        let context: OffscreenCanvasRenderingContext2d = context.unchecked_into();
        // Letters are where they are, and not on whole pixels.
        let _ = Reflect::set(&context, &"textRendering".into(), &"geometricPrecision".into());
        // Its red is as much as its alpha then, and red is all that `r8unorm` keeps.
        context.set_fill_style_str("white");
        Ok(Self { canvas, context, font: None, text: String::new(), _fonts: loaded })
    }

    /// What to call [`Atlas::frame`](tinytext_glyph::Atlas::frame) with.
    ///
    /// `sink` is called for each letter as soon as it is drawn, with the slot that it is for, the canvas, and how wide and high it is on that, from the
    /// first corner on and with its border. It has to copy that at once, as the next letter is drawn to the same place:
    ///
    /// ```ignore
    /// // `copyExternalImageToTexture` with `premultipliedAlpha`, into the texture of `slot.kind`.
    /// let mut sink = |slot: AtlasSlot, canvas: &OffscreenCanvas, w: u32, h: u32| textures.copy(canvas, slot, w, h);
    /// let drawn = atlas.frame(&mut backend.with_sink(&mut sink), scale, &mut quads, draw);
    /// ```
    ///
    /// It is lent for a frame only, so that the textures are yours again when [`Atlas::too_small`](tinytext_glyph::Atlas::too_small) wants a larger
    /// one.
    pub fn with_sink<'b>(
        &'b mut self,
        sink: impl FnMut(AtlasSlot, &OffscreenCanvas, u32, u32) + 'b,
    ) -> impl GlyphBackend + 'b {
        WithSink { backend: self, sink }
    }
}

struct WithSink<'b, S> {
    backend: &'b mut PlatformBackend,
    sink: S,
}

impl<S: FnMut(AtlasSlot, &OffscreenCanvas, u32, u32)> GlyphBackend for WithSink<'_, S> {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        let PlatformBackend { canvas, context, font, text, .. } = &mut *self.backend;
        if *font != Some((face, size_px)) {
            context.set_font(&css(face, size_px));
            *font = Some((face, size_px));
        }
        let text = if face == FontFace::Emoji { emoji_text(cluster, text) } else { cluster };
        let found = context.measure_text(text).ok()?;
        let bounds = Bounds::around(
            shift - found.actual_bounding_box_left() as f32,
            found.actual_bounding_box_ascent() as f32,
            shift + found.actual_bounding_box_right() as f32,
            found.actual_bounding_box_descent() as f32,
        )?;
        let slot = alloc(kind_of(face), bounds.w, bounds.h)?;
        let (w, h, border) = (u32::from(slot.w), u32::from(slot.h), f32::from(BORDER));
        context.clear_rect(0.0, 0.0, w.into(), h.into());
        let (x, y) = (border - f32::from(bounds.left) + shift, border + f32::from(bounds.above));
        context.fill_text(text, x.into(), y.into()).ok()?;
        // Some browsers draw letters a little higher than they say.
        let (right, below, border) =
            (f64::from(w) - f64::from(border), f64::from(h) - f64::from(border), border.into());
        context.clear_rect(0.0, 0.0, w.into(), border);
        context.clear_rect(0.0, below, w.into(), border);
        context.clear_rect(0.0, 0.0, border, h.into());
        context.clear_rect(right, 0.0, border, h.into());
        (self.sink)(slot, canvas, w, h);
        Some(RasterMetrics { slot, bearing_x: bounds.left, bearing_y: bounds.above })
    }
}
