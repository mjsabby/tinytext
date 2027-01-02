//! Draws real letters with a browser, and looks at their pixels.
#![cfg(target_arch = "wasm32")]
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod checks;

use checks::Letter;
use std::cell::RefCell;
use tinytext_glyph::{Atlas, AtlasKind, AtlasSlot, BORDER, Font, FontFace, GlyphBackend, GlyphQuad, Painter, Style};
use tinytext_os::{FontBlobs, PlatformBackend};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
use web_sys::{OffscreenCanvas, OffscreenCanvasRenderingContext2d};

wasm_bindgen_test_configure!(run_in_browser);

const FONTS: FontBlobs<'_> =
    FontBlobs { inter: checks::INTER, inter_tnum: checks::INTER_TNUM, jetbrains_mono: checks::JETBRAINS_MONO };

async fn backend() -> PlatformBackend {
    PlatformBackend::new(&FONTS).await.unwrap()
}

/// What is on a canvas, as a GPU would copy it.
fn read(kind: AtlasKind, canvas: &OffscreenCanvas, w: u32, h: u32) -> Vec<u8> {
    let context = canvas.get_context("2d").unwrap().unwrap().unchecked_into::<OffscreenCanvasRenderingContext2d>();
    let pixels = context.get_image_data(0.0, 0.0, w.into(), h.into()).unwrap().data();
    let multiplied = pixels.chunks(4).map(|pixel| {
        let alpha = u16::from(pixel[3]);
        [0, 1, 2].map(|at| ((u16::from(pixel[at]) * alpha + 127) / 255) as u8).into_iter().chain([pixel[3]])
    });
    match kind {
        AtlasKind::MaskR8 => multiplied.filter_map(|mut pixel| pixel.next()).collect(),
        AtlasKind::ColorRgba => multiplied.flatten().collect(),
    }
}

fn draw(backend: &mut PlatformBackend, face: FontFace, text: &str, size_px: u16, shift: f32) -> Option<Letter> {
    let mut tiles = vec![];
    let found = backend
        .with_sink(|slot, canvas, w, h| tiles.push((slot, w, h, read(slot.kind, canvas, w, h))))
        .rasterize_into_atlas(face, text, size_px, shift, &mut |kind, w, h| {
            Some(AtlasSlot { kind, x: 7, y: 9, w: w + 2 * BORDER, h: h + 2 * BORDER })
        });
    let Some(found) = found else {
        assert!(tiles.is_empty());
        return None;
    };
    let (slot, [tile]) = (found.slot, &tiles[..]) else { panic!("{text:?} was drawn {} times", tiles.len()) };
    assert_eq!((tile.0, tile.1, tile.2), (slot, slot.w.into(), slot.h.into()));
    Some(Letter::new(slot.kind, [found.bearing_x, found.bearing_y], [slot.w, slot.h], &tile.3))
}

macro_rules! tests {
    ($($name:ident)*) => {
        $(
            #[wasm_bindgen_test]
            async fn $name() {
                let mut backend = backend().await;
                checks::$name(&mut |face, text, size_px, shift| draw(&mut backend, face, text, size_px, shift));
            }
        )*
    };
}
with_all_checks!(tests);

/// The textures belong to the app. They are lent for a frame, and can be replaced between two.
#[wasm_bindgen_test]
async fn a_picture_can_grow_between_frames() {
    let (mut atlas, mut backend) = (Atlas::<256>::new(64), backend().await);
    let (mut quads, mut sides) = ([GlyphQuad::default(); 64], [64_u16; 2]);
    let style = Style { font: Font::InterRegular { tnum: true }, size: 20.0, color: !0 };
    let text = "The quick brown fox 1,234 🚀🎉🦊";
    let draw = |painter: &mut Painter<'_, 256>| painter.text(text, &style, 0.0, 20.0);
    loop {
        let drawn = atlas.frame(
            &mut backend.with_sink(|slot, _, w, h| {
                let side = sides[slot.kind as usize];
                assert!(slot.x + slot.w <= side && slot.y + slot.h <= side);
                assert_eq!((w, h), (slot.w.into(), slot.h.into()));
            }),
            1.0,
            &mut quads,
            draw,
        );
        let Some((kind, side)) = atlas.too_small(1024) else {
            assert_eq!(drawn.left_out, 0);
            break;
        };
        sides[kind as usize] = side;
        atlas.grow(kind, side);
    }
    assert!(sides[0] > 64 && sides[1] > 64);
}

#[wasm_bindgen_test]
async fn what_is_no_font_is_an_error() {
    let why = PlatformBackend::new(&FontBlobs { inter: b"this is no font", ..FONTS }).await.err().unwrap();
    assert!(why.to_string().starts_with("the browser does not take a font: "), "{why}");
}

/// The fonts are gone with the backend, and another backend keeps its own.
#[wasm_bindgen_test]
async fn a_page_gets_its_fonts_back() {
    let fonts = js_sys::Reflect::get(&js_sys::global(), &"document".into()).unwrap();
    let fonts = js_sys::Reflect::get(&fonts, &"fonts".into()).unwrap().unchecked_into::<web_sys::FontFaceSet>();
    let before = fonts.size();
    let (first, second) = (RefCell::new(Some(backend().await)), &mut backend().await);
    assert_eq!(fonts.size(), before + 6);
    first.take();
    assert_eq!(fonts.size(), before + 3);
    assert!(draw(second, FontFace::InterRegular, "a", 20, 0.0).is_some());
}
