# tinytext

Tiny text layout and editing for Rust, for anything that can measure and draw text.

A browser canvas can tell you how wide some text is, and can draw it. It can't wrap a paragraph, place a caret or select a word. tinytext does
that part: about 1,150 lines of code, and one dependency (`unicode-segmentation`). It needs no standard library.

It is made for **English and emoji**, from left to right. If you need other scripts, or there is nothing to shape and draw the text for you, use
[Parley](https://github.com/linebender/parley).

## Use

Say how your text is measured:

```rust
use tinytext_layout::{Align, Extent, Measure, Text};

struct Terminal;

impl Measure for Terminal {
    /// A font and its size, a colour: whatever you want to know of a piece of text. Here there is nothing to say.
    type Style = ();

    fn width(&self, text: &str, _: &()) -> f32 {
        text.chars().count() as f32
    }

    /// How far a line reaches above its baseline and below it.
    fn extent(&self, _: &()) -> Extent {
        Extent { above: 1.0, below: 0.0 }
    }
}
```

Then lay text out, and draw each piece where it says:

```rust,ignore
let text = Text::new("The quick brown fox", &(), &Terminal);
let layout = text.lay_out(Some(10.0), Align::Start);
for piece in &layout.pieces {
    draw(piece.text(text.text), piece.x, piece.baseline);
}
```

- **Closures:** `MeasureWith::new(|text: &str, style: &Style| …, |style: &Style| …)` measures as well, without a type of your own.
- **Several styles:** give `Text` a list of `Run`s. They can have room around them, as for a badge behind inline code. `Text::style_of` says which one
  a piece is in.
- **Images in a line:** a style can just as well be a picture. Put U+FFFC in the text, give it a `Run`, and answer with the picture's size.
- **Labels:** `ellipsis` cuts one off where there is no more room for it.
- **Boxes:** `Text::boxes` says where a part of the text is, for links and backgrounds.

For text that is typed there is an `Editor`. It knows about words and lines, double and triple clicks, selections by dragging, and input methods:

```rust,ignore
let mut editor = Editor::new(Terminal, ());
editor.insert("hello brave world");
editor.go(Motion::WordLeft, false);
editor.erase(Erase::WordBefore);
assert_eq!(editor.text(), "hello world");
```

It has no undo, and does not listen to the keyboard: you tell it what to do.

### Without allocations

The crate is `no_std`, and with `default-features = false` needs no allocator at all:

```rust,ignore
use core::ops::ControlFlow;

// Stream lines and pieces directly to a screen, or into a fixed buffer, without allocating.
let _ = text.lay_out_with(Some(width), Align::Start, |line, pieces| {
    if line.y >= screen_height {
        return ControlFlow::Break(());
    }
    for piece in pieces {
        draw(piece.text(text.text), piece.x, piece.baseline);
    }
    ControlFlow::Continue(())
});
```

`breaks`, `Text::longest_word`, `Text::boxes_in`, and `ellipsis_end` work without `alloc` as well.

With the default `alloc` feature, what the crate gives you to keep is a `Layout` or a `String`, and both can be used again:

```rust,ignore
// In every frame, and without asking for memory once there is enough of it in `layout`.
text.lay_out_into(Some(width), Align::Start, &mut layout);
```

`ellipsis_into` does the same for a label. Everything else, such as the boxes around a selection, is an iterator or a number. An `Editor`
keeps its memory, and lays out only the paragraphs that change. `tests/allocations.rs` counts all of this.

### In a browser

With the feature `canvas`, `tinytext_layout::canvas` measures text with the browser's `measureText`. Draw the pieces with `fillText`, which then also takes
care of kerning, emoji, and letters that your font does not have.

### Try it

```sh
cargo run --example terminal -- 40 center "Some text to be laid out"
cargo bench
```

It needs Rust 1.100.1 or later.

## Where lines are broken

Text is taken letter by letter, where a letter is a grapheme cluster. 👩‍💻 and 🇺🇸 are one each: they are never taken apart, and Backspace takes away all of
it.

| A line can be broken | but not |
|---|---|
| after spaces, and U+200B | at a no-break space (U+00A0) |
| after `-` `–` `—` within a word: `well-`&#124;`known` | where it begins a word: `-5`, `--help` |
| | between `-` and a digit: `2026-12-31` |
| | next to `"` `(` `[` `.` `,` `!` `?` `)` `]` `$` `%` and the like: `(pre-)market` |
| after a soft hyphen (U+00AD), which then shows | |
| after `/` between words of two letters or more: `and/`&#124;`or` | in `N/A`, `w/o`, `1/2` |

A word longer than a line is broken between two letters.

## Thanks

How the caret and selections behave follows [Parley](https://github.com/linebender/parley)'s editor, which this has been tested against.

## License

MIT or Apache-2.0, whichever you prefer.
