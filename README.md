# tinytext

Tiny text layout and editing for anything that can measure and draw text, like a browser canvas. For English and emoji.

This repository is a Cargo workspace:

- [`crates/tinytext-layout`](crates/tinytext-layout): wrapping, lines, carets and selection. Published as `tinytext-layout`, with its own README.
- [`crates/tinytext-glyph`](crates/tinytext-glyph): widths of Inter, JetBrains Mono and emoji, and an atlas and quads to draw them with on a GPU. Neither needs the
  other, and its feature `layout` has them work together.

```sh
cargo test
cargo run -p tinytext-layout --example terminal -- 40 center "Some text to be laid out"
```

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.
