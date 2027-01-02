//! Draws real letters with the system, one by one and for an atlas, and looks at their pixels.
#![cfg(any(windows, target_os = "linux", target_os = "macos"))]
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod checks;

use checks::Letter;
use tinytext_glyph::{
    Atlas, AtlasKind, AtlasSlot, BORDER, Drawn, Font, FontFace, GlyphBackend, GlyphQuad, IS_COLOR, Painter, Style,
    clusters,
};
use tinytext_os::{FontBlobs, PlatformBackend};

const FONTS: FontBlobs<'_> =
    FontBlobs { inter: checks::INTER, inter_tnum: checks::INTER_TNUM, jetbrains_mono: checks::JETBRAINS_MONO };
const INTER: Style = Style { font: Font::InterRegular { tnum: false }, size: 20.0, color: 0xffff_ffff };
const KINDS: [AtlasKind; 2] = [AtlasKind::MaskR8, AtlasKind::ColorRgba];

fn backend() -> PlatformBackend {
    PlatformBackend::new(&FONTS).unwrap()
}

/// Draws a letter that is the only one in its picture.
fn draw(backend: &mut PlatformBackend, face: FontFace, text: &str, size_px: u16, shift: f32) -> Option<Letter> {
    let mut asked = 0;
    let found = backend.rasterize_into_atlas(face, text, size_px, shift, &mut |kind, w, h| {
        asked += 1;
        Some(AtlasSlot { kind, x: 7, y: 9, w: w + 2 * BORDER, h: h + 2 * BORDER })
    });
    let uploads: Vec<_> = backend.drain_uploads().collect();
    let Some(found) = found else {
        assert!(asked == 0 && uploads.is_empty(), "there was room for {text:?}, and nothing came of it");
        return None;
    };
    assert_eq!((asked, uploads.len(), uploads[0].slot), (1, 1, found.slot));
    let slot = found.slot;
    assert_eq!(uploads[0].bytes_per_row() as usize * usize::from(slot.h), uploads[0].pixels.len());
    Some(Letter::new(slot.kind, [found.bearing_x, found.bearing_y], [slot.w, slot.h], uploads[0].pixels))
}

macro_rules! tests {
    ($($name:ident)*) => {
        $(
            #[test]
            fn $name() {
                let mut backend = backend();
                checks::$name(&mut |face, text, size_px, shift| draw(&mut backend, face, text, size_px, shift));
            }
        )*
    };
}
with_all_checks!(tests);

/// The two textures of an app.
struct Textures([(usize, Vec<u8>); 2]);

impl Textures {
    fn new(side: u16) -> Self {
        // Nothing is clear from the start.
        let side = usize::from(side);
        Self([(side, vec![0xee; side * side]), (side, vec![0xee; side * side * 4])])
    }

    fn write(&mut self, backend: &mut PlatformBackend) -> Vec<AtlasSlot> {
        let mut slots = vec![];
        for tile in backend.drain_uploads() {
            let (slot, row) = (tile.slot, tile.bytes_per_row() as usize);
            let (side, texture) = &mut self.0[slot.kind as usize];
            let size = row / usize::from(slot.w);
            assert!(usize::from(slot.x + slot.w) <= *side && usize::from(slot.y + slot.h) <= *side);
            for (y, from) in tile.pixels.chunks(row).enumerate() {
                let at = ((usize::from(slot.y) + y) * *side + usize::from(slot.x)) * size;
                texture[at..][..row].copy_from_slice(from);
            }
            slots.push(slot);
        }
        slots
    }

    /// Makes one larger, with what was in it in the corner.
    fn grow(&mut self, kind: AtlasKind, side: u16) {
        let (old, texture) = &mut self.0[kind as usize];
        let (size, side) = (texture.len() / (*old * *old), usize::from(side));
        let mut larger = vec![0xee; side * side * size];
        for (from, to) in texture.chunks(*old * size).zip(larger.chunks_mut(side * size)) {
            to[..from.len()].copy_from_slice(from);
        }
        (*old, *texture) = (side, larger);
    }

    /// What is seen of a quad, and around it.
    fn read(&self, quad: &GlyphQuad) -> Vec<u8> {
        let (side, texture) = &self.0[(quad.flags & IS_COLOR) as usize];
        let (size, border) = (texture.len() / (side * side), usize::from(BORDER));
        let [x, y] = quad.uv_pos.map(|at| usize::from(at) - border);
        let [w, h] = quad.uv_size.map(|at| usize::from(at) + 2 * border);
        (y..y + h).flat_map(|y| texture[(y * side + x) * size..][..w * size].to_vec()).collect()
    }
}

fn frame<const N: usize>(
    atlas: &mut Atlas<N>,
    backend: &mut PlatformBackend,
    draw: impl FnMut(&mut Painter<'_, N>),
) -> (Drawn, Vec<GlyphQuad>) {
    let mut quads = vec![GlyphQuad::default(); 2_000];
    let drawn = atlas.frame(backend, 1.0, &mut quads, draw);
    quads.truncate(drawn.quads);
    (drawn, quads)
}

/// Checks that the textures show a text as it is if it is drawn on its own.
fn check(textures: &Textures, quads: &[GlyphQuad], text: &str, style: &Style) {
    let letters: Vec<_> = clusters(text, style.font).filter(|cluster| !cluster.is_blank).collect();
    assert_eq!(letters.len(), quads.len());
    let (mut alone, mut clean) = (backend(), Textures::new(1024));
    let (_, wanted) = frame(&mut Atlas::<1024>::new(1024), &mut alone, |painter| painter.text(text, style, 0.3, 40.0));
    clean.write(&mut alone);
    for ((quad, wanted), letter) in quads.iter().zip(&wanted).zip(letters) {
        assert_eq!((quad.pos, quad.size), (wanted.pos, wanted.size), "{}", letter.text);
        assert!(textures.read(quad) == clean.read(wanted), "{:?} is not what it should be", letter.text);
    }
}

#[test]
fn what_was_drawn_before_a_reset_is_never_written() {
    for side in [96, 128, 200] {
        let (mut atlas, mut backend, mut textures) = (Atlas::<1024>::new(side), backend(), Textures::new(side));
        let mut resets = [0, 0];
        for first in 0..150_u32 {
            // Most of each text is new, so that the pictures are full over and over, in the middle of a frame too.
            let letters = (0..18).filter_map(|at| char::from_u32(0x41 + (first * 7 + at) % 57));
            let emoji = (0..2).filter_map(|at| char::from_u32(0x1f600 + (first + at) % 50));
            let text: String = letters.chain(emoji).filter(|c| !c.is_whitespace()).collect();
            let before = KINDS.map(|kind| atlas.side(kind));
            let generation = atlas.generation();
            let (drawn, quads) = frame(&mut atlas, &mut backend, |painter| painter.text(&text, &INTER, 0.3, 40.0));
            let slots = textures.write(&mut backend);
            assert_eq!((drawn.left_out, before), (0, KINDS.map(|kind| atlas.side(kind))));
            resets[0] += usize::from(atlas.generation() != generation);
            resets[1] += slots.len();
            // If anything was left from before a reset, something would be on top of it.
            for (at, a) in slots.iter().enumerate() {
                let is_apart = |b: &AtlasSlot| {
                    a.kind != b.kind || a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
                };
                assert!(slots[..at].iter().all(is_apart), "{a:?} is on top of something at {side}");
            }
            check(&textures, &quads, &text, &INTER);
        }
        assert!(resets[0] > 4 && resets[1] > 100, "{resets:?} at {side}");
    }
}

#[test]
fn what_is_queued_is_still_right_when_a_picture_has_grown() {
    let text = "The quick brown fox JUMPS over 1,234,567 lazy dogs 🚀🎉👩🏽\u{200d}💻🦊🐕🔥❤\u{fe0f}";
    let (mut atlas, mut backend, mut textures) = (Atlas::<1024>::new(64), backend(), Textures::new(64));
    let draw = |painter: &mut Painter<'_, 1024>| painter.text(text, &INTER, 0.3, 40.0);
    let (mut drawn, mut quads) = frame(&mut atlas, &mut backend, draw);
    assert!(drawn.left_out > 0);
    let mut grown = [0, 0];
    while let Some((kind, side)) = atlas.too_small(2048) {
        // Nothing was written yet. It all goes into the larger one.
        textures.grow(kind, side);
        atlas.grow(kind, side);
        grown[kind as usize] += 1;
        (drawn, quads) = frame(&mut atlas, &mut backend, draw);
    }
    assert!(grown[0] > 0 && grown[1] > 0 && drawn.left_out == 0, "{grown:?}");
    assert_eq!(atlas.generation(), 0);
    textures.write(&mut backend);
    check(&textures, &quads, text, &INTER);
}

#[test]
fn a_picture_that_is_lost_is_drawn_anew() {
    let (mut atlas, mut backend) = (Atlas::<1024>::new(512), backend());
    let text = "lost 🚀";
    let draw = |painter: &mut Painter<'_, 1024>| painter.text(text, &INTER, 0.3, 40.0);
    frame(&mut atlas, &mut backend, draw);
    backend.discard_pending_uploads(AtlasKind::MaskR8);
    assert!(backend.drain_uploads().all(|tile| tile.slot.kind == AtlasKind::ColorRgba));
    frame(&mut atlas, &mut backend, draw);
    assert_eq!(backend.drain_uploads().count(), 0);

    frame(&mut atlas, &mut backend, |painter| painter.text("queued 🎉", &INTER, 0.3, 40.0));
    KINDS.into_iter().for_each(|kind| backend.discard_pending_uploads(kind));
    atlas.clear();
    let mut textures = Textures::new(512);
    let (_, quads) = frame(&mut atlas, &mut backend, draw);
    assert_eq!(textures.write(&mut backend).len(), 5);
    check(&textures, &quads, text, &INTER);
}

#[test]
fn tiles_that_are_not_taken_do_not_pile_up() {
    let (mut atlas, mut backend) = (Atlas::<1024>::new(512), backend());
    let mut draw = |text: &str, backend: &mut PlatformBackend| {
        frame(&mut atlas, backend, |painter| painter.text(text, &INTER, 0.3, 40.0));
    };
    draw("abcdef", &mut backend);
    // Only the first one is looked at.
    assert!(backend.drain_uploads().next().is_some());
    assert_eq!(backend.drain_uploads().count(), 0);

    draw("ghij", &mut backend);
    for (at, _) in backend.drain_uploads().enumerate() {
        if at == 1 {
            break;
        }
    }
    draw("kl", &mut backend);
    assert_eq!(backend.drain_uploads().count(), 2);

    // Not even if nobody lets go of them.
    draw("mnop", &mut backend);
    std::mem::forget(backend.drain_uploads());
    draw("q", &mut backend);
    assert_eq!(backend.drain_uploads().count(), 1);

    // They can be kept for as long as nothing else is drawn.
    draw("rs", &mut backend);
    let tiles: Vec<_> = backend.drain_uploads().collect();
    assert_eq!(tiles.len(), 2);
}

#[test]
fn fonts_that_are_none_are_an_error() {
    for fonts in [
        FontBlobs { inter: b"", ..FONTS },
        FontBlobs { inter_tnum: b"this is no font", ..FONTS },
        FontBlobs { jetbrains_mono: &checks::JETBRAINS_MONO[..100], ..FONTS },
        // It has only one weight.
        FontBlobs { inter: checks::JETBRAINS_MONO, ..FONTS },
    ] {
        let why = PlatformBackend::new(&fonts).err().unwrap();
        assert!(!why.to_string().is_empty(), "{why:?}");
    }
}

/// Whatever it is asked for, it gives a letter that is as it should be, or nothing.
#[test]
fn nothing_goes_wrong_with_any_text() {
    let (mut backend, mut dice) = (backend(), 9_u64);
    let mut roll = |below: u32| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        (dice % u64::from(below)) as u32
    };
    let faces = [
        FontFace::InterRegular,
        FontFace::InterRegularTnum,
        FontFace::InterSemiBold,
        FontFace::InterSemiBoldTnum,
        FontFace::MonoRegular,
        FontFace::Emoji,
    ];
    let mut drawn = 0;
    for _ in 0..4_000 {
        let text: String = (0..1 + roll(4))
            .filter_map(|_| {
                let (first, count) = [
                    (0, 0x250),
                    (0x300, 0x70),
                    (0x590, 0x1000),
                    (0x2000, 0x1000),
                    (0x1_f000, 0x1000),
                    (0xfe00, 0x10),
                    (0x200d, 1),
                    (0, 0x11_0000),
                ][roll(8) as usize];
                char::from_u32(first + roll(count))
            })
            .collect();
        let (face, size_px) = (faces[roll(6) as usize], [0, 1, 2, 9, 14, 33, 256][roll(7) as usize]);
        drawn += usize::from(draw(&mut backend, face, &text, size_px, roll(4) as f32 / 4.0).is_some());
    }
    // How many it is depends on the fonts that there are.
    assert!(drawn > 300, "only {drawn} of them gave something");
    // A size that no atlas asks for is no reason to fall over.
    for size_px in [1_000, 5_000, u16::MAX] {
        for face in faces {
            draw(&mut backend, face, "🚀", size_px, 0.0);
            draw(&mut backend, face, "W", size_px, f32::NAN);
        }
    }
}
