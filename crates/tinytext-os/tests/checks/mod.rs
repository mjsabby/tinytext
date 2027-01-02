//! What has to be true of letters on every system. The numbers are from the outlines in the fonts, and not from what some system made of them.

use tinytext_glyph::{AtlasKind, BORDER, FontFace};

pub const INTER: &[u8] = include_bytes!("../fonts/Inter.ttf");
pub const INTER_TNUM: &[u8] = include_bytes!("../fonts/InterTnum.ttf");
pub const JETBRAINS_MONO: &[u8] = include_bytes!("../fonts/JetBrainsMono.ttf");

const TEXT: [FontFace; 5] = [
    FontFace::InterRegular,
    FontFace::InterRegularTnum,
    FontFace::InterSemiBold,
    FontFace::InterSemiBoldTnum,
    FontFace::MonoRegular,
];
const SHIFTS: [f32; 4] = [0.0, 0.25, 0.5, 0.75];

/// By how many pixels an edge may be elsewhere. Some browsers draw very large letters in another way, which is not as sharp.
fn slack(size_px: u16) -> f32 {
    if cfg!(target_os = "linux") {
        1.0 / 16.0
    } else if cfg!(target_arch = "wasm32") {
        1.0 + f32::from(size_px / 100)
    } else {
        1.0
    }
}

/// How many empty rows or columns there may be on any side of a letter. Some systems leave room for what they might draw there, and WebKit counts all
/// from the pen on if a letter is large.
fn spare(size_px: u16) -> usize {
    if cfg!(target_os = "linux") {
        1
    } else if cfg!(target_arch = "wasm32") {
        3 + usize::from(size_px) / 8
    } else {
        3
    }
}

/// How much more or less small and large letters may cover than their outlines, as a part of that. Chromium draws white text fatter than it is, and
/// other browsers fit it to whole rows if the desktop says so.
const MOST_OFF: (f32, f32) = if cfg!(target_os = "linux") {
    (0.03, 0.01)
} else if cfg!(target_arch = "wasm32") {
    (0.16, 0.04)
} else {
    (0.08, 0.03)
};

/// By how many pixels a letter may be elsewhere than its shift says.
const SHIFT_OFF: f32 = if cfg!(any(target_os = "linux", target_os = "android")) {
    0.02
} else if cfg!(target_arch = "wasm32") {
    0.12
} else {
    0.07
};

/// A letter without its border, and without empty rows and columns around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    pub kind: AtlasKind,
    /// How far right of the pen it begins.
    pub left: i32,
    /// How far above the baseline it begins.
    pub above: i32,
    pub w: usize,
    pub h: usize,
    /// A byte for each pixel, or four.
    pub pixels: Vec<u8>,
    /// How many empty rows or columns there were at most on one side.
    pub spare: usize,
}

impl Letter {
    /// Takes the border off, and checks that there is nothing in it.
    pub fn new(kind: AtlasKind, [bearing_x, bearing_y]: [i16; 2], [w, h]: [u16; 2], tile: &[u8]) -> Self {
        let (size, border) = (if kind == AtlasKind::MaskR8 { 1 } else { 4 }, usize::from(BORDER));
        let [w, h] = [w, h].map(usize::from);
        assert_eq!(tile.len(), w * h * size);
        let (inside, around): (Vec<_>, Vec<_>) = tile
            .chunks(size)
            .enumerate()
            .partition(|(at, _)| (border..w - border).contains(&(at % w)) && (border..h - border).contains(&(at / w)));
        assert!(around.iter().all(|(_, pixel)| pixel.iter().all(|value| *value == 0)), "there is something around it");
        let (w, h) = (w - 2 * border, h - 2 * border);
        let inked = inside.iter().enumerate().filter(|(_, (_, pixel))| pixel[size - 1] > 0).map(|(at, _)| at);
        let (columns, rows): (Vec<_>, Vec<_>) = inked.map(|at| (at % w, at / w)).unzip();
        let ends =
            |all: &[usize]| (all.iter().copied().min().unwrap_or(0), all.iter().max().map_or(0, |last| last + 1));
        let ((left, right), (top, bottom)) = (ends(&columns), ends(&rows));
        let pixels = inside.chunks(w).take(bottom).skip(top).flat_map(|row| &row[left..right]);
        let letter = Self {
            kind,
            left: i32::from(bearing_x) + left as i32,
            above: i32::from(bearing_y) - top as i32,
            w: right - left,
            h: bottom - top,
            pixels: pixels.flat_map(|(_, pixel)| pixel.to_vec()).collect(),
            spare: left.max(w - right).max(top).max(h - bottom),
        };
        if kind == AtlasKind::ColorRgba {
            let is_multiplied = |pixel: &[u8]| pixel[..3].iter().all(|color| *color <= pixel[3]);
            assert!(letter.pixels.chunks(4).all(is_multiplied), "colours are not multiplied with their alpha");
        }
        letter
    }

    fn row(&self, y: usize) -> &[u8] {
        &self.pixels[y * self.w..][..self.w]
    }

    /// How many pixels are covered, all in all.
    fn ink(&self) -> f32 {
        let size = self.pixels.len() / (self.w * self.h);
        self.pixels.chunks(size).map(|pixel| f32::from(pixel[size - 1]) / 255.0).sum()
    }

    /// How far right of the pen the left and the right edge of an upright stroke are, to a fraction of a pixel. There has to be nothing but that stroke
    /// at this height, as a part of the letter's.
    fn stroke(&self, height: f32) -> [f32; 2] {
        let row = self.row(((1.0 - height) * self.h as f32) as usize);
        let inked: Vec<usize> = (0..self.w).filter(|x| row[*x] > 0).collect();
        let (first, last) = (inked[0], inked[inked.len() - 1]);
        assert!(last > first && inked.len() == last - first + 1, "{row:?} is not one stroke");
        let covered = |x: usize| f32::from(row[x]) / 255.0;
        let left = self.left as f32;
        [left + (first + 1) as f32 - covered(first), left + last as f32 + covered(last)]
    }
}

/// Draws a letter. Nothing if the system can not.
pub type Draw<'d> = dyn FnMut(FontFace, &str, u16, f32) -> Option<Letter> + 'd;

fn must(draw: &mut Draw<'_>, face: FontFace, text: &str, size_px: u16, shift: f32) -> Letter {
    let letter = draw(face, text, size_px, shift).unwrap_or_else(|| panic!("there is no {text:?} in {face:?}"));
    let kind = if face == FontFace::Emoji { AtlasKind::ColorRgba } else { AtlasKind::MaskR8 };
    assert_eq!(letter.kind, kind, "{text:?}");
    assert!(letter.pixels.iter().any(|value| *value > 100), "there is nothing to see of {text:?} in {face:?}");
    letter
}

/// A letter's left, bottom, right and top edge, in 1/1000 of its size for JetBrains Mono and in 1/2048 for Inter.
const EDGES: [(FontFace, &str, [i32; 4]); 17] = [
    (FontFace::InterRegular, "H", [180, 0, 1342, 1490]),
    (FontFace::InterRegular, "g", [104, -442, 1098, 1132]),
    (FontFace::InterRegular, "1", [96, 0, 653, 1490]),
    (FontFace::InterRegularTnum, "1", [225, 0, 1146, 1490]),
    (FontFace::InterSemiBold, "H", [150, 0, 1377, 1490]),
    (FontFace::InterSemiBold, "1", [94, 0, 717, 1490]),
    (FontFace::InterSemiBoldTnum, "1", [193, 0, 1171, 1490]),
    (FontFace::MonoRegular, "H", [93, 0, 507, 730]),
    (FontFace::MonoRegular, "g", [88, -180, 507, 560]),
    (FontFace::InterRegular, "☐", [192, 0, 1682, 1490]),
    (FontFace::InterRegular, "☑", [192, 0, 1682, 1490]),
    (FontFace::InterRegular, "☒", [192, 0, 1682, 1490]),
    (FontFace::InterRegular, "✔", [222, 173, 1631, 1201]),
    (FontFace::InterSemiBold, "☑", [192, 0, 1682, 1490]),
    (FontFace::InterSemiBold, "✔", [207, 122, 1669, 1227]),
    (FontFace::MonoRegular, "☑", [0, 60, 600, 660]),
    (FontFace::MonoRegular, "✔", [37, 115, 564, 622]),
];

/// How much of the square of its size a letter covers.
const AREAS: [(FontFace, &str, f32); 12] = [
    (FontFace::InterRegular, "H", 0.1663),
    (FontFace::InterRegular, "o", 0.1211),
    // The two strokes of this one lie on top of each other.
    (FontFace::InterRegular, "t", 0.0808),
    (FontFace::InterRegular, "☑", 0.2414),
    (FontFace::InterRegular, "✔", 0.0739),
    (FontFace::InterRegularTnum, "1", 0.1122),
    (FontFace::InterSemiBold, "H", 0.2269),
    (FontFace::InterSemiBold, "o", 0.1613),
    (FontFace::InterSemiBold, "t", 0.1126),
    (FontFace::InterSemiBoldTnum, "1", 0.1528),
    (FontFace::MonoRegular, "H", 0.1506),
    (FontFace::MonoRegular, "o", 0.1190),
];

/// Calls a macro with the names of all checks.
#[macro_export]
macro_rules! with_all_checks {
    ($then:ident) => {
        $then! {
            letters_are_where_the_fonts_have_them
            all_of_ascii_is_there
            letters_cover_as_much_as_their_outlines
            a_shift_moves_a_letter_by_as_much
            boxes_to_tick_are_of_one_size
            an_accent_goes_onto_its_letter
            what_the_fonts_lack_is_text_from_the_system
            emoji_are_one_picture_each
            colors_are_in_the_right_order
            what_can_not_be_drawn_is_nothing
        }
    };
}

pub fn letters_are_where_the_fonts_have_them(draw: &mut Draw<'_>) {
    for (face, text, edges) in EDGES {
        let units = if face == FontFace::MonoRegular { 1000.0 } else { 2048.0 };
        for (size_px, shift) in [11, 13, 16, 32, 200].into_iter().flat_map(|size| SHIFTS.map(|shift| (size, shift))) {
            let letter = must(draw, face, text, size_px, shift);
            assert!(letter.spare <= spare(size_px), "{text:?} in {face:?} at {size_px} has {} around it", letter.spare);
            let [left, bottom, right, top] = edges.map(|edge| edge as f32 * f32::from(size_px) / units);
            // To the right and upwards, and the last two the other way round, so that all are rounded down.
            let wanted = [left + shift, bottom, -right - shift, -top];
            let found = [letter.left, letter.above - letter.h as i32, -letter.left - letter.w as i32, -letter.above];
            for (found, wanted) in found.into_iter().zip(wanted) {
                let near = (wanted - slack(size_px)).floor()..=(wanted + slack(size_px)).floor();
                assert!(
                    near.contains(&(found as f32)),
                    "{text:?} in {face:?} at {size_px} and {shift}: an edge is at {found} and not at {wanted}"
                );
            }
        }
    }
}

pub fn all_of_ascii_is_there(draw: &mut Draw<'_>) {
    for (face, size_px) in TEXT.into_iter().flat_map(|face| [(face, 12), (face, 30)]) {
        let mut seen: Vec<Letter> = vec![];
        for c in '!'..='~' {
            let letter = must(draw, face, c.encode_utf8(&mut [0; 4]), size_px, 0.0);
            assert!(!seen.contains(&letter), "{c:?} in {face:?} looks like another letter");
            seen.push(letter);
        }
        let grays = seen.iter().flat_map(|letter| &letter.pixels).filter(|value| !matches!(value, 0 | 255)).count();
        assert!(grays > 1_000, "edges are not smooth in {face:?}");
    }
}

/// If some gamma or contrast was applied, small letters would be fatter or thinner than they are.
pub fn letters_cover_as_much_as_their_outlines(draw: &mut Draw<'_>) {
    for (face, text, area) in AREAS {
        for (size_px, most) in [(14, MOST_OFF.0), (24, MOST_OFF.0), (100, MOST_OFF.1)] {
            let found = must(draw, face, text, size_px, 0.0).ink() / f32::from(size_px).powi(2);
            let off = found / area - 1.0;
            assert!(off.abs() < most, "{text:?} in {face:?} at {size_px} covers {:+.1}% too much", off * 100.0);
        }
    }
}

/// Checks that a letter is as much farther right as it should be, by a stroke of it at a height.
fn check_shift(draw: &mut Draw<'_>, face: FontFace, text: &str, size_px: u16, height: f32, slack: f32) {
    let at = SHIFTS.map(|shift| must(draw, face, text, size_px, shift));
    let [left, right] = at[0].stroke(height);
    for (letter, shift) in at.iter().zip(SHIFTS).skip(1) {
        assert_ne!(letter.pixels, at[0].pixels, "{text:?} in {face:?} at {size_px} is not shifted");
        let edges = letter.stroke(height);
        for (moved, from) in edges.into_iter().zip([left, right]) {
            assert!(
                (moved - from - shift).abs() < slack,
                "{text:?} in {face:?} at {size_px} is {} farther right and not {shift}",
                moved - from
            );
        }
    }
}

pub fn a_shift_moves_a_letter_by_as_much(draw: &mut Draw<'_>) {
    for (face, text) in [
        (FontFace::InterRegular, "I"),
        (FontFace::InterRegularTnum, "1"),
        (FontFace::InterSemiBold, "I"),
        (FontFace::InterSemiBoldTnum, "1"),
        (FontFace::MonoRegular, "1"),
    ] {
        for size_px in [14, 16, 18] {
            check_shift(draw, face, text, size_px, 0.4, SHIFT_OFF);
        }
    }
}

pub fn boxes_to_tick_are_of_one_size(draw: &mut Draw<'_>) {
    for (face, size_px) in TEXT.into_iter().flat_map(|face| [(face, 14), (face, 32)]) {
        let [empty, ticked, crossed] = ["☐", "☑", "☒"].map(|text| must(draw, face, text, size_px, 0.0));
        for other in [&ticked, &crossed] {
            let places = [other, &empty].map(|letter| (letter.left, letter.above, letter.w, letter.h));
            assert_eq!(places[0], places[1], "{face:?}");
            assert!(other.ink() > empty.ink() * 1.05);
        }
        assert_eq!(empty.row(empty.h / 2)[empty.w / 2], 0, "the box has something in it");
        assert_ne!(ticked.pixels, crossed.pixels);
        assert!(must(draw, face, "✔", size_px, 0.0).ink() < empty.ink());
    }
}

pub fn an_accent_goes_onto_its_letter(draw: &mut Draw<'_>) {
    for face in [FontFace::InterRegular, FontFace::InterSemiBold, FontFace::MonoRegular] {
        let [plain, accented] = ["x", "x\u{302}"].map(|text| must(draw, face, text, 32, 0.0));
        let higher = accented.above - plain.above;
        assert!((4..16).contains(&higher), "the accent is {higher} pixels high in {face:?}");
        assert!((accented.left - plain.left).abs() <= 1 && accented.w.abs_diff(plain.w) <= 2);
        // Below the accent there is the same letter as without it.
        let below = plain.h * 2 / 3;
        let ink = |letter: &Letter| {
            let rows = letter.h - below..letter.h;
            rows.flat_map(|y| letter.row(y)).map(|value| f32::from(*value)).sum::<f32>()
        };
        assert!((ink(&accented) / ink(&plain) - 1.0).abs() < 0.02, "it is another letter below in {face:?}");
    }
}

pub fn what_the_fonts_lack_is_text_from_the_system(draw: &mut Draw<'_>) {
    // None of these is in the three fonts, and systems have them.
    for (face, text) in TEXT.into_iter().flat_map(|face| ["ℝ", "Ж", "ā"].map(|text| (face, text))) {
        for size_px in [14, 32] {
            let letter = must(draw, face, text, size_px, 0.0);
            let size = usize::from(size_px);
            assert!((size / 3..size * 3 / 2).contains(&letter.h), "{text:?} in {face:?} is {} high", letter.h);
            assert!((letter.above - letter.h as i32).abs() <= 1 + i32::from(size_px) / 8, "{text:?} does not stand");
        }
    }
    // A stroke and a bar on top of it, which stand right on the baseline.
    for size_px in [18, 40] {
        let letter = must(draw, FontFace::InterRegular, "Г", size_px, 0.0);
        assert!((letter.above - letter.h as i32).abs() <= slack(size_px).ceil() as i32);
        let inked: Vec<usize> = (0..letter.h).filter(|y| letter.row(*y).iter().any(|value| *value > 100)).collect();
        let feet = letter.above - 1 - inked[inked.len() - 1] as i32;
        assert!(feet == 0 && inked[0] <= 1, "at {size_px} it stands {feet} above the baseline, or is cut off");
        check_shift(draw, FontFace::InterRegular, "Г", size_px, 0.4, 2.0 * SHIFT_OFF);
    }
}

pub fn emoji_are_one_picture_each(draw: &mut Draw<'_>) {
    let all = [
        "🚀",
        "❤\u{fe0f}",
        "❤",
        "1\u{fe0f}\u{20e3}",
        "👍🏽",
        "👩🏽\u{200d}💻",
        "👨\u{200d}👩\u{200d}👧\u{200d}👦",
        "🏳\u{fe0f}\u{200d}🌈",
        "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
        "🇨🇭",
    ];
    for (text, size_px) in all.into_iter().flat_map(|text| [32, 64, 128, 256].map(|size_px| (text, size_px))) {
        let letter = must(draw, FontFace::Emoji, text, size_px, 0.0);
        // No Windows has flags of countries. It has two letters for them, which are not as high as a picture.
        let is_letters = cfg!(windows) && text == "🇨🇭";
        // Two next to each other would be twice as wide as they are high.
        let (widest, lowest) = if is_letters { (2.0, 0.5) } else { (1.7, 0.6) };
        let (w, h, size) = (letter.w as f32, letter.h as f32, f32::from(size_px));
        assert!(w < h * widest && w < size * 1.6 && h > size * lowest, "{text:?} at {size_px} is {w} x {h}");
        // Newer families are gray.
        if !(is_letters || text.starts_with('👨')) {
            let colors = letter.pixels.chunks(4).filter(|pixel| pixel[..3].iter().max() > pixel[..3].iter().min());
            assert!(colors.count() > letter.w * letter.h / 20, "{text:?} at {size_px} has no colours");
        }
        // This flag is a rectangle on Windows. Its corners are so little round that no pixel is all clear if it is small, but none of them is full.
        let most = if cfg!(windows) && text.starts_with('🏳') { 254 } else { 0 };
        let clearest = letter.pixels.chunks(4).map(|pixel| pixel[3]).min();
        assert!(clearest <= Some(most), "{text:?} at {size_px} is on something: no alpha is below {clearest:?}");
    }
}

pub fn colors_are_in_the_right_order(draw: &mut Draw<'_>) {
    for (text, most, least) in [("🔴", 0, 2), ("🔵", 2, 0), ("🟢", 1, 2)] {
        let letter = must(draw, FontFace::Emoji, text, 64, 0.0);
        let sum = |at: usize| letter.pixels.iter().skip(at).step_by(4).map(|value| f32::from(*value)).sum::<f32>();
        assert!(sum(most) > sum(least) * 1.3, "{text} is {:?}", [0, 1, 2, 3].map(sum));
        assert!(sum(3) >= sum(most));
    }
}

pub fn what_can_not_be_drawn_is_nothing(draw: &mut Draw<'_>) {
    for face in TEXT {
        for text in ["", " ", "\u{a0}"] {
            assert_eq!(draw(face, text, 20, 0.0), None, "{text:?} in {face:?}");
        }
    }
    // Nobody has a letter for this, and boxes with numbers in them are none.
    if !cfg!(target_arch = "wasm32") {
        assert_eq!(draw(FontFace::InterRegular, "\u{10fffd}", 20, 0.0), None);
        assert_eq!(draw(FontFace::Emoji, "\u{10fffd}", 32, 0.0), None);
    }
}
