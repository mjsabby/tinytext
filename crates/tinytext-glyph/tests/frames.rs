//! Draws whole frames into pictures in memory, and looks at what is in them.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

use tinytext_glyph::{
    Atlas, AtlasKind, AtlasSlot, BORDER, Drawn, Font, FontFace, GlyphBackend, GlyphQuad, IS_COLOR, Painter,
    RasterMetrics, Style, UNITS_PER_EM, clusters,
};

const INTER: Style = Style { font: Font::InterRegular { tnum: false }, size: 20.0, color: 0xff00_00ff };
const COLUMNS: Style = Style { font: Font::InterRegular { tnum: true }, ..INTER };

/// Draws every letter as a box with a colour of its own.
struct Mock {
    side: usize,
    /// Text, and emoji.
    pictures: [Vec<u32>; 2],
    asked: Vec<(FontFace, String, u16)>,
    /// Which pictures were emptied, and how many letters had been asked for by then.
    resets: Vec<(AtlasKind, usize)>,
    /// How far from a whole pixel each of those was asked for.
    shifts: Vec<f32>,
    /// What it can not draw.
    lacks: &'static str,
    /// How wide and high letters are, as parts of their size.
    shape: (f32, f32),
}

impl Mock {
    fn new(side: u16) -> Self {
        let side = usize::from(side);
        // Nothing is clear from the start, as after something else was there.
        Self {
            side,
            pictures: [vec![!0; side * side], vec![!0; side * side]],
            asked: vec![],
            resets: vec![],
            shifts: vec![],
            lacks: "",
            shape: (0.5, 0.75),
        }
    }

    fn asked_for(&mut self) -> Vec<String> {
        self.asked.drain(..).map(|(_, text, _)| text).collect()
    }

    /// Makes a picture larger, with what was in it in the corner.
    fn grow(&mut self, side: u16) {
        // Both are of one size here. It does no harm if one of them is larger than it has to be.
        let (old, new) = (self.side, usize::from(side).max(self.side));
        for kind in [AtlasKind::MaskR8, AtlasKind::ColorRgba] {
            let mut larger = vec![!0; new * new];
            for (from, to) in self.picture(kind).chunks(old).zip(larger.chunks_mut(new)) {
                to[..old].copy_from_slice(from);
            }
            *self.picture(kind) = larger;
        }
        self.side = new;
    }

    fn picture(&mut self, kind: AtlasKind) -> &mut Vec<u32> {
        &mut self.pictures[usize::from(kind == AtlasKind::ColorRgba)]
    }

    /// The pixels of a quad, and those around it that its edges may take something from.
    fn pixels(&mut self, quad: &GlyphQuad) -> (Vec<u32>, Vec<u32>) {
        let (side, kind) =
            (self.side, if quad.flags & IS_COLOR == 0 { AtlasKind::MaskR8 } else { AtlasKind::ColorRgba });
        let ([x, y], [w, h]) = (quad.uv_pos.map(usize::from), quad.uv_size.map(usize::from));
        let all = (y - 1..=y + h).flat_map(|row| (x - 1..=x + w).map(move |column| (column, row)));
        let (inside, around): (Vec<_>, Vec<_>) =
            all.partition(|(column, row)| (x..x + w).contains(column) && (y..y + h).contains(row));
        let picture = self.picture(kind);
        let read = |places: Vec<(usize, usize)>| places.into_iter().map(|(x, y)| picture[y * side + x]).collect();
        (read(inside), read(around))
    }
}

/// The same number for the same letter in the same face.
fn paint(face: FontFace, text: &str) -> u32 {
    text.bytes().fold(face as u32 + 1, |all, byte| all.wrapping_mul(31).wrapping_add(byte.into())) | 1
}

impl GlyphBackend for Mock {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        self.asked.push((face, cluster.to_owned(), size_px));
        self.shifts.push(shift);
        if self.lacks.contains(cluster) {
            return None;
        }
        let (kind, shape) = match face {
            FontFace::Emoji => (AtlasKind::ColorRgba, (1.0, 1.0)),
            _ => (AtlasKind::MaskR8, self.shape),
        };
        let [w, h] = [shape.0, shape.1].map(|part| (f32::from(size_px) * part) as u16);
        let slot = alloc(kind, w, h)?;
        let (side, paint) = (self.side, paint(face, cluster));
        for (y, x) in (0..slot.h).flat_map(|y| (0..slot.w).map(move |x| (y, x))) {
            let is_inside = (BORDER..BORDER + w).contains(&x) && (BORDER..BORDER + h).contains(&y);
            let at = usize::from(slot.y + y) * side + usize::from(slot.x + x);
            self.picture(kind)[at] = if is_inside { paint } else { 0 };
        }
        Some(RasterMetrics { slot, bearing_x: 1, bearing_y: h as i16 })
    }

    fn on_atlas_reset(&mut self, kind: AtlasKind) {
        self.resets.push((kind, self.asked.len()));
    }
}

fn frame<const N: usize>(
    atlas: &mut Atlas<N>,
    mock: &mut Mock,
    draw: impl FnMut(&mut Painter<'_, N>),
) -> (Drawn, Vec<GlyphQuad>) {
    let mut quads = vec![GlyphQuad::default(); 1_000];
    let drawn = atlas.frame(mock, 1.0, &mut quads, draw);
    quads.truncate(drawn.quads);
    (drawn, quads)
}

/// Checks that each quad shows its letter with nothing around it.
fn check(mock: &mut Mock, quads: &[GlyphQuad], letters: &[(FontFace, &str)]) {
    assert_eq!(quads.len(), letters.len());
    for (quad, (face, text)) in quads.iter().zip(letters) {
        let (inside, around) = mock.pixels(quad);
        assert!(!inside.is_empty() && inside.iter().all(|pixel| *pixel == paint(*face, text)), "{text} is not there");
        assert!(around.iter().all(|pixel| *pixel == 0), "there is something next to {text}");
    }
}

#[test]
fn a_letter_is_drawn_once_for_each_size_and_face() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
    let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text("abba e\u{301}é", &INTER, 0.0, 20.0));
    assert_eq!((quads.len(), mock.asked_for()), (6, ["a", "b", "é"].map(String::from).to_vec()));
    assert_eq!((quads[0].uv_pos, quads[1].uv_pos), (quads[3].uv_pos, quads[2].uv_pos));

    frame(&mut atlas, &mut mock, |painter| painter.text("ab é", &INTER, 50.0, 90.0));
    assert!(mock.asked.is_empty());
    for (style, wanted) in [
        (Style { size: 21.0, ..INTER }, 1),
        // This is the same number of pixels.
        (Style { size: 21.3, ..INTER }, 0),
        (Style { font: Font::InterSemiBold { tnum: false }, ..INTER }, 1),
        // This looks the same in columns.
        (COLUMNS, 0),
    ] {
        frame(&mut atlas, &mut mock, |painter| painter.text("a", &style, 0.0, 20.0));
        assert_eq!(mock.asked_for().len(), wanted, "{style:?}");
    }
    // A figure does not.
    frame(&mut atlas, &mut mock, |painter| painter.text("1", &INTER, 0.0, 20.0));
    frame(&mut atlas, &mut mock, |painter| painter.text("1", &COLUMNS, 0.0, 20.0));
    assert_eq!(
        mock.asked.iter().map(|asked| asked.0).collect::<Vec<_>>(),
        [FontFace::InterRegular, FontFace::InterRegularTnum]
    );
    assert_eq!(atlas.generation(), 0);
}

#[test]
fn letters_are_where_they_were_measured() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
    let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text("AV To", &INTER, 10.0, 20.0));
    for (quad, before) in quads.iter().zip(["", "A", "AV ", "AV T"]) {
        // What is kerned with the next letter is closer to that.
        let kerned = match before {
            "A" => -140.0,
            "AV T" => -160.0,
            _ => 0.0,
        } * 20.0
            / 2048.0;
        assert_eq!(quad.pos, [(10.0 + INTER.width(before) + kerned).round() + 1.0, 5.0], "after {before:?}");
        assert_eq!((quad.size, quad.uv_size, quad.color, quad.flags), ([10.0, 15.0], [10, 15], INTER.color, 0));
    }
    // Numbers below each other end at the same place.
    let ends = ["1,111.11", "8,888.88"].map(|number| {
        let x = 100.0 - COLUMNS.width(number);
        frame(&mut atlas, &mut mock, |painter| painter.text(number, &COLUMNS, x, 20.0)).1.last().unwrap().pos[0]
    });
    assert_eq!(ends[0], ends[1]);
}

#[test]
fn a_layout_is_drawn_piece_by_piece() {
    use core::ops::ControlFlow;
    use tinytext_layout::{Align, Extent, MeasureWith, Piece, Run, Text};

    let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
    let green = Style { color: 0xff00_ff00, ..COLUMNS };
    let runs = [Run { before: 4.0, ..Run::new(5..11, green) }];
    let measure = MeasureWith::new(
        |text: &str, style: &Style| style.width(text),
        |style: &Style| Extent::of_font(style.ascent(), style.descent(), 24.0),
    );
    let text = Text { runs: &runs, ..Text::new("AAPL +1.46% rises 🚀 well\u{ad}known", &INTER, &measure) };
    let draw = |painter: &mut Painter<'_, 256>, piece: &Piece| {
        painter.text(piece.text(text.text), text.style_of(piece), 7.0 + piece.x, 9.0 + piece.baseline);
    };
    // The second line has room for `well-`, and not for more.
    let room = Some(INTER.width("rises 🚀 well-") + 14.0);
    let layout = text.lay_out(room, Align::Start);
    assert!(layout.lines.len() > 1 && layout.pieces.iter().any(|piece| piece.is_hyphen));
    let (_, kept) = frame(&mut atlas, &mut mock, |painter| {
        layout.pieces.iter().for_each(|piece| draw(painter, piece));
    });
    let (_, streamed) = frame(&mut atlas, &mut mock, |painter| {
        let _ = text.lay_out_with(room, Align::Start, |_, pieces| {
            pieces.for_each(|piece| draw(painter, &piece));
            ControlFlow::<()>::Continue(())
        });
    });
    assert_eq!(kept, streamed);
    assert_eq!(kept.len(), 4 + 6 + 5 + 1 + 9 + 1);
    assert!(kept[4..10].iter().all(|quad| quad.color == green.color));
    let first = &layout.pieces[1];
    assert_eq!(kept[4].pos[0], (first.x + 7.0).round() + 1.0);
}

#[test]
fn emoji_fit_into_their_room() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
    for size in [14.0, 16.0, 20.0, 33.0, 300.0] {
        let style = Style { size, ..INTER };
        let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text("🚀", &style, 0.0, 400.0));
        let [w, h] = quads[0].size;
        assert!((w - size).abs() < 0.01 && w == h, "{size}: {w} x {h}");
        assert_eq!(quads[0].pos, [(style.width("🚀") - w) / 2.0, 400.0 - size].map(|at| (at + 0.001).round()));
        assert_eq!(quads[0].flags, IS_COLOR);
    }
    assert_eq!(mock.asked.iter().map(|asked| asked.2).collect::<Vec<_>>(), [32, 64, 256]);
}

#[test]
fn large_text_is_stretched() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
    let (_, quads) =
        frame(&mut atlas, &mut mock, |painter| painter.text("a", &Style { size: 512.0, ..INTER }, 0.0, 400.0));
    assert_eq!((quads[0].size, quads[0].uv_size), ([256.0, 384.0], [128, 192]));
    assert_eq!(quads[0].pos, [2.0, 16.0]);
}

#[test]
fn a_full_picture_is_emptied_and_the_frame_begun_anew() {
    // There is room for 8 letters of 12 by 17 pixels.
    let (mut atlas, mut mock) = (Atlas::<256>::new(48), Mock::new(48));
    frame(&mut atlas, &mut mock, |painter| painter.text("🚀", &INTER, 0.0, 20.0));
    frame(&mut atlas, &mut mock, |painter| painter.text("abcdefgh", &INTER, 0.0, 20.0));
    mock.asked.clear();

    let mut calls = 0;
    let (drawn, quads) = frame(&mut atlas, &mut mock, |painter| {
        calls += 1;
        painter.text("🚀 hijklm", &INTER, 0.0, 20.0);
    });
    assert_eq!((calls, drawn.left_out, atlas.generation()), (2, 0, 1));
    // It was told between the two, and only of the one picture. `h` was there already, and all six were drawn after that.
    assert_eq!((mock.resets.split_off(0), mock.asked.len()), (vec![(AtlasKind::MaskR8, 5)], 5 + 6));
    // The emoji was in the other picture, and is there still.
    assert!(!mock.asked_for().contains(&"🚀".to_owned()));
    let letters = ["h", "i", "j", "k", "l", "m"].map(|letter| (FontFace::InterRegular, letter));
    check(&mut mock, &quads, &[&[(FontFace::Emoji, "🚀")][..], &letters].concat());

    // Now the emoji are too many, and the letters stay.
    let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text("hi 🎉", &INTER, 0.0, 20.0));
    assert_eq!((mock.asked_for(), atlas.generation()), (vec!["🎉".to_owned(); 2], 2));
    assert_eq!(mock.resets, [(AtlasKind::ColorRgba, 1)]);
    check(&mut mock, &quads, &[(FontFace::InterRegular, "h"), (FontFace::InterRegular, "i"), (FontFace::Emoji, "🎉")]);
}

#[test]
fn what_never_fits_is_left_out_and_nothing_is_drawn_again_for_it() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(48), Mock::new(48));
    let text = "abcdefghijklmnopqrstuvwxyz";
    for asked in [26, 0, 0] {
        let mut calls = 0;
        let (drawn, quads) = frame(&mut atlas, &mut mock, |painter| {
            calls += 1;
            painter.text(text, &INTER, 0.0, 20.0);
        });
        assert_eq!((drawn, calls), (Drawn { quads: 8, left_out: 18 }, 1));
        assert_eq!((mock.asked_for().len(), atlas.generation()), (asked, 0));
        let letters: Vec<_> = (0..8).map(|at| (FontFace::InterRegular, &text[at..=at])).collect();
        check(&mut mock, &quads, &letters);
    }
    // Something else is seen now.
    let (drawn, quads) = frame(&mut atlas, &mut mock, |painter| painter.text("xyz", &INTER, 0.0, 20.0));
    assert_eq!((drawn, atlas.generation()), (Drawn { quads: 3, left_out: 0 }, 1));
    check(&mut mock, &quads, &["x", "y", "z"].map(|letter| (FontFace::InterRegular, letter)));
}

#[test]
fn a_picture_grows_and_all_letters_stay_where_they_are() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(48), Mock::new(48));
    let text = "abcdefghijklmnopqrstuvwxyz";
    let draw = |painter: &mut Painter<'_, 256>| painter.text(text, &INTER, 0.0, 20.0);
    let (mut drawn, before) = frame(&mut atlas, &mut mock, draw);
    let mut quads = before.clone();
    mock.asked.clear();
    let mut sides = vec![];
    while let Some((kind, side)) = atlas.too_small(100) {
        mock.grow(side);
        atlas.grow(kind, side);
        sides.push((kind, side, atlas.side(kind)));
        (drawn, quads) = frame(&mut atlas, &mut mock, draw);
    }
    // There would have been no room for two more at 96, so it was as large as it may be before all was well.
    assert_eq!(sides, [(AtlasKind::MaskR8, 96, 96)]);
    assert_eq!(
        (drawn, atlas.generation(), atlas.side(AtlasKind::ColorRgba)),
        (Drawn { quads: 26, left_out: 0 }, 0, 48)
    );
    assert_eq!(quads[..8], before);
    assert_eq!(mock.asked_for(), text[8..].chars().map(String::from).collect::<Vec<_>>());
    check(&mut mock, &quads, &(0..26).map(|at| (FontFace::InterRegular, &text[at..=at])).collect::<Vec<_>>());

    // It is no larger than that, and nothing more comes of it.
    let many: String = ('a'..='z').chain('A'..='Z').collect();
    for _ in 0..3 {
        frame(&mut atlas, &mut mock, |painter| painter.text(&many, &INTER, 0.0, 20.0));
    }
    assert_eq!((atlas.too_small(200), atlas.too_small(96)), (Some((AtlasKind::MaskR8, 192)), None));
    // What is larger than a whole picture needs a larger one as well, and empties none.
    let large = Style { size: 200.0, ..INTER };
    let mut atlas = Atlas::<256>::new(64);
    let mut mock = Mock::new(64);
    frame(&mut atlas, &mut mock, |painter| painter.text("abc", &INTER, 0.0, 20.0));
    for side in [128, 256] {
        let (drawn, _) = frame(&mut atlas, &mut mock, |painter| painter.text("a", &large, 0.0, 200.0));
        assert_eq!((drawn.left_out, atlas.generation()), (1, 0));
        assert_eq!(atlas.too_small(4096), Some((AtlasKind::MaskR8, side)));
        mock.grow(side);
        atlas.grow(AtlasKind::MaskR8, side);
    }
    assert_eq!(frame(&mut atlas, &mut mock, |painter| painter.text("a", &large, 0.0, 200.0)).0.quads, 1);
}

/// A letter of its own for each number.
fn letter(number: usize) -> char {
    char::from_u32(0x4e00 + number as u32).unwrap_or_default()
}

#[test]
fn more_is_seen_than_fits_and_scrolling_costs_little() {
    // There is room for 84 letters, and 100 are seen, of which one is another in each frame.
    let (mut atlas, mut mock) = (Atlas::<1024>::new(150), Mock::new(150));
    let mut fewest = usize::MAX;
    for first in 0..600 {
        let text: String = (first..first + 100).map(letter).collect();
        let (drawn, _) = frame(&mut atlas, &mut mock, |painter| painter.text(&text, &INTER, 0.0, 20.0));
        fewest = fewest.min(drawn.quads);
    }
    // If a letter was all that it took to empty the picture, it would be 60,000.
    let (asked, emptied) = (mock.asked.len(), atlas.generation());
    assert!(asked < 600 * 8 && emptied < 30, "{asked} letters were drawn, and the picture emptied {emptied} times");
    assert!(fewest >= 60, "only {fewest} letters were there");
}

/// Draws whatever it may be as often as it says, and checks that drawing the same again costs nothing. Says how often there was something left out
/// because of the pictures, and how often because of what can be remembered.
fn check_what_stays_the_same<const N: usize>(times: usize) -> [usize; 2] {
    let (mut dice, mut left_out) = (5_u64, [0, 0]);
    let mut roll = |below: usize| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        (dice % below as u64) as usize
    };
    for side in [40, 100, 180, 400] {
        let (mut atlas, mut mock) = (Atlas::<N>::new(side), Mock::new(side));
        for _ in 0..150 {
            let (from, letters, size) = (roll(900), 1 + roll(260), [12.0, 20.0, 31.0][roll(3)]);
            let text: String = (0..letters).map(|_| letter(from + roll(letters))).chain(['🚀', 'é', 'a']).collect();
            let (style, calls) = (Style { size, ..INTER }, std::cell::Cell::new(0));
            let draw = |painter: &mut Painter<'_, N>| {
                calls.set(calls.get() + 1);
                painter.text(&text, &style, 3.3, 20.0);
            };
            let mut before = frame(&mut atlas, &mut mock, draw);
            for _ in 1..times {
                before = frame(&mut atlas, &mut mock, draw);
            }
            let (left, generation) = (before.0.left_out, atlas.generation());
            mock.asked.clear();
            calls.set(0);
            assert_eq!(frame(&mut atlas, &mut mock, draw), before);
            assert_eq!((calls.get(), mock.asked.len(), atlas.generation()), (1, 0, generation));
            left_out[usize::from(atlas.too_small(u16::MAX).is_none())] += usize::from(left > 0);
        }
    }
    left_out
}

/// Whatever is on the screen, and however little fits.
#[test]
fn a_frame_that_stays_the_same_is_drawn_from_what_is_there() {
    let [small, crowded] = check_what_stays_the_same::<2048>(1);
    assert!(small > 100 && crowded == 0, "{small} and {crowded}");
    // If all there is is too small, it takes one more frame.
    let [small, crowded] = check_what_stays_the_same::<128>(2);
    assert!(small > 100 && crowded > 50, "{small} and {crowded}");
}

#[test]
fn a_crowded_memory_empties_no_picture() {
    // There is room for hundreds of letters in the picture, and for 64 in what is remembered.
    let (mut atlas, mut mock) = (Atlas::<64>::new(1024), Mock::new(1024));
    for first in (0..1_500).step_by(5) {
        let text: String = (first..first + 32).map(letter).collect();
        let (drawn, quads) = frame(&mut atlas, &mut mock, |painter| painter.text(&text, &INTER, 0.0, 20.0));
        assert_eq!(drawn, Drawn { quads: 32, left_out: 0 });
        let letters: Vec<_> =
            text.char_indices().map(|(at, c)| (FontFace::InterRegular, &text[at..at + c.len_utf8()])).collect();
        check(&mut mock, &quads, &letters);
    }
    assert_eq!(atlas.generation(), 0);
    // Each was drawn once, as all that is still seen is remembered.
    assert_eq!(mock.asked.len(), 1_495 + 32);

    // More than that at a time is too much, and a larger picture does not help.
    let (mut atlas, mut mock) = (Atlas::<8>::new(512), Mock::new(512));
    for text in ["abcdef", "ghijkl", "mnopqr"] {
        let (drawn, quads) = frame(&mut atlas, &mut mock, |painter| painter.text(text, &INTER, 0.0, 20.0));
        assert_eq!(drawn, Drawn { quads: 6, left_out: 0 });
        let letters: Vec<_> = (0..6).map(|at| (FontFace::InterRegular, &text[at..=at])).collect();
        check(&mut mock, &quads, &letters);
    }
    for _ in 0..3 {
        let (drawn, _) = frame(&mut atlas, &mut mock, |painter| painter.text("abcdefghij", &INTER, 0.0, 20.0));
        assert_eq!((drawn.left_out, atlas.too_small(4096)), (2, None));
    }
    assert_eq!(
        frame(&mut Atlas::<0>::new(512), &mut mock, |painter| painter.text("ab", &INTER, 0.0, 20.0)).0.left_out,
        2
    );
}

#[test]
fn what_no_font_has_is_kept_apart() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
    let text = "ℝℂ漢字Ж\u{e000}\u{e001}x\u{301}x\u{302}";
    for asked in [9, 0] {
        let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text(text, &INTER, 0.0, 20.0));
        let letters = ["ℝ", "ℂ", "漢", "字", "Ж", "\u{e000}", "\u{e001}", "x\u{301}", "x\u{302}"];
        check(&mut mock, &quads, &letters.map(|letter| (FontFace::InterRegular, letter)));
        assert_eq!(mock.asked_for().len(), asked);
    }
}

#[test]
fn small_letters_are_drawn_between_pixels() {
    // Each of them once, so that they are asked for in the order of the quads.
    let text = "The quickbrownfxjmpsvlazydg";
    for (size, farthest) in [(9.0, 0.126), (11.0, 0.126), (13.3, 0.126), (18.4, 0.126), (19.0, 0.501)] {
        for x in [0.0, 7.1, -30.6] {
            let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
            let style = Style { size, ..INTER };
            let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text(text, &style, x, 20.0));
            let pens = clusters(text, style.font).scan(0, |pen, cluster| {
                *pen += cluster.advance;
                Some((cluster.is_blank, x + (*pen - cluster.advance) as f32 * size / UNITS_PER_EM))
            });
            let pens: Vec<f32> = pens.filter(|pen| !pen.0).map(|pen| pen.1).collect();
            assert_eq!((quads.len(), mock.shifts.len()), (pens.len(), pens.len()));
            for ((quad, shift), pen) in quads.iter().zip(&mock.shifts).zip(pens) {
                assert!((quad.pos[0] - 1.0 + shift - pen).abs() < farthest, "{size}: {quad:?} and {shift} for {pen}");
                assert_eq!(quad.pos, quad.pos.map(f32::round));
            }
            assert_eq!(size > 18.5, mock.shifts.iter().all(|shift| *shift == 0.0));
        }
    }
    // Boxes touch each other, and emoji are stretched as it is.
    let (mut atlas, mut mock) = (Atlas::<256>::new(512), Mock::new(512));
    let code = Style { font: Font::MonoRegular, size: 13.0, ..INTER };
    frame(&mut atlas, &mut mock, |painter| painter.text("┌──┬▃█🚀─┐", &code, 0.3, 20.0));
    assert!(mock.shifts.iter().all(|shift| *shift == 0.0) && mock.asked.len() == 7);
    // There are four of each at most.
    mock.asked.clear();
    frame(&mut atlas, &mut mock, |painter| painter.text(&"n".repeat(500), &Style { size: 11.0, ..INTER }, 0.0, 20.0));
    assert_eq!(mock.asked.len(), 4);
}

#[test]
fn letters_are_where_their_clusters_are_however_long_a_line_is() {
    const PARTS: [&str; 10] = ["a", "AWAY", "To 7", "1,234.5", " ", "“", "é", "o\u{301}", "→", "\t"];
    let (mut atlas, mut mock, mut at) = (Atlas::<1024>::new(1024), Mock::new(1024), 0_usize);
    for count in 0..120 {
        let text: String = (0..count)
            .map(|_| {
                at = (at * 5 + 3) % 8_192;
                PARTS[at / 7 % PARTS.len()]
            })
            .collect();
        for font in [INTER.font, COLUMNS.font, Font::MonoRegular] {
            // Letters as large as this begin at whole pixels.
            let style = Style { font, size: 20.0, ..INTER };
            let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text(&text, &style, 0.3, 20.0));
            let mut units = 0;
            let mut pens = Vec::new();
            for cluster in clusters(&text, font) {
                if !cluster.is_blank {
                    pens.push((0.3 + units as f32 * (20.0 / UNITS_PER_EM)).round());
                }
                units += cluster.advance;
            }
            assert_eq!(quads.iter().map(|quad| quad.pos[0] - 1.0).collect::<Vec<_>>(), pens, "{text:?} {font:?}");
        }
    }
}

#[test]
fn long_lines_end_where_they_were_measured() {
    let (mut atlas, mut mock) = (Atlas::<1024>::new(512), Mock::new(512));
    let text = "AAPL 1,111.11 Type, AWAY “To” fi café 7,904.84% ".repeat(20);
    for (size, scale) in [(11.0, 1.0), (12.5, 1.0), (14.0, 1.5), (16.0, 2.0)] {
        for font in [INTER.font, COLUMNS.font, Font::MonoRegular] {
            let (style, mut quads) = (Style { font, size, ..INTER }, vec![GlyphQuad::default(); 2_000]);
            mock.shifts.clear();
            let drawn = atlas.frame(&mut mock, scale, &mut quads, |painter| painter.text(&text, &style, 5.0, 20.0));
            // The last one is a `%`, and then there is a space.
            let wanted = (5.0 + style.width(&text) - style.width("% ")) * scale;
            let last = quads[drawn.quads - 1].pos[0] - 1.0;
            assert!((last - wanted).abs() < 1.0, "{size} x {scale}: {last} and not {wanted}");
        }
    }
}

#[test]
fn what_cannot_be_drawn_is_asked_for_once() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(64), Mock::new(64));
    mock.lacks = "漢";
    for asked in [1, 0] {
        let (drawn, _) = frame(&mut atlas, &mut mock, |painter| painter.text("漢", &INTER, 0.0, 20.0));
        assert_eq!((drawn, mock.asked_for().len()), (Drawn::default(), asked));
    }
    // A font has been loaded.
    (mock.lacks, mock.asked) = ("", vec![]);
    atlas.forget_missing();
    assert_eq!(frame(&mut atlas, &mut mock, |painter| painter.text("漢", &INTER, 0.0, 20.0)).0.quads, 1);

    // What is larger than a picture empties none.
    let large = Style { size: 200.0, ..INTER };
    mock.asked.clear();
    for _ in 0..3 {
        let (drawn, _) = frame(&mut atlas, &mut mock, |painter| painter.text("a", &large, 0.0, 20.0));
        assert_eq!(drawn, Drawn { quads: 0, left_out: 1 });
    }
    assert_eq!((mock.asked.len(), atlas.generation()), (1, 0));
}

#[test]
fn quads_there_is_no_room_for_are_counted() {
    let (mut atlas, mut mock, mut quads) = (Atlas::<256>::new(512), Mock::new(512), [GlyphQuad::default(); 3]);
    let drawn = atlas.frame(&mut mock, 2.0, &mut quads, |painter| painter.text("hello", &INTER, 1.0, 20.0));
    assert_eq!((drawn.quads, quads[0].size, quads[0].pos), (5, [20.0, 30.0], [3.0, 10.0]));
    assert!(mock.asked.iter().all(|asked| asked.2 == 40));
}

#[test]
fn a_quad_is_laid_out_as_the_gpu_reads_it() {
    let quad =
        GlyphQuad { pos: [1.0, 2.0], size: [3.0, 4.0], uv_pos: [5, 6], uv_size: [7, 8], color: 0x0d0c_0b0a, flags: 1 };
    let (floats, rest) =
        ([1.0_f32, 2.0, 3.0, 4.0].map(f32::to_le_bytes).concat(), [5, 0, 6, 0, 7, 0, 8, 0, 10, 11, 12, 13, 1, 0, 0, 0]);
    assert_eq!(quad.to_bytes()[..], [&floats[..], &rest].concat());
    assert_eq!(core::mem::offset_of!(GlyphQuad, uv_pos), 16);
    assert_eq!(core::mem::offset_of!(GlyphQuad, color), 24);
}
