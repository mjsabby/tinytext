# tinytext

Tiny text layout and editing for anything that can measure and draw text, like a browser canvas. For English and emoji.

This repository is a Cargo workspace:

- [`crates/tinytext-layout`](crates/tinytext-layout): wrapping, lines, carets and selection. Published as `tinytext-layout`, with its own README.

```sh
cargo test
cargo run -p tinytext-layout --example terminal -- 40 center "Some text to be laid out"
```

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.
