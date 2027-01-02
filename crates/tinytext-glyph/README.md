# tinytext-glyph

Measures text in Inter and JetBrains Mono, and turns it into quads for the GPU. For English, code and emoji.

It knows how wide text is from tables that were made ahead of time, and has each letter drawn once by whatever the platform draws text with. It knows
nothing of font files, GPUs, browsers or operating systems, and needs no other crate, no standard library and no allocator.

## Use

```rust
use tinytext_glyph::{Font, Style};

// Figures for columns are all of one width.
let price = Style { font: Font::InterRegular { tnum: true }, size: 14.0, color: 0xffff_ffff };
assert_eq!(price.width("1,111.11"), price.width("8,888.88"));
```

Then say how a letter is drawn by implementing `GlyphBackend`, and have a frame put into quads:

```rust,ignore
let mut atlas = Atlas::<2048>::new(1024); // Two pictures of 1024 by 1024 pixels, for up to 2048 letters.
let drawn = atlas.frame(&mut backend, scale, &mut quads, |painter| {
    painter.text("1,111.11", &price, right - price.width("1,111.11"), baseline);
});
```

[`examples/webgpu_bridge.md`](examples/webgpu_bridge.md) has all that it takes in a browser: the backend, the shader and the draw call.

### More than a line

Lines are not broken here. [`tinytext-layout`](../tinytext-layout) does that for whatever can say how wide text is. Neither knows of the other, and two
closures have them work together:

```rust
use tinytext_glyph::{Font, Painter, Style};
use tinytext_layout::{Align, Extent, MeasureWith, Text};

let measure = MeasureWith::new(
    |text: &str, style: &Style| style.width(text),
    |style: &Style| Extent::of_font(style.ascent(), style.descent(), style.size * 1.5),
);
let style = Style { font: Font::InterRegular { tnum: false }, size: 15.0, color: 0xffff_ffff };
let text = Text::new("To the moon 🚀", &style, &measure);
let layout = text.lay_out(Some(300.0), Align::Start);

// In a frame:
let draw = |painter: &mut Painter<'_, 2048>, x: f32, y: f32| {
    for piece in &layout.pieces {
        painter.text(piece.text(text.text), text.style_of(piece), x + piece.x, y + piece.baseline);
    }
};
```

## What to know

- **Fonts:** Inter at weights of 400 and 600, and JetBrains Mono. What one lacks comes from the other. Each letter is drawn on its own, so there is
  kerning, but there are no ligatures.
- **Inter gets narrower as it gets larger,** if it is the variable one. The tables are for `opsz` at 14, and what draws the letters has to keep to that. A
  browser does not by itself.
- **Emoji:** those of Unicode 18. `❤` is text and `❤️` is an emoji. Each is 1.25 times as wide as its size, or two letters in code, and is made to fit
  into that, as every platform has others.
- **Other scripts** are left to what draws the letters, and have about as much room as they need. If you need them, this is not for you.
- **Whole pixels:** letters are drawn at whole sizes and go to whole pixels, so that they are sharp.
- **A full picture** is emptied, and the frame is begun anew. That happens once in a frame at most, and `Drawn::left_out` says what did not fit even
  then. If you keep quads from one frame to the next, throw them away when `Atlas::generation` changes.

## The tables

`src/generated_tables.rs` is written by [`tools/build_tables.py`](../../tools/build_tables.py), which says where to get what it reads. It measures with
HarfBuzz, and is only run when a font or Unicode changes. With `--fonts DIR` it writes the two cuts of Inter that it measured as well.

## License

MIT or Apache-2.0, whichever you prefer.
