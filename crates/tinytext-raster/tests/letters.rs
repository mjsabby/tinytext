//! Draws letters of the three fonts one by one, and looks at their pixels. What they have to be is from the outlines, and from no other rasterizer.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod common;

use common::{FONTS, Letter, Pen, SHIFTS, TEXT, checks};
use tinytext_glyph::{FontFace, GlyphBackend};
use tinytext_raster::{FontBlobs, Rasterizer};

fn pen() -> Pen<'static> {
    Pen::new(&FONTS).unwrap()
}

macro_rules! tests {
    ($($name:ident)*) => {
        $(
            #[test]
            fn $name() {
                let mut pen = pen();
                checks::$name(&mut |face, text, size_px, shift| pen.check(face, text, size_px, shift));
            }
        )*
    };
}
// The others are of emoji and of what the fonts lack.
tests! {
    letters_are_where_the_fonts_have_them
    all_of_ascii_is_there
    letters_cover_as_much_as_their_outlines
    a_shift_moves_a_letter_by_as_much
    boxes_to_tick_are_of_one_size
    what_can_not_be_drawn_is_nothing
}

/// Every character that a face may have.
fn all_characters() -> impl Iterator<Item = char> {
    (0x20..0x2b08).chain([0xfffd]).filter_map(char::from_u32)
}

/// That nothing is in the border is checked for each letter that is drawn here.
#[test]
fn every_letter_of_the_fonts_can_be_drawn() {
    let mut pen = pen();
    let count = TEXT.map(|face| {
        let is_there = |c: &char| {
            let drawn = [9, 14, 31].map(|size_px| pen.draw(face, &c.to_string(), size_px, 0.5));
            assert!(drawn.iter().all(Option::is_some) || drawn.iter().all(Option::is_none), "{c:?} in {face:?}");
            drawn.iter().flatten().for_each(|letter| assert!(letter.ink() > 0.1, "{c:?} in {face:?} is empty"));
            drawn[0].is_some()
        };
        all_characters().filter(is_there).count()
    });
    // As many as have an outline, without U+00AD, which is nothing in a text.
    assert_eq!(count, [493, 493, 493, 493, 638]);
}

/// In each row, as much ink as is left of a pixel has to get less with every step to the right, but by no more than is in a quarter of a pixel. This is
/// exact, whatever the letter looks like.
#[test]
fn a_shift_moves_all_ink_by_a_quarter_of_a_pixel_each() {
    let mut pen = pen();
    for (face, size_px) in TEXT.into_iter().flat_map(|face| [11, 14, 18].map(|size_px| (face, size_px))) {
        for c in '!'..='~' {
            let at = SHIFTS.map(|shift| pen.draw(face, &c.to_string(), size_px, shift).unwrap());
            // One more step, and it is the first one again, a pixel farther right.
            let whole = Letter { left: at[0].left + 1, ..at[0].clone() };
            let steps: Vec<&Letter> = at.iter().chain([&whole]).collect();
            for two in steps.windows(2) {
                assert_eq!((two[1].above, two[1].h), (two[0].above, two[0].h), "{c:?} in {face:?} at {size_px}");
                assert!((0..=1).contains(&(two[1].left - two[0].left)), "{c:?} in {face:?} at {size_px} jumps");
                for y in -two[0].above..two[0].h as i32 - two[0].above {
                    let (mut before, mut after) = (0.0, 0.0);
                    for (count, x) in (two[0].left..=whole.left + whole.w as i32).enumerate() {
                        before += f32::from(two[0].at(x, y)) / 255.0;
                        after += f32::from(two[1].at(x, y)) / 255.0;
                        // Each pixel is rounded to a whole number.
                        let slack = (count + 1) as f32 / 255.0;
                        assert!(
                            (-slack..=0.25 + slack).contains(&(before - after)),
                            "{c:?} in {face:?} at {size_px}: {before} and then {after} up to {x} in row {y}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn semi_bold_is_bolder() {
    let mut pen = pen();
    for [regular, bold] in
        [[FontFace::InterRegular, FontFace::InterSemiBold], [FontFace::InterRegularTnum, FontFace::InterSemiBoldTnum]]
    {
        for (size_px, c) in [14, 48].into_iter().flat_map(|size_px| ('!'..='~').map(move |c| (size_px, c))) {
            let [thin, thick] = [regular, bold].map(|face| pen.draw(face, &c.to_string(), size_px, 0.0).unwrap().ink());
            assert!((1.1..1.95).contains(&(thick / thin)), "{c:?} at {size_px} has {} times the ink", thick / thin);
        }
    }
}

/// An `a` in columns is that of Inter, and figures are not.
#[test]
fn columns_take_what_they_lack_from_inter() {
    let mut pen = pen();
    for [plain, tabular] in
        [[FontFace::InterRegular, FontFace::InterRegularTnum], [FontFace::InterSemiBold, FontFace::InterSemiBoldTnum]]
    {
        let mut differs = |text: &str| pen.draw(plain, text, 40, 0.0) != pen.draw(tabular, text, 40, 0.0);
        assert!(!["a", "W", "é", "☑"].into_iter().any(&mut differs));
        assert!(["1", "+", "."].into_iter().all(&mut differs));
    }
}

#[test]
fn what_is_too_large_or_makes_no_sense_is_nothing() {
    let mut pen = pen();
    // The size of a letter counts, and not that of its font.
    assert!(pen.draw(FontFace::InterRegular, ".", 1022, 0.75).is_some());
    let wide = pen.draw(FontFace::MonoRegular, "█", 770, 0.0).unwrap();
    assert!(wide.h > 1_000 && wide.pixels.iter().filter(|value| **value == 255).count() > 460 * 1_000);
    for (face, text, size_px) in [
        (FontFace::MonoRegular, "█", 780),
        (FontFace::InterRegular, "⊗", 1022),
        (FontFace::InterRegular, ".", 1023),
        (FontFace::InterRegular, ".", u16::MAX),
        (FontFace::InterRegular, ".", 0),
        (FontFace::Emoji, "🚀", 32),
        (FontFace::Emoji, "a", 32),
        (FontFace::InterRegular, "ab", 20),
        (FontFace::InterRegular, "x\u{302}", 20),
        (FontFace::InterRegular, "ℝ", 20),
        (FontFace::MonoRegular, "🚀", 20),
        (FontFace::MonoRegular, "\u{ad}", 20),
    ] {
        assert!(pen.draw(face, text, size_px, 0.0).is_none(), "{text:?} in {face:?} at {size_px}");
    }
    for shift in [-0.25, 1.0, f32::INFINITY, f32::NAN] {
        assert_eq!(pen.draw(FontFace::InterRegular, "a", 20, shift), None);
    }
}

/// With less room for a tile than it takes, nobody is asked for room in a picture. `Pen` checks that.
#[test]
fn what_does_not_fit_into_its_tile_is_nothing() {
    let rasterizer = Rasterizer::new(&FONTS).unwrap();
    let mut scratch = Box::default();
    let full = pen().draw(FontFace::InterRegular, "g", 30, 0.0).unwrap();
    let needed = (full.w + 2) * (full.h + 2);
    for (len, is_drawn) in [(needed, true), (needed - 1, false), (0, false)] {
        let (mut tile, mut given) = (vec![0xee; len], 0);
        let mut backend = rasterizer.with_sink(&mut scratch, &mut tile, |_, pixels| given += pixels.len());
        assert_eq!(common::ask(&mut backend, (FontFace::InterRegular, "g", 30, 0.0)).is_some(), is_drawn);
        drop(backend);
        assert_eq!(given, if is_drawn { needed } else { 0 });
    }
}

/// As much as `Rasterizer::with_sink` and the README say that it takes. What does not fit is known before there is room for it, so none gets any.
#[test]
fn all_letters_fit_into_the_tiles_that_are_spoken_of() {
    let rasterizer = Rasterizer::new(&FONTS).unwrap();
    let mut scratch = Box::default();
    for (size_px, enough) in [(64, 8 * 1024), (256, 128 * 1024)] {
        let mut tile = vec![0; enough];
        let mut backend = rasterizer.with_sink(&mut scratch, &mut tile, |_, _| panic!("there was no room"));
        for (face, shift) in TEXT.into_iter().flat_map(|face| SHIFTS.map(|shift| (face, shift))) {
            let mut fit = 0;
            for c in all_characters() {
                let text = c.to_string();
                let found = backend.rasterize_into_atlas(face, &text, size_px, shift, &mut |_, _, _| {
                    fit += 1;
                    None
                });
                assert_eq!(found, None);
            }
            assert_eq!(fit, if face == FontFace::MonoRegular { 638 } else { 493 }, "{face:?} at {size_px}");
        }
    }
}

#[test]
fn fonts_that_are_none_are_an_error() {
    for (fonts, name) in [
        (FontBlobs { inter: b"", ..FONTS }, "Inter: "),
        (FontBlobs { inter_tnum: b"this is no font", ..FONTS }, "Inter Tnum: "),
        (FontBlobs { jetbrains_mono: &checks::JETBRAINS_MONO[..100], ..FONTS }, "JetBrains Mono: "),
        // It has only one weight.
        (FontBlobs { inter: checks::JETBRAINS_MONO, ..FONTS }, "Inter: "),
    ] {
        let why = Rasterizer::new(&fonts).err().unwrap().to_string();
        assert!(why.starts_with(name) && why.len() > name.len(), "{why}");
    }
}
