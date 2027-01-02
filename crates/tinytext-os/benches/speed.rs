//! How long it takes to draw letters with the system. Each is drawn once, when it is first seen.
//!
//!     cargo bench -p tinytext-os
//!
//! Give it the name of one of them and how often to do it, to look at nothing but that with hardware counters, as in `tinytext-glyph`.

fn main() {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    native::main();
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod native {
    use std::hint::black_box;
    use std::time::Instant;
    use tinytext_glyph::{Atlas, AtlasSlot, BORDER, Font, FontFace, GlyphBackend, GlyphQuad, Style};
    use tinytext_os::{FontBlobs, PlatformBackend};

    const FONTS: FontBlobs<'_> = FontBlobs {
        inter: include_bytes!("../tests/fonts/Inter.ttf"),
        inter_tnum: include_bytes!("../tests/fonts/InterTnum.ttf"),
        jetbrains_mono: include_bytes!("../tests/fonts/JetBrainsMono.ttf"),
    };
    const ASCII: &str =
        "!\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";
    const SHIFTS: [f32; 4] = [0.0, 0.25, 0.5, 0.75];

    fn backend() -> Option<PlatformBackend> {
        PlatformBackend::new(&FONTS).inspect_err(|why| eprintln!("{why}")).ok()
    }

    pub fn main() {
        let given: Vec<String> = std::env::args().skip(1).filter(|given| !given.starts_with('-')).collect();
        let (wanted, times) = (given.first(), given.get(1).and_then(|times| times.parse::<u32>().ok()));
        let mut found = false;
        let mut bench = |name: &str, letters: usize, run: &mut dyn FnMut()| {
            if wanted.is_some_and(|given| given != name) {
                return;
            }
            found = true;
            run();
            let start = Instant::now();
            let mut done = 0_u32;
            while times.map_or(start.elapsed().as_millis() < 300, |times| done < times) {
                run();
                done = done.saturating_add(1);
            }
            let each = start.elapsed().as_nanos() as f64 / f64::from(done.max(1));
            println!("{name:<14}{each:>12.0} ns{:>10.0} ns a letter", each / letters.max(1) as f64);
        };

        let Some(mut backend) = backend() else { return };
        for (name, face, letters, size_px) in [
            ("text", FontFace::InterRegular, ASCII, 14),
            ("text-bold", FontFace::InterSemiBold, ASCII, 28),
            ("text-mono", FontFace::MonoRegular, ASCII, 14),
            ("text-large", FontFace::InterRegular, ASCII, 96),
            ("text-system", FontFace::InterRegular, "ЖЗИЙКЛПФЦЧШЩЪЫЬЭЮЯ", 14),
            ("emoji", FontFace::Emoji, "🚀🎉🦊🌍🌙🔥🐕🍀🎲🎸🏆💡📦🔒🧠🧩", 32),
            ("emoji-large", FontFace::Emoji, "🚀🎉🦊🌍🌙🔥🐕🍀🎲🎸🏆💡📦🔒🧠🧩", 128),
        ] {
            let shifts = if size_px > 18 { &SHIFTS[..1] } else { &SHIFTS };
            bench(name, letters.chars().count().saturating_mul(shifts.len()), &mut || {
                for (at, _) in letters.char_indices() {
                    let letter = letters.get(at..).and_then(|rest| rest.get(..rest.chars().next()?.len_utf8()));
                    for shift in shifts {
                        black_box(backend.rasterize_into_atlas(
                            face,
                            letter.unwrap_or_default(),
                            size_px,
                            *shift,
                            &mut |kind, w, h| {
                                let [w, h] = [w, h].map(|side| side.saturating_add(BORDER.saturating_mul(2)));
                                Some(AtlasSlot { kind, x: 0, y: 0, w, h })
                            },
                        ));
                    }
                }
                black_box(backend.drain_uploads().map(|tile| tile.pixels.len()).sum::<usize>());
            });
        }

        // What is seen first when a program starts: all that is new, and all that it is used for.
        let mut quads = vec![GlyphQuad::default(); 4_096];
        let mut atlas = Box::new(Atlas::<4096>::new(1024));
        let styles = [false, true]
            .map(|tnum| Style { font: Font::InterRegular { tnum }, size: 13.0, color: 0xffff_ffff })
            .into_iter()
            .chain([Style { font: Font::InterSemiBold { tnum: false }, size: 20.0, color: 0xffff_ffff }]);
        let styles: Vec<Style> = styles.collect();
        bench("first-frame", 1, &mut || {
            atlas.clear();
            black_box(atlas.frame(&mut backend, 1.0, &mut quads, |painter| {
                for (line, style) in styles.iter().enumerate() {
                    painter.text("The quick brown fox jumps over 1,234,567.89 lazy dogs 🚀 🎉", style, 7.3, 20.0);
                    painter.text("AAPL +1.46% GOOG -0.82% MSFT 0.00% (after hours) ☑ done", style, line as f32, 40.0);
                }
            }));
            black_box(backend.drain_uploads().map(|tile| tile.pixels.len()).sum::<usize>());
        });
        bench("start", 1, &mut || {
            black_box(self::backend());
        });
        assert!(found, "unknown benchmark");
    }
}
