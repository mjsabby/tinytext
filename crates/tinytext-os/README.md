# tinytext-os

Draws the letters of [`tinytext-glyph`](../tinytext-glyph) with what the system has. `PlatformBackend` is a `GlyphBackend` on each of these:

| | Text | Emoji, and what the fonts lack | Takes |
|---|---|---|---|
| Windows | DirectWrite | DirectWrite and Direct2D | Windows 10, version 1709 |
| Linux | FreeType and HarfBuzz | Pango and Cairo | these libraries |
| macOS and iOS | CoreText | CoreText | |
| Android | `Canvas` | `Canvas` | Android 10 |
| Browsers | `OffscreenCanvas` | `OffscreenCanvas` | |

It knows nothing of GPUs, and has no fonts in it. All `unsafe` code of the workspace is in here, in small modules that do nothing else.

## Use

The fonts are those that `tools/build_tables.py --fonts` writes. They are given as bytes, and never installed. Emoji are always those of the system.

```rust,no_run
use tinytext_glyph::{Atlas, AtlasKind, Font, GlyphQuad, Style};
use tinytext_os::{FontBlobs, PlatformBackend};

# fn copy_to_texture(kind: AtlasKind, at: [u16; 2], size: [u16; 2], bytes_per_row: u32, pixels: &[u8]) {}
# fn main() -> Result<(), Box<dyn std::error::Error>> {
// `include_bytes!` does as well.
let [inter, inter_tnum, jetbrains_mono] = ["Inter.ttf", "InterTnum.ttf", "JetBrainsMono.ttf"].map(std::fs::read);
let (inter, inter_tnum, jetbrains_mono) = (inter?, inter_tnum?, jetbrains_mono?);
let fonts = FontBlobs { inter: &inter, inter_tnum: &inter_tnum, jetbrains_mono: &jetbrains_mono };
let mut backend = PlatformBackend::new(&fonts)?;

let (mut atlas, mut quads) = (Atlas::<4096>::new(1024), vec![GlyphQuad::default(); 4096]);
let style = Style { font: Font::InterRegular { tnum: false }, size: 14.0, color: 0xffff_ffff };
let drawn = atlas.frame(&mut backend, 2.0, &mut quads, |painter| painter.text("To the moon 🚀", &style, 10.0, 20.0));
for tile in backend.drain_uploads() {
    let slot = tile.slot;
    copy_to_texture(slot.kind, [slot.x, slot.y], [slot.w, slot.h], tile.bytes_per_row(), tile.pixels);
}
# Ok(())
# }
```

The texture for `MaskR8` is `r8unorm`, and the one for `ColorRgba` is `rgba8unorm`. With `wgpu`, a tile is copied like this:

```rust,ignore
queue.write_texture(
    wgpu::TexelCopyTextureInfo {
        texture: &textures[slot.kind as usize],
        mip_level: 0,
        origin: wgpu::Origin3d { x: slot.x.into(), y: slot.y.into(), z: 0 },
        aspect: wgpu::TextureAspect::All,
    },
    tile.pixels,
    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(tile.bytes_per_row()), rows_per_image: None },
    wgpu::Extent3d { width: slot.w.into(), height: slot.h.into(), depth_or_array_layers: 1 },
);
```

### When a picture grows

What is queued stays right when `Atlas::too_small` wants a larger picture, as all letters stay where they are. Make the texture larger, call
`Atlas::grow`, draw the frame again, and only then take the tiles. With `wgpu`, submit the copy from the old texture to the new one before you write
any tile: `write_texture` goes before everything that is submitted after it, and the copy would put the old pixels on top.

When a picture is full and `Atlas::frame` empties it, the backend is told and drops what was queued for it. Only if you call `Atlas::clear` yourself
is `discard_pending_uploads` for you to call as well.

### In a browser

Nothing is queued there. Lend the backend what copies from its canvas for each frame, and no pixel is ever read back:

```rust,ignore
let mut backend = PlatformBackend::new(&fonts).await?; // The `.woff2` files do as well.
loop {
    // `textures` is yours. `copy` calls `queue.copyExternalImageToTexture` with `premultipliedAlpha: true`, from the first `w` by `h` pixels of the
    // canvas to `slot.x` and `slot.y`.
    let mut sink = backend.with_sink(|slot, canvas, w, h| textures.copy(slot, canvas, w, h));
    atlas.frame(&mut sink, scale, &mut quads, &mut draw);
    drop(sink);
    // They were only lent, so there is no need for an `Rc<RefCell<…>>` around the textures to replace one.
    let Some((kind, side)) = atlas.too_small(4096) else { break };
    textures.grow(kind, side);
    atlas.grow(kind, side);
}
```

[`webgpu_bridge.md`](../tinytext-glyph/examples/webgpu_bridge.md) has the shader and the draw call, for this and all others.

### On Android

Put [`android/TinyTextOs.kt`](android/TinyTextOs.kt) into your app, which says what to tell a shrinker. The backend finds it with any `Context`:

```rust,ignore
// With `android-activity`, the two are from `AndroidApp::vm_as_ptr` and `AndroidApp::activity_as_ptr`.
let backend = vm.attach_current_thread(|env| Ok(PlatformBackend::new(env, &activity, &fonts)))?;
```

It keeps the `JavaVM` and a global reference, so it can be used on any thread from then on.

### On Linux

The libraries are opened while the program runs. So no `-dev` package is needed to build it, and where one is missing, as in a small container,
`PlatformBackend::new` says which. They are `libfreetype.so.6`, `libharfbuzz.so.0`, `libpango-1.0.so.0`, `libpangocairo-1.0.so.0`, `libcairo.so.2` and
`libgobject-2.0.so.0`. Cairo from 1.18 on draws emoji in the newer format `COLRv1`, and older ones only know the one made of pictures.

## What to know

- **Pixels:** a tile is as large as its slot, with the clear border in it and nothing between rows. How much is covered is given as it is, without
  gamma or contrast, and colours are multiplied with their alpha.
- **Hinting** is off everywhere, so letters are as they are in the fonts and are where the atlas wants them, to the quarter of a pixel.
- **Browsers** go their own ways. Chromium draws white text a little fatter than it is, and others on Linux fit it to whole rows if the desktop says
  so. Letters are in the same places all the same.
- **What no font has** is not drawn at all, and never as a box with a number in it. Only a browser does not say so, and draws whatever it has for that.
- **Threads:** a backend stays on its thread, except on Android.
- **Other emoji:** Windows has no flags of countries, and shows the two letters.

## Tests

`cargo test -p tinytext-os` draws real letters with the system that it runs on, and compares them with the outlines in the fonts. `tests/web.rs` does
the same in a browser, with the runner of `wasm-bindgen`:

```sh
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
    cargo test -p tinytext-os --target wasm32-unknown-unknown --test web
```

The fonts in `tests/fonts` are what `tools/build_tables.py --fonts` has written, and are under the SIL Open Font License, as the two are that they were
made from.

## License

MIT or Apache-2.0, whichever you prefer.
