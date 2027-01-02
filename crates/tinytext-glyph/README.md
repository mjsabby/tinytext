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

Then say how a letter is drawn by implementing `GlyphBackend`, or take the one for your system from [`tinytext-os`](../tinytext-os), and have a frame put
into quads:

```rust,ignore
let mut atlas = Atlas::<4096>::new(1024); // Two pictures of 1024 by 1024 pixels, and 128 KB to remember up to 4096 letters.
let drawn = atlas.frame(&mut backend, scale, &mut quads, |painter| {
    painter.text("1,111.11", &price, right - price.width("1,111.11"), baseline);
});
```

[`examples/webgpu_bridge.md`](examples/webgpu_bridge.md) has all that it takes in a browser: the backend, the shader and the draw call.

### More than a line

Lines are not broken here. [`tinytext-layout`](../tinytext-layout) does that for whatever can say how wide text is. Neither knows of the other, and
two closures have them work together:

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
let draw = |painter: &mut Painter<'_, 4096>, x: f32, y: f32| {
    for piece in &layout.pieces {
        painter.text(piece.text(text.text), text.style_of(piece), x + piece.x, y + piece.baseline);
    }
};
```

## What to know

- **Fonts:** Inter at weights of 400 and 600, and JetBrains Mono. What one lacks comes from the other. Each letter is drawn on its own, so there is
  kerning, but there are no ligatures.
- **The font files** have to be those that `tools/build_tables.py --fonts` writes, which are 79 KB for all three. Another Inter would do as well if it
  has `opsz` at 14, but a browser has it get narrower as it gets larger.
- **Emoji:** those of Unicode 18. `❤` is text and `❤️` is an emoji. Each is 1.25 times as wide as its size, or two letters in code, and is made to fit
  into that, as every platform has others.
- **Lists of things to do:** `☐`, `☑`, `☒`, `✔`, `✖` and `✘` are text, in the colour of the text, and the boxes are all of one size. They are made of
  other signs when the fonts are written. With U+FE0F after them, `☑️`, `✔️` and `✖️` are emoji.
- **Other scripts** are left to what draws the letters, and have about as much room as they need. If you need them, this is not for you.
- **Pixels:** letters are drawn at whole sizes, and stand on whole pixels. From left to right they are where they should be to the quarter of a pixel
  if they are 18 pixels high or less, and on the nearest whole one otherwise. Where they are is always counted from the start of the line, so nothing
  adds up.
- **How much fits:** 1024 by 1024 pixels hold about 8,000 letters that are 12 pixels high, and 3,000 that are 24. `GLYPHS` should be twice as many as
  are seen at a time, where each counts up to four times if it is small. If it is less, letters are drawn more often than they have to be.
- **A full picture** is emptied if it has enough in it that is not seen any more, and the frame is begun anew. That happens once in a frame at most.
  If you keep quads from one frame to the next, throw them away when `Atlas::generation` changes.
- **If all that is seen does not fit,** `Drawn::left_out` says how much is not there, and the rest is drawn from what there is, without drawing
  anything again. `Atlas::too_small` says how large the picture should be, and `Atlas::grow` makes it so. All letters stay where they are.

## The tables

`src/generated_tables.rs` is written by [`tools/build_tables.py`](../../tools/build_tables.py), which says where to get what it reads. It measures
with HarfBuzz, and is only run when a font or Unicode changes. With `--fonts DIR` it writes the fonts that it measured as well, each as `.ttf` and
`.woff2`: Inter with weights from 400 to 600, the 38 characters of it that are different in columns, and JetBrains Mono. They have what is in the
tables and no more, and are under the SIL Open Font License, as the fonts are that they were made from.

## License

MIT or Apache-2.0, whichever you prefer.
