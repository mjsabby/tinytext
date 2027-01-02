//! Draws whole frames into pictures in memory, and looks at what is in them.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]

use tinytext_glyph::{
    Atlas, AtlasKind, AtlasSlot, BORDER, Drawn, Font, FontFace, GlyphBackend, GlyphQuad, IS_COLOR, Painter,
    RasterMetrics, Style,
};

const INTER: Style = Style { font: Font::InterRegular { tnum: false }, size: 16.0, color: 0xff00_00ff };
const COLUMNS: Style = Style { font: Font::InterRegular { tnum: true }, ..INTER };

/// Draws every letter as a box with a colour of its own.
struct Mock {
    side: usize,
    /// Text, and emoji.
    pictures: [Vec<u32>; 2],
    asked: Vec<(FontFace, String, u16)>,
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
            lacks: "",
            shape: (0.5, 0.75),
        }
    }

    fn asked_for(&mut self) -> Vec<String> {
        self.asked.drain(..).map(|(_, text, _)| text).collect()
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
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        self.asked.push((face, cluster.to_owned(), size_px));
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
        (Style { size: 17.0, ..INTER }, 1),
        // This is the same number of pixels.
        (Style { size: 17.3, ..INTER }, 0),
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
        } * 16.0
            / 2048.0;
        assert_eq!(quad.pos, [(10.0 + INTER.width(before) + kerned).round() + 1.0, 8.0], "after {before:?}");
        assert_eq!((quad.size, quad.uv_size, quad.color, quad.flags), ([8.0, 12.0], [8, 12], INTER.color, 0));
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
    // There is room for 9 letters of 10 by 14 pixels.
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
    // The emoji was in the other picture, and is there still.
    assert!(!mock.asked_for().contains(&"🚀".to_owned()));
    let letters = ["h", "i", "j", "k", "l", "m"].map(|letter| (FontFace::InterRegular, letter));
    check(&mut mock, &quads, &[&[(FontFace::Emoji, "🚀")][..], &letters].concat());

    // Now the emoji are too many, and the letters stay.
    let (_, quads) = frame(&mut atlas, &mut mock, |painter| painter.text("hi 🎉", &INTER, 0.0, 20.0));
    assert_eq!((mock.asked_for(), atlas.generation()), (vec!["🎉".to_owned(); 2], 2));
    check(&mut mock, &quads, &[(FontFace::InterRegular, "h"), (FontFace::InterRegular, "i"), (FontFace::Emoji, "🎉")]);
}

#[test]
fn what_never_fits_is_left_out_and_the_frame_ends() {
    let (mut atlas, mut mock) = (Atlas::<256>::new(48), Mock::new(48));
    let mut calls = 0;
    let text = "abcdefghijklmnopqrstuvwxyz";
    for generation in 1..4 {
        let (drawn, quads) = frame(&mut atlas, &mut mock, |painter| {
            calls += 1;
            painter.text(text, &INTER, 0.0, 20.0);
        });
        assert_eq!((calls, atlas.generation()), (2 * generation as i32, generation));
        assert!(drawn.quads > 0 && drawn.left_out > 0 && drawn.quads + drawn.left_out == 26);
        let letters: Vec<_> = (0..drawn.quads).map(|at| (FontFace::InterRegular, &text[at..=at])).collect();
        check(&mut mock, &quads, &letters);
    }
    // Once there are fewer, all is well again.
    assert_eq!(
        frame(&mut atlas, &mut mock, |painter| painter.text("xyz", &INTER, 0.0, 20.0)).0,
        Drawn { quads: 3, left_out: 0 }
    );
}

#[test]
fn too_many_letters_to_remember_are_no_trouble_either() {
    let (mut atlas, mut mock) = (Atlas::<8>::new(512), Mock::new(512));
    for text in ["abcdef", "ghijkl", "mnopqr"] {
        let (drawn, quads) = frame(&mut atlas, &mut mock, |painter| painter.text(text, &INTER, 0.0, 20.0));
        assert_eq!(drawn, Drawn { quads: 6, left_out: 0 });
        let letters: Vec<_> = (0..6).map(|at| (FontFace::InterRegular, &text[at..=at])).collect();
        check(&mut mock, &quads, &letters);
    }
    assert_eq!(frame(&mut atlas, &mut mock, |painter| painter.text("abcdefghij", &INTER, 0.0, 20.0)).0.left_out, 2);
    assert_eq!(
        frame(&mut Atlas::<0>::new(512), &mut mock, |painter| painter.text("ab", &INTER, 0.0, 20.0)).0.left_out,
        2
    );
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
        assert_eq!(frame(&mut atlas, &mut mock, |painter| painter.text("a", &large, 0.0, 20.0)).0, Drawn::default());
    }
    assert_eq!((mock.asked.len(), atlas.generation()), (1, 0));
}

#[test]
fn quads_there_is_no_room_for_are_counted() {
    let (mut atlas, mut mock, mut quads) = (Atlas::<256>::new(512), Mock::new(512), [GlyphQuad::default(); 3]);
    let drawn = atlas.frame(&mut mock, 2.0, &mut quads, |painter| painter.text("hello", &INTER, 1.0, 20.0));
    assert_eq!((drawn.quads, quads[0].size, quads[0].pos), (5, [16.0, 24.0], [3.0, 16.0]));
    assert!(mock.asked.iter().all(|asked| asked.2 == 32));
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
