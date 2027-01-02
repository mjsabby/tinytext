//! Draws for an atlas that is emptied and grows, with letters that wait in a queue and with ones that are written at once.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod common;

use common::{FONTS, LARGEST_TILE, Textures, frame};
use tinytext_glyph::{Atlas, AtlasKind, AtlasSlot, Font, FontFace, GlyphBackend, Painter, Style};
use tinytext_raster::{RasterBackend, Rasterizer, Scratch};

const INTER: Style = Style { font: Font::InterRegular { tnum: false }, size: 20.0, color: 0xffff_ffff };

fn backend() -> RasterBackend<'static> {
    RasterBackend::new(&FONTS).unwrap()
}

fn tiles(backend: &mut RasterBackend<'_>) -> Vec<(AtlasSlot, Vec<u8>)> {
    backend.drain_uploads().map(|tile| (tile.slot, tile.pixels.to_vec())).collect()
}

/// Most of each text is new, so that a picture is full over and over, in the middle of a frame too.
fn texts() -> impl Iterator<Item = String> {
    (0..150_u32).map(|first| (0..18).filter_map(|at| char::from_u32(0x41 + (first * 7 + at) % 57)).collect())
}

#[test]
fn what_was_drawn_before_a_reset_is_never_written() {
    for side in [96, 128] {
        let (mut atlas, mut backend, mut textures) = (Atlas::<1024>::new(side), backend(), Textures::new(side));
        let mut resets = 0;
        for text in texts() {
            let generation = atlas.generation();
            let (drawn, quads) = frame(&mut atlas, &mut backend, |painter| painter.text(&text, &INTER, 0.3, 40.0));
            assert_eq!(drawn.left_out, 0);
            resets += usize::from(atlas.generation() != generation);
            // This also checks that nothing is on top of anything else, as it would be if something was left from before.
            textures.write(backend.drain_uploads().map(|tile| (tile.slot, tile.pixels)));
            textures.check(&quads, &text, &INTER, &mut self::backend(), tiles);
        }
        assert!(resets > 4, "there were only {resets} at {side}");
    }
}

#[test]
fn what_is_written_at_once_is_right_after_a_reset() {
    let rasterizer = Rasterizer::new(&FONTS).unwrap();
    let (mut scratch, mut tile) = (Scratch::new(), [0xee; 2_048]);
    let (mut atlas, mut textures) = (Atlas::<1024>::new(96), Textures::new(96));
    for text in texts() {
        let sink = |slot, pixels: &[u8]| textures.write([(slot, pixels)].into_iter());
        let mut backend = rasterizer.with_sink(&mut scratch, &mut tile, sink);
        let (drawn, quads) = frame(&mut atlas, &mut backend, |painter| painter.text(&text, &INTER, 0.3, 40.0));
        drop(backend);
        assert_eq!(drawn.left_out, 0);
        textures.check(&quads, &text, &INTER, &mut self::backend(), tiles);
    }
    assert!(atlas.generation() > 4);
}

#[test]
fn what_is_queued_is_still_right_when_a_picture_has_grown() {
    let text = "The quick brown fox JUMPS over 1,234,567 lazy dogs ☑ é";
    let (mut atlas, mut backend, mut textures) = (Atlas::<1024>::new(64), backend(), Textures::new(64));
    let draw = |painter: &mut Painter<'_, 1024>| painter.text(text, &INTER, 0.3, 40.0);
    let (mut drawn, mut quads) = frame(&mut atlas, &mut backend, draw);
    assert!(drawn.left_out > 0);
    while let Some((kind, side)) = atlas.too_small(2048) {
        // Nothing was written yet. It all goes into the larger one.
        textures.grow(kind, side);
        atlas.grow(kind, side);
        (drawn, quads) = frame(&mut atlas, &mut backend, draw);
    }
    assert_eq!((drawn.left_out, atlas.generation()), (0, 0));
    assert!(atlas.side(AtlasKind::MaskR8) > 64);
    textures.write(backend.drain_uploads().map(|tile| (tile.slot, tile.pixels)));
    textures.check(&quads, text, &INTER, &mut self::backend(), tiles);
}

#[test]
fn letters_wait_until_they_are_taken_and_no_longer() {
    let (mut atlas, mut backend) = (Atlas::<1024>::new(512), backend());
    let mut draw = |text: &str, backend: &mut RasterBackend<'_>| {
        frame(&mut atlas, backend, |painter| painter.text(text, &INTER, 0.3, 40.0));
    };
    draw("abc", &mut backend);
    draw("def", &mut backend);
    for tile in backend.drain_uploads() {
        assert_eq!(tile.bytes_per_row() as usize * usize::from(tile.slot.h), tile.pixels.len());
    }
    assert_eq!(backend.drain_uploads().count(), 0);
    // They count as written, also if nobody looks at them, or lets go of them.
    draw("gh", &mut backend);
    assert!(backend.drain_uploads().next().is_some());
    draw("ij", &mut backend);
    std::mem::forget(backend.drain_uploads());
    draw("k", &mut backend);
    assert_eq!(backend.drain_uploads().count(), 1);

    // There is nothing of the picture for emoji in it.
    draw("lmn", &mut backend);
    backend.on_atlas_reset(AtlasKind::ColorRgba);
    draw("o", &mut backend);
    assert_eq!(backend.drain_uploads().count(), 4);
    draw("pq", &mut backend);
    backend.discard_pending_uploads(AtlasKind::MaskR8);
    assert_eq!(backend.drain_uploads().count(), 0);
}

/// Nothing is queued if there is no room, or if what there is has another size.
#[test]
fn a_letter_without_a_place_is_not_kept() {
    let mut backend = backend();
    for slot in [None, Some(AtlasSlot { kind: AtlasKind::MaskR8, x: 0, y: 0, w: 5, h: 5 })] {
        let found = backend.rasterize_into_atlas(FontFace::InterRegular, "W", 30, 0.0, &mut |_, _, _| slot);
        assert_eq!((found, backend.drain_uploads().count()), (None, 0));
    }
}

/// Both ways to take letters give the same pixels.
#[test]
fn a_queue_changes_nothing() {
    let rasterizer = Rasterizer::new(&FONTS).unwrap();
    let (mut scratch, mut tile, mut backend) = (Scratch::new(), vec![0xee; LARGEST_TILE], backend());
    for (text, size_px) in [("g", 14), ("☑", 33), ("W", 256), ("█", 700)] {
        for face in common::TEXT {
            let mut given = None;
            let sink = |_, pixels: &[u8]| given = Some(pixels.to_vec());
            let letter = (face, text, size_px, 0.25);
            let at_once = common::ask(&mut rasterizer.with_sink(&mut scratch, &mut tile, sink), letter);
            assert_eq!(common::ask(&mut backend, letter), at_once);
            assert_eq!(tiles(&mut backend).pop().map(|(_, pixels)| pixels), given);
        }
    }
}
