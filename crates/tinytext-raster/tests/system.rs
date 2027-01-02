//! Compares letters with what FreeType draws, which is what `tinytext-os` has text drawn by on Linux, and has both work together.
//!
//! It says how close they are with `cargo test -p tinytext-raster --test system -- --nocapture`.
#![cfg(target_os = "linux")]
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod common;

use common::{FONTS, Letter, Pen, SHIFTS, TEXT, Textures, ask, checks, frame};
use tinytext_glyph::{Atlas, AtlasKind, AtlasSlot, Font, FontFace, Painter, Style};
use tinytext_os::PlatformBackend;
use tinytext_raster::{FallbackBackend, RasterBackend};

fn system() -> PlatformBackend {
    let fonts = tinytext_os::FontBlobs {
        inter: FONTS.inter,
        inter_tnum: FONTS.inter_tnum,
        jetbrains_mono: FONTS.jetbrains_mono,
    };
    PlatformBackend::new(&fonts).unwrap()
}

/// What FreeType makes of a letter.
fn draw(system: &mut PlatformBackend, face: FontFace, text: &str, size_px: u16, shift: f32) -> Option<Letter> {
    let found = ask(system, (face, text, size_px, shift))?;
    let tile = system.drain_uploads().next()?;
    Some(Letter::new([found.bearing_x, found.bearing_y], found.slot, tile.pixels))
}

/// How much two letters differ, where a pixel has up to 255.
#[derive(Clone, Copy, Debug, Default)]
struct Difference {
    /// By how many pixels an edge of the one is elsewhere than that of the other.
    edge: i32,
    /// The sum of the squares for all pixels, and how many they are.
    squares: f64,
    count: f64,
    /// In the pixel where it is most.
    most: u8,
    /// How much more the one covers, as a part of that.
    ink: f32,
}

impl Difference {
    fn between(one: &Letter, other: &Letter) -> Self {
        let edges = |letter: &Letter| {
            let (left, top) = (letter.left, -letter.above);
            [left, top, left + letter.w as i32, top + letter.h as i32]
        };
        let (a, b) = (edges(one), edges(other));
        let mut found = Self { ink: one.ink() / other.ink() - 1.0, ..Self::default() };
        found.edge = a.iter().zip(b).map(|(a, b)| (a - b).abs()).max().unwrap();
        for (x, y) in
            (a[1].min(b[1])..a[3].max(b[3])).flat_map(|y| (a[0].min(b[0])..a[2].max(b[2])).map(move |x| (x, y)))
        {
            let by = one.at(x, y).abs_diff(other.at(x, y));
            (found.squares, found.count) = (found.squares + f64::from(by).powi(2), found.count + 1.0);
            found.most = found.most.max(by);
        }
        found
    }

    fn rms(&self) -> f64 {
        (self.squares / self.count).sqrt()
    }

    fn add(&mut self, other: &Self) {
        *self = Self {
            edge: self.edge.max(other.edge),
            squares: self.squares + other.squares,
            count: self.count + other.count,
            most: self.most.max(other.most),
            ink: self.ink.abs().max(other.ink.abs()),
        };
    }
}

/// Compares some letters in all faces at a size, and says how close they are.
fn compare(what: &str, letters: &[char], size_px: u16, shifts: &[f32]) {
    let (mut pen, mut system) = (Pen::new(&FONTS).unwrap(), system());
    for face in TEXT {
        let (mut all, mut worst, mut drawn) = (Difference::default(), (0.0, ' '), 0);
        for (c, shift) in letters.iter().flat_map(|c| shifts.iter().map(move |shift| (*c, *shift))) {
            let text = c.to_string();
            let Some(ours) = pen.draw(face, &text, size_px, shift) else { continue };
            let theirs = draw(&mut system, face, &text, size_px, shift).unwrap_or_else(|| panic!("only we have {c:?}"));
            let one = Difference::between(&ours, &theirs);
            let about = format!("{c:?} in {face:?} at {size_px} and {shift}: {one:?}");
            // FreeType takes where a curve is drawn towards for a part of it, which is farther out for the hearts.
            assert!(one.edge <= 1, "an edge is elsewhere for {about}");
            assert!(one.rms() < 4.0 && one.most <= 12, "{about}");
            assert!(one.ink.abs() * ours.ink() < 0.02 * ours.ink() + 0.05, "{about}");
            worst = if one.rms() > worst.0 { (one.rms(), c) } else { worst };
            all.add(&one);
            drawn += 1;
        }
        assert!(drawn > 0 && all.rms() < 1.5, "{face:?} at {size_px}: {all:?}");
        println!(
            "{what:<9} {:<18} {size_px:>3} px: {drawn:>4} letters, RMS {:.2}, worst {:.2} ({}), most in a pixel {:>2}, edges {}",
            format!("{face:?}"),
            all.rms(),
            worst.0,
            worst.1.escape_unicode(),
            all.most,
            all.edge,
        );
    }
}

macro_rules! sizes {
    ($($name:ident: $size_px:literal)*) => {
        $(
            #[test]
            fn $name() {
                let ascii: Vec<char> = ('!'..='~').collect();
                compare("ASCII", &ascii, $size_px, &SHIFTS);
                compare("boxes", &['☐', '☑', '☒', '✔'], $size_px, &SHIFTS);
                compare("accents", &['é', 'ñ', 'Å', 'ü'], $size_px, &SHIFTS);
            }
        )*
    };
}
sizes! {
    letters_are_as_freetype_has_them_at_11: 11
    letters_are_as_freetype_has_them_at_14: 14
    letters_are_as_freetype_has_them_at_24: 24
    letters_are_as_freetype_has_them_at_48: 48
    letters_are_as_freetype_has_them_at_128: 128
}

#[test]
fn all_that_the_fonts_have_is_as_freetype_has_it() {
    let all: Vec<char> = (0x20..0x2b08).chain([0xfffd]).filter_map(char::from_u32).collect();
    compare("all", &all, 15, &[0.0, 0.75]);
    compare("all", &all, 40, &[0.0]);
}

type Both = FallbackBackend<RasterBackend<'static>, PlatformBackend>;

fn both() -> Both {
    FallbackBackend::new(RasterBackend::new(&FONTS).unwrap(), system())
}

/// What was drawn, and whether it was FreeType or whatever else the system has.
fn tiles(both: &mut Both) -> Vec<(AtlasSlot, Vec<u8>, bool)> {
    let ours = both.primary.drain_uploads().map(|tile| (tile.slot, tile.pixels.to_vec(), false));
    ours.chain(both.fallback.drain_uploads().map(|tile| (tile.slot, tile.pixels.to_vec(), true))).collect()
}

/// All that `tinytext-os` is tested with is true of both together.
macro_rules! tests {
    ($($name:ident)*) => {
        $(
            #[test]
            fn $name() {
                let mut both = both();
                checks::$name(&mut |face, text, size_px, shift| {
                    let found = ask(&mut both, (face, text, size_px, shift));
                    let mut tiles = tiles(&mut both);
                    assert_eq!(tiles.len(), usize::from(found.is_some()));
                    let (found, (slot, tile, _)) = (found?, tiles.pop()?);
                    let at = [found.bearing_x, found.bearing_y];
                    Some(checks::Letter::new(slot.kind, at, [slot.w, slot.h], &tile))
                });
            }
        )*
    };
}
with_all_checks!(tests);

#[test]
fn the_system_draws_only_what_the_fonts_lack() {
    let mut both = both();
    for (face, text, is_systems) in [
        (FontFace::InterRegular, "a", false),
        (FontFace::InterSemiBoldTnum, "1", false),
        (FontFace::MonoRegular, "█", false),
        (FontFace::InterRegular, "é", false),
        (FontFace::InterRegular, "☑", false),
        (FontFace::InterRegular, "ℝ", true),
        (FontFace::MonoRegular, "Ж", true),
        (FontFace::InterRegular, "x\u{302}", true),
        (FontFace::Emoji, "🚀", true),
        (FontFace::Emoji, "❤", true),
        (FontFace::Emoji, "👩🏽\u{200d}💻", true),
        (FontFace::Emoji, "👨\u{200d}👩\u{200d}👧\u{200d}👦", true),
    ] {
        let found = ask(&mut both, (face, text, 32, 0.0)).unwrap();
        let tiles = tiles(&mut both);
        assert_eq!((tiles.len(), tiles[0].0, tiles[0].2), (1, found.slot, is_systems), "{text:?} in {face:?}");
        let kind = if face == FontFace::Emoji { AtlasKind::ColorRgba } else { AtlasKind::MaskR8 };
        assert_eq!(found.slot.kind, kind);
    }
}

/// Both draw into the same pictures, which are full over and over. Nothing may be left from before, of neither.
#[test]
fn pictures_that_both_draw_into_are_emptied_and_grow() {
    const INTER: Style = Style { font: Font::InterRegular { tnum: false }, size: 20.0, color: 0xffff_ffff };
    let (mut atlas, mut both, mut textures) = (Atlas::<1024>::new(128), both(), Textures::new(128));
    let mut resets = 0;
    for first in 0..60_u32 {
        let letters = (0..18).filter_map(|at| char::from_u32(0x41 + (first * 7 + at) % 57));
        let others = (0..3).filter_map(|at| char::from_u32(0x410 + (first * 3 + at) % 64));
        let emoji = (0..2).filter_map(|at| char::from_u32(0x1f600 + (first + at) % 50));
        let text: String = letters.chain(others).chain(emoji).collect();
        let generation = atlas.generation();
        let (drawn, quads) = frame(&mut atlas, &mut both, |painter| painter.text(&text, &INTER, 0.3, 40.0));
        assert_eq!(drawn.left_out, 0);
        resets += usize::from(atlas.generation() != generation);
        textures.write(tiles(&mut both).iter().map(|(slot, pixels, _)| (*slot, pixels.as_slice())));
        textures.check(&quads, &text, &INTER, &mut self::both(), |alone| {
            tiles(alone).into_iter().map(|(slot, pixels, _)| (slot, pixels)).collect()
        });
    }
    assert!(resets > 2, "there were only {resets}");

    // All is left in both queues while the pictures grow.
    let (mut atlas, mut both, mut textures) = (Atlas::<1024>::new(64), self::both(), Textures::new(64));
    let text = "The quick brown fox ℝ Ж 1,234,567 🚀🎉👩🏽\u{200d}💻🦊🐕🔥❤\u{fe0f}";
    let draw = |painter: &mut Painter<'_, 1024>| painter.text(text, &INTER, 0.3, 40.0);
    let (mut drawn, mut quads) = frame(&mut atlas, &mut both, draw);
    assert!(drawn.left_out > 0);
    while let Some((kind, side)) = atlas.too_small(2048) {
        textures.grow(kind, side);
        atlas.grow(kind, side);
        (drawn, quads) = frame(&mut atlas, &mut both, draw);
    }
    assert_eq!((drawn.left_out, atlas.generation()), (0, 0));
    textures.write(tiles(&mut both).iter().map(|(slot, pixels, _)| (*slot, pixels.as_slice())));
    textures.check(&quads, text, &INTER, &mut self::both(), |alone| {
        tiles(alone).into_iter().map(|(slot, pixels, _)| (slot, pixels)).collect()
    });
}
