# tinytext-raster

Draws the letters of [`tinytext-glyph`](../tinytext-glyph) from the outlines in their fonts, in plain Rust. It needs no system, no allocator and no
other crate, and has no `unsafe` code.

It takes the same three files as [`tinytext-os`](../tinytext-os), so an app never has two sets of fonts. Text looks the same everywhere then, and there
is some on chips without a system and in WebAssembly without a browser. It has no emoji: put it in front of something that does.

## Use

Where there is an allocator, `RasterBackend` is used like the `PlatformBackend` of `tinytext-os`:

```rust,no_run
use tinytext_glyph::{Atlas, AtlasSlot, Font, GlyphQuad, Style};
use tinytext_raster::{FontBlobs, RasterBackend};

# fn copy_to_texture(slot: AtlasSlot, bytes_per_row: u32, pixels: &[u8]) {}
# fn main() -> Result<(), Box<dyn std::error::Error>> {
// `include_bytes!` does as well. They are not copied.
let [inter, inter_tnum, jetbrains_mono] = ["Inter.ttf", "InterTnum.ttf", "JetBrainsMono.ttf"].map(std::fs::read);
let (inter, inter_tnum, jetbrains_mono) = (inter?, inter_tnum?, jetbrains_mono?);
let fonts = FontBlobs { inter: &inter, inter_tnum: &inter_tnum, jetbrains_mono: &jetbrains_mono };
let mut backend = RasterBackend::new(&fonts)?;

let (mut atlas, mut quads) = (Atlas::<4096>::new(1024), vec![GlyphQuad::default(); 4096]);
let style = Style { font: Font::InterRegular { tnum: false }, size: 14.0, color: 0xffff_ffff };
let drawn = atlas.frame(&mut backend, 2.0, &mut quads, |painter| painter.text("Hello", &style, 10.0, 20.0));
for tile in backend.drain_uploads() {
    copy_to_texture(tile.slot, tile.bytes_per_row(), tile.pixels);
}
# Ok(())
# }
```

### Without an allocator

With `default-features = false` nothing is allocated. Each letter is handed over as soon as it is drawn, in memory that you lend:

```rust,ignore
let rasterizer = Rasterizer::new(&fonts)?;
let mut scratch = Scratch::new(); // 26 KB. It can be in a `static`, as can `tile`.
let mut tile = [0; 8 * 1024];     // Where a letter is drawn, with its border.

let mut backend = rasterizer.with_sink(&mut scratch, &mut tile, |slot, pixels| screen.copy(slot, pixels));
atlas.frame(&mut backend, 1.0, &mut quads, draw);
```

A letter that does not fit into `tile` is not drawn. 8 KB are enough for all letters up to 64 pixels, and 128 KB for those of 256, which is the largest
size that an atlas asks for.

### With emoji, and what the fonts lack

`FallbackBackend` asks a second backend for emoji, and for what the first can not draw:

```rust,ignore
let mut backend = FallbackBackend::new(RasterBackend::new(&fonts)?, PlatformBackend::new(&system_fonts)?);
atlas.frame(&mut backend, scale, &mut quads, draw);
for tile in backend.primary.drain_uploads() { /* … */ }
for tile in backend.fallback.drain_uploads() { /* … */ }
```

If there is no room for a letter that the first one has, the second is not asked. Otherwise it would draw its own, and that would stay.

## What to know

- **Pixels:** how much of each is covered is worked out and not sampled, and is given as it is, without hinting, gamma or contrast.
- **Where strokes cross,** as they do in most letters of Inter, each pixel is taken apart into 4 by 4, or 2 by 2 in letters that are wider than 255
  pixels. What is covered twice would be too dark at the edges otherwise.
- **Weights:** Inter is drawn at 400 and 600 from its one file. Only fonts that change with nothing but their weight are taken.
- **Accents** that are one character with their letter are drawn, as are those that the atlas puts together. Any others, such as `x̂`, are for the
  fallback, as are ligatures and all that is more than one character.
- **Fonts that are broken** are an error, or lack a letter. They never make it panic, or go on forever. A glyph may have up to 512 points, and those of the
  three fonts have up to 440.
- **What fonts may have and these do not** is not there either: parts that go where two points meet, hints, outlines of cubic curves, and collections.

## How close it is

To what FreeType draws without hinting, for all 2,610 letters in the five faces and at sizes up to 128:

- The edges are in the same places or a pixel apart, where there is less than 1/50 of a pixel of ink.
- Where a pixel has up to 255, they are 1 apart on average (as a root of squares) at sizes up to 24, and less at larger ones. No pixel is more than 8 apart.

`cargo test -p tinytext-raster --test system -- --nocapture` says so for each face and size.

A letter of ASCII takes about 4 µs at 14 pixels and 8 µs at 28 in Inter, and 2 and 3 µs in JetBrains Mono. FreeType takes 7 and 13, and 5 and 10, through
`tinytext-os` on the same machine. `cargo bench -p tinytext-raster` has more.

To an app in WebAssembly it adds 20 KB with `opt-level = "s"`, or 10 KB compressed.

## Tests

`cargo test -p tinytext-raster` checks letters against the outlines in the fonts, as the tests of `tinytext-os` do, and breaks the fonts in many ways. On
Linux it also compares them with FreeType, which takes the libraries that `tinytext-os` needs.

## License

MIT or Apache-2.0, whichever you prefer.
