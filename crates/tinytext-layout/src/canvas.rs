//! Measuring text with a browser canvas.
//!
//! ```ignore
//! let text = Text::new("Hello, world", &font, &measure);
//! let layout = text.lay_out(Some(300.0), Align::Start);
//! place_exactly(&context);
//! context.set_font(&font.css(font.size()));
//! for piece in &layout.pieces {
//!     context.fill_text(piece.text(text.text), (x + piece.x).into(), (y + piece.baseline).into())?;
//! }
//! ```

use crate::{Extent, Measure};
use core::cell::RefCell;
use core::hash::Hash;
use js_sys::Reflect;
use std::collections::HashMap;
use std::string::String;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{CanvasRenderingContext2d, FontFace, FontFaceDescriptors, HtmlCanvasElement};

/// Text is measured this large and not at its own size, for which some browsers round.
const LARGE: f32 = 100.0;

/// A font at a size.
pub trait CanvasFont: Clone + Eq + Hash {
    /// What a canvas's `font` has to be for it to be so many pixels large, such as `italic 600 14px "Inter", sans-serif`.
    fn css(&self, size: f32) -> String;

    /// Its size in pixels.
    fn size(&self) -> f32;

    /// How high its lines are.
    fn leading(&self) -> f32;
}

/// Has letters go where they belong, and not to whole pixels. Without it, text that is drawn can be wider or narrower than it was measured.
/// Browsers that do not know of this do the same as ever.
pub fn place_exactly(context: &CanvasRenderingContext2d) {
    let _ = Reflect::set(context, &"textRendering".into(), &"geometricPrecision".into());
}

/// Gives the page a font from a file, and waits until the browser has taken it. `about` says what weights it has, for example.
pub async fn load_font(name: &str, file: &[u8], about: &FontFaceDescriptors) -> Result<(), JsValue> {
    let page = web_sys::window().and_then(|window| window.document()).ok_or("there is no page")?;
    let face = FontFace::new_with_u8_array_and_descriptors(name, file, about)?;
    JsFuture::from(face.load()?).await?;
    page.fonts().add(&face)?;
    Ok(())
}

/// What text in one font is measured with. To set a canvas to another font takes about as long as to measure a word.
struct Ruler {
    context: CanvasRenderingContext2d,
    extent: Extent,
    /// From what is measured to what it is at the font's size.
    share: f32,
}

impl Ruler {
    fn new(font: &impl CanvasFont) -> Option<Self> {
        let canvas =
            web_sys::window()?.document()?.create_element("canvas").ok()?.unchecked_into::<HtmlCanvasElement>();
        let context = canvas.get_context("2d").ok()??.unchecked_into::<CanvasRenderingContext2d>();
        place_exactly(&context);
        context.set_font(&font.css(LARGE));
        let (share, found) = (font.size() / LARGE, context.measure_text("0").ok()?);
        let [ascent, descent] =
            [found.font_bounding_box_ascent(), found.font_bounding_box_descent()].map(|large| large as f32 * share);
        Some(Self { context, extent: Extent::of_font(ascent, descent, font.leading()), share })
    }
}

/// Measures text with the browser's `measureText`. Fonts have to be loaded before they are first used here.
pub struct CanvasMeasure<F>(RefCell<HashMap<F, Option<Ruler>>>);

impl<F> Default for CanvasMeasure<F> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<F: CanvasFont> CanvasMeasure<F> {
    fn with<T: Default>(&self, font: &F, ask: impl FnOnce(&Ruler) -> T) -> T {
        let mut rulers = self.0.borrow_mut();
        if let Some(ruler) = rulers.get(font) {
            return ruler.as_ref().map(ask).unwrap_or_default();
        }
        rulers.entry(font.clone()).or_insert_with(|| Ruler::new(font)).as_ref().map(ask).unwrap_or_default()
    }
}

impl<F: CanvasFont> Measure for CanvasMeasure<F> {
    type Style = F;

    fn width(&self, text: &str, font: &F) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.with(font, |ruler| {
            ruler.context.measure_text(text).map_or(0.0, |found| found.width() as f32 * ruler.share)
        })
    }

    fn extent(&self, font: &F) -> Extent {
        self.with(font, |ruler| ruler.extent)
    }
}
