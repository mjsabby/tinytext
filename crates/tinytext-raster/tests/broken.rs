//! Fonts that are cut off, broken or made to do harm. They give letters that make sense or none, and never a panic or a loop without an end.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod common;

use common::{FONTS, Letter, Pen, TEXT, checks};
use tinytext_glyph::FontFace;
use tinytext_raster::{FontBlobs, Rasterizer};

fn dice(mut seed: u64) -> impl FnMut(usize) -> usize {
    move |below| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 8) as usize % below.max(1)
    }
}

/// Draws some letters in all faces, and says how many there were.
fn draw_some(fonts: &FontBlobs<'_>, roll: &mut impl FnMut(usize) -> usize, count: usize) -> usize {
    let Ok(mut pen) = Pen::new(fonts) else { return 0 };
    let draw = |_: &usize| {
        let first = [0x20, 0xa0, 0x391, 0x2010, 0x2190, 0x2500, 0x2600][roll(7)];
        let c = char::from_u32((first + roll(0x60)) as u32).unwrap();
        pen.draw(TEXT[roll(5)], &c.to_string(), [1, 9, 20, 60][roll(4)], roll(4) as f32 / 4.0).is_some()
    };
    (0..count).filter(draw).count()
}

#[test]
fn fonts_that_are_cut_off() {
    let mut roll = dice(3);
    let blobs = [checks::INTER, checks::INTER_TNUM, checks::JETBRAINS_MONO];
    for (which, blob) in blobs.into_iter().enumerate() {
        // All of the directory, and then some places in the tables.
        for len in (0..400).chain((400..blob.len()).step_by(blob.len() / 250)) {
            let mut all = blobs;
            all[which] = &blob[..len];
            let [inter, inter_tnum, jetbrains_mono] = all;
            draw_some(&FontBlobs { inter, inter_tnum, jetbrains_mono }, &mut roll, 12);
        }
    }
}

/// Where a table of a font is.
fn table(font: &[u8], tag: &[u8; 4]) -> Option<std::ops::Range<usize>> {
    let number = |at: usize| u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) as usize;
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let record = (0..count).map(|at| 12 + 16 * at).find(|at| &font[*at..at + 4] == tag)?;
    Some(number(record + 8)..number(record + 8) + number(record + 12))
}

/// Breaks some bytes of one table over and over. `tag` is which one.
fn break_table(tag: &[u8; 4], rounds: usize) {
    let (mut roll, mut drawn) = (dice(u64::from(u32::from_be_bytes(*tag))), 0);
    let blobs = [checks::INTER, checks::INTER_TNUM, checks::JETBRAINS_MONO].map(<[u8]>::to_vec);
    for _ in 0..rounds {
        let mut all = blobs.clone();
        for blob in &mut all {
            let Some(place) = table(blob, tag) else { continue };
            // What a table begins with says the most about it.
            let len = if roll(3) == 0 { place.len().min(40) } else { place.len() };
            for _ in 0..1 + roll(1 + len / 20) {
                let at = place.start + roll(len);
                blob[at] = [roll(256) as u8, 0, 0xff, blob[at] ^ 1 << roll(8)][roll(4)];
            }
        }
        let [inter, inter_tnum, jetbrains_mono] = &all;
        drawn += draw_some(&FontBlobs { inter, inter_tnum, jetbrains_mono }, &mut roll, 30);
    }
    assert!(drawn > rounds / 4, "only {drawn} letters were drawn with a broken {tag:?}");
}

macro_rules! broken {
    ($($name:ident: $tag:literal)*) => {
        $(
            #[test]
            fn $name() {
                break_table($tag, 400);
            }
        )*
    };
}
broken! {
    a_broken_glyf: b"glyf"
    a_broken_loca: b"loca"
    a_broken_gvar: b"gvar"
    a_broken_cmap: b"cmap"
    a_broken_fvar: b"fvar"
    a_broken_head: b"head"
    a_broken_maxp: b"maxp"
}

/// The bytes of numbers.
fn words(words: &[i32]) -> Vec<u8> {
    words.iter().flat_map(|word| (*word as u16).to_be_bytes()).collect()
}

/// A glyph whose points are all said to be on its outline or not, and are far from each other.
fn simple(contours: &[&[(i32, i32, bool)]]) -> Vec<u8> {
    let points: Vec<_> = contours.concat();
    let mut glyph = words(&[contours.len() as i32, 0, 0, 0, 0]);
    let ends = contours.iter().scan(-1, |end, contour| {
        *end += contour.len() as i32;
        Some(*end)
    });
    glyph.extend(words(&ends.collect::<Vec<_>>()));
    glyph.extend(words(&[0]));
    glyph.extend(points.iter().map(|(.., is_on)| u8::from(*is_on)));
    for axis in [|p: &(i32, i32, bool)| p.0, |p: &(i32, i32, bool)| p.1] {
        let before = [0].into_iter().chain(points.iter().map(axis));
        glyph.extend(words(&points.iter().map(axis).zip(before).map(|(at, before)| at - before).collect::<Vec<_>>()));
    }
    glyph
}

/// A glyph that is made of others, each with what is said of it, which glyph it is, and what comes after that.
fn composite(parts: &[(i32, i32, &[i32])]) -> Vec<u8> {
    let mut glyph = words(&[-1, 0, 0, 0, 0]);
    for (at, (said, part, rest)) in parts.iter().enumerate() {
        let more = if at + 1 < parts.len() { 0x20 } else { 0 };
        glyph.extend(words(&[said | more, *part]));
        glyph.extend(words(rest));
    }
    glyph
}

/// What is said of a part that goes somewhere, with two bytes for each number.
const AT: i32 = 0x0003;

/// A font of 1000 units with some glyphs, the second of which is for `A`, the third for `B`, and so on. Glyph 1 is for U+1F600 as well.
fn font(glyphs: &[Vec<u8>]) -> Vec<u8> {
    let long = |value: usize| (value as u32).to_be_bytes();
    let (mut glyf, mut loca) = (vec![], long(0).to_vec());
    for glyph in glyphs {
        glyf.extend(glyph);
        loca.extend(long(glyf.len()));
    }
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&1_000_u16.to_be_bytes());
    head[51] = 1;
    let maxp = [long(0x0001_0000).to_vec(), words(&[glyphs.len() as i32])].concat();
    // The first is from U+41 on, and the second is only U+1F600.
    let mut cmap = words(&[0, 1, 3, 10]);
    for value in [12, 12 << 16, 40, 0, 2, 0x41, 0x40 + glyphs.len() + 8, 1, 0x1_f600, 0x1_f600, 1] {
        cmap.extend(long(value));
    }
    let tables = [(b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"loca", loca), (b"maxp", maxp)];
    let mut font = [long(0x0001_0000).to_vec(), words(&[tables.len() as i32, 0, 0, 0])].concat();
    let mut at = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        font.extend([&tag[..], &[0; 4], &long(at), &long(table.len())].concat());
        at += table.len();
    }
    tables.iter().for_each(|(_, table)| font.extend(table));
    font
}

/// Draws one letter of a font with such glyphs.
fn draw(glyphs: &[Vec<u8>], text: &str, size_px: u16) -> Option<Letter> {
    let font = font(glyphs);
    Pen::new(&FontBlobs { jetbrains_mono: &font, ..FONTS }).unwrap().draw(FontFace::MonoRegular, text, size_px, 0.0)
}

const SQUARE: &[(i32, i32, bool)] = &[(0, 0, true), (0, 100, true), (100, 100, true), (100, 0, true)];

fn ink(letter: &Letter) -> Vec<(i32, i32)> {
    let places = (0..letter.h as i32).flat_map(|y| (0..letter.w as i32).map(move |x| (x, y)));
    places.map(|(x, y)| (letter.left + x, y - letter.above)).filter(|(x, y)| letter.at(*x, *y) == 255).collect()
}

#[test]
fn a_font_made_by_hand_is_drawn() {
    let none = || vec![];
    // At 20 pixels the square is 2 wide and high.
    let square = draw(&[none(), simple(&[SQUARE])], "A", 20).unwrap();
    assert_eq!((square.left, square.above, square.w, square.h, &square.pixels[..]), (0, 2, 2, 2, &[255; 4][..]));
    assert_eq!(draw(&[none(), simple(&[SQUARE])], "😀", 20), Some(square));
    // It may go around the other way, or have a hole.
    let back: Vec<_> = SQUARE.iter().rev().copied().collect();
    assert_eq!(draw(&[none(), simple(&[&back])], "A", 20).unwrap().pixels, [255; 4]);
    let hole = [(50, 50, true), (100, 50, true), (100, 100, true), (50, 100, true)];
    assert_eq!(draw(&[none(), simple(&[SQUARE, &hole])], "A", 20).unwrap().pixels, [255, 0, 255, 255]);
    // Without a point on it, it is round and still as wide and high as the middles of its sides are.
    let round: Vec<_> = SQUARE.iter().map(|(x, y, _)| (10 * x, 10 * y, false)).collect();
    let round = draw(&[none(), simple(&[&round])], "A", 100).unwrap();
    assert_eq!((round.left, round.above, round.w, round.h), (0, 100, 100, 100));
    // Four pieces of a parabola have five sixths of the square around them.
    assert!((round.ink() - 10_000.0 * 5.0 / 6.0).abs() < 10.0, "it has {}", round.ink());

    // Two parts: one farther right and up, and one that is turned to the left, where up was, and twice as high.
    let parts = composite(&[(AT, 1, &[100, 50]), (AT | 0x80, 1, &[0, 0, 0, 0x4000, -0x8000, 0])]);
    let both = draw(&[none(), simple(&[SQUARE]), parts], "B", 20).unwrap();
    assert_eq!((both.left, both.above, both.w, both.h), (-4, 3, 8, 3));
    let wanted = [
        (2, -3),
        (3, -3),
        (2, -2),
        (3, -2),
        (-4, -2),
        (-3, -2),
        (-2, -2),
        (-1, -2),
        (-4, -1),
        (-3, -1),
        (-2, -1),
        (-1, -1),
    ];
    let mut found = ink(&both);
    found.sort_unstable();
    let mut wanted = wanted.to_vec();
    wanted.sort_unstable();
    assert_eq!(found, wanted);
}

#[test]
fn glyphs_that_make_no_sense_are_nothing() {
    let none = || vec![];
    let square = || simple(&[SQUARE]);
    let far = [(0, 0, true), (30_000, 30_000, true), (-30_000, 30_000, true)];
    let many: Vec<_> = (0..513).map(|at| (at % 7, at, true)).collect();
    for (what, glyphs) in [
        ("is made of itself", vec![none(), composite(&[(AT, 1, &[0, 0])])]),
        (
            "is made of one that is made of it",
            vec![none(), composite(&[(AT, 2, &[0, 0])]), composite(&[(AT, 1, &[0, 0]), (AT, 1, &[0, 0])])],
        ),
        ("is made of one that is not there", vec![none(), composite(&[(AT, 999, &[0, 0])])]),
        ("is said to go where two points meet", vec![none(), composite(&[(0x0001, 2, &[0, 0])]), square()]),
        ("is moved before it is scaled", vec![none(), composite(&[(AT | 0x0808, 2, &[1, 1, 0x2000])]), square()]),
        ("is not there", vec![none()]),
        ("is empty", vec![none(), none()]),
        ("has no contours", vec![none(), words(&[0, 0, 0, 0, 0])]),
        ("is a line", vec![none(), simple(&[&SQUARE[..2]])]),
        ("is a line of three points", vec![none(), simple(&[&[(0, 0, true), (0, 5, true), (0, 9, true)]])]),
        ("is too wide", vec![none(), simple(&[&far])]),
        ("has too many points", vec![none(), simple(&[&many])]),
        (
            "has contours that end before they begin",
            vec![none(), words(&[2, 0, 0, 0, 0, 5, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0])],
        ),
        ("has most contours", vec![none(), words(&[i32::from(i16::MAX), 0, 0, 0, 0, -1, -1])]),
        ("is cut off", vec![none(), square()[..20].to_vec()]),
        ("is cut off in the middle of a part", vec![none(), composite(&[(AT, 1, &[0])])]),
        ("goes on after its last part", vec![none(), words(&[-1, 0, 0, 0, 0, AT | 0x20, 2, 0, 0]), square()]),
    ] {
        assert!(draw(&glyphs, "A", 40).is_none(), "something that {what} was drawn");
    }
}

/// Each is made of the one after it ten times over. That would be a million, if anyone counted.
#[test]
fn a_glyph_can_not_be_made_of_too_many() {
    let more = |next: i32| composite(&vec![(AT, next, &[1, 1][..]); 10]);
    let mut glyphs = vec![vec![]];
    glyphs.extend((2..8).map(more));
    for last in [vec![], simple(&[SQUARE])] {
        glyphs.truncate(7);
        glyphs.push(last);
        assert!(draw(&glyphs, "A", 40).is_none());
    }
    // A hundred would have few enough points, and are too many all the same.
    assert!(draw(&glyphs, "E", 40).is_none());
    // Ten of them are fine, and so are some that are deep.
    assert!(draw(&glyphs, "F", 40).is_some());
    let chain = |deep: i32| {
        let mut glyphs = vec![vec![]];
        glyphs.extend((2..2 + deep).map(|next| composite(&[(AT, next, &[10, 0])])));
        glyphs.push(simple(&[SQUARE]));
        draw(&glyphs, "A", 100)
    };
    assert_eq!(chain(6).map(|letter| letter.left), Some(6));
    assert!(chain(7).is_none());
}

#[test]
fn a_font_that_lacks_something_is_an_error() {
    for (font, tags) in [
        (checks::INTER, &[b"head", b"maxp", b"cmap", b"loca", b"glyf", b"fvar", b"gvar"][..]),
        (checks::JETBRAINS_MONO, &[b"head", b"maxp", b"cmap", b"loca", b"glyf"][..]),
    ] {
        for tag in tags {
            let mut font = font.to_vec();
            let at = font.windows(4).position(|at| at == *tag).unwrap();
            font[at] = b'?';
            let fonts = if font.len() == checks::INTER.len() {
                FontBlobs { inter: &font, ..FONTS }
            } else {
                FontBlobs { jetbrains_mono: &font, ..FONTS }
            };
            let why = Rasterizer::new(&fonts).err().map(|why| why.to_string());
            assert!(why.is_some(), "nobody misses {tag:?}");
        }
    }
}
