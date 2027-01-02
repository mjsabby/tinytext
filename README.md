# tinytext

Tiny text layout and editing for anything that can measure and draw text, like a browser canvas. For English and emoji.

This repository is a Cargo workspace:

- [`crates/tinytext-layout`](crates/tinytext-layout): wrapping, lines, carets and selection. Published as `tinytext-layout`, with its own README.
- [`crates/tinytext-glyph`](crates/tinytext-glyph): widths of Inter, JetBrains Mono and emoji, and an atlas and quads to draw them with on a GPU. Neither knows of
  the other, and two closures have them work together.
- [`crates/tinytext-os`](crates/tinytext-os): draws the letters for that atlas with Windows, Linux, macOS, iOS, Android or a browser. It is no default
  member, as it is the only one that needs a system: ask for it with `-p tinytext-os`.
- [`crates/tinytext-raster`](crates/tinytext-raster): draws them without a system, from the outlines in the same three font files. It has no emoji, and can
  be put in front of `tinytext-os` or anything else that does.

```sh
cargo test
cargo test -p tinytext-os
cargo run -p tinytext-layout --example terminal -- 40 center "Some text to be laid out"
```

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.
