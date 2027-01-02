//! How long it takes to draw a letter, from its character to its pixels.
//!
//!     cargo bench -p tinytext-raster
//!
//! On Linux it says how long FreeType takes as well.

use std::hint::black_box;
use std::time::Instant;
use tinytext_glyph::{AtlasKind, AtlasSlot, BORDER, FontFace, GlyphBackend};
use tinytext_raster::{FontBlobs, Rasterizer, Scratch};

const FONTS: FontBlobs<'_> = FontBlobs {
    inter: include_bytes!("../../tinytext-os/tests/fonts/Inter.ttf"),
    inter_tnum: include_bytes!("../../tinytext-os/tests/fonts/InterTnum.ttf"),
    jetbrains_mono: include_bytes!("../../tinytext-os/tests/fonts/JetBrainsMono.ttf"),
};

/// Draws all of ASCII over and over, and gives the time that a letter takes, in microseconds. It is the least of some rounds, as all else is noise.
fn time<B: GlyphBackend>(backend: &mut B, mut after: impl FnMut(&mut B), face: FontFace, size_px: u16) -> f64 {
    let text: Vec<String> = ('!'..='~').map(String::from).collect();
    let mut alloc = |kind: AtlasKind, w: u16, h: u16| {
        let [w, h] = [w, h].map(|side| side.saturating_add(BORDER.saturating_mul(2)));
        Some(AtlasSlot { kind, x: 0, y: 0, w, h })
    };
    let mut best = f64::INFINITY;
    for _ in 0..100 {
        let start = Instant::now();
        for letter in &text {
            black_box(backend.rasterize_into_atlas(face, black_box(letter), size_px, 0.25, &mut alloc));
        }
        best = best.min(start.elapsed().as_secs_f64() * 1e6 / text.len() as f64);
        after(backend);
    }
    best
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rasterizer = Rasterizer::new(&FONTS)?;
    let (mut scratch, mut tile) = (Box::<Scratch>::default(), vec![0; 128 * 1024]);
    #[cfg(target_os = "linux")]
    let mut system = tinytext_os::PlatformBackend::new(&tinytext_os::FontBlobs {
        inter: FONTS.inter,
        inter_tnum: FONTS.inter_tnum,
        jetbrains_mono: FONTS.jetbrains_mono,
    })?;
    println!("µs for each letter of ASCII");
    for face in [FontFace::InterRegular, FontFace::InterSemiBold, FontFace::MonoRegular] {
        for size_px in [14, 28, 56, 256] {
            let mut backend = rasterizer.with_sink(&mut scratch, &mut tile, |_, pixels| {
                black_box(pixels);
            });
            let ours = time(&mut backend, |_| (), face, size_px);
            print!("{:<16}{size_px:>4} px{ours:>9.2}", format!("{face:?}"));
            #[cfg(target_os = "linux")]
            {
                let theirs = time(&mut system, |system| drop(system.drain_uploads()), face, size_px);
                print!("{theirs:>9.2} with FreeType");
            }
            println!();
        }
    }
    Ok(())
}
