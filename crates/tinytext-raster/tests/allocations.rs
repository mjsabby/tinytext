//! Counts allocations. Without a queue there are none, and a queue uses the memory it has.
#![allow(unsafe_code)]

mod common;

use common::FONTS;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use tinytext_glyph::{Atlas, Font, GlyphBackend, GlyphQuad, Style};
use tinytext_raster::{Error, Rasterizer, Scratch};

thread_local! {
    /// How often this thread has asked for memory. Tests run next to each other, each in a thread of its own.
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: all of this is done by the system's allocator. Counting does not allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, memory: Layout) -> *mut u8 {
        COUNT.set(COUNT.get().saturating_add(1));
        unsafe { System.alloc(memory) }
    }

    unsafe fn dealloc(&self, at: *mut u8, memory: Layout) {
        unsafe { System.dealloc(at, memory) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// How often something asks for memory.
fn allocations(run: impl FnOnce()) -> usize {
    let before = COUNT.get();
    run();
    COUNT.get().saturating_sub(before)
}

/// Draws new letters of all kinds, small and as large as an atlas asks for.
fn frame(atlas: &mut Atlas<512>, backend: &mut dyn GlyphBackend) {
    let mut quads = [GlyphQuad::default(); 256];
    atlas.clear();
    let drawn = atlas.frame(backend, 1.0, &mut quads, |painter| {
        for (size, font) in [
            (14.0, Font::InterRegular { tnum: true }),
            (30.0, Font::InterSemiBold { tnum: true }),
            (200.0, Font::MonoRegular),
            (256.0, Font::InterRegular { tnum: false }),
        ] {
            painter.text("Wég 1,234 ☑ █", &Style { font, size, color: 0xffff_ffff }, 0.3, 300.0);
        }
    });
    assert_eq!((drawn.quads, drawn.left_out), (40, 0));
}

#[test]
fn nothing_is_allocated_without_a_queue() -> Result<(), Error> {
    let (mut scratch, mut tile, mut atlas) = (Scratch::new(), [0; 128 * 1024], Atlas::new(2048));
    let (mut error, mut letters) = (Ok(()), 0_usize);
    let count = allocations(|| {
        error = Rasterizer::new(&FONTS).map(|rasterizer| {
            let sink = |_, _: &[u8]| letters = letters.saturating_add(1);
            frame(&mut atlas, &mut rasterizer.with_sink(&mut scratch, &mut tile, sink));
        });
    });
    assert_eq!((count, letters), (0, 40));
    error
}

#[cfg(feature = "alloc")]
#[test]
fn a_queue_uses_the_memory_it_has() -> Result<(), Error> {
    let (mut backend, mut atlas) = (tinytext_raster::RasterBackend::new(&FONTS)?, Atlas::new(2048));
    frame(&mut atlas, &mut backend);
    drop(backend.drain_uploads());
    let count = allocations(|| {
        frame(&mut atlas, &mut backend);
        assert_eq!(backend.drain_uploads().count(), 40);
    });
    assert_eq!(count, 0);
    Ok(())
}
