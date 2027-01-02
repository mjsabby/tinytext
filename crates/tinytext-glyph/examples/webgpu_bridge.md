# Drawing with WebGPU in a browser

The browser draws each letter once onto an `OffscreenCanvas`, and the GPU copies it from there into one of two textures. No pixel is read back.
Everything that is seen is then drawn with one instanced draw call.

## Fonts

The letters have to be as wide as they were measured, so the fonts have to be the ones that the tables were made from. `tools/build_tables.py
--fonts DIR` writes them. They are 79 KB for all three:

```js
const fonts = self.fonts ?? document.fonts; // In a worker, and in a page.
const load = (family, url, about) => new FontFace(family, `url(${url})`, about).load().then((face) => fonts.add(face));
await Promise.all([
  load("Inter", "Inter.woff2", { weight: "400 600" }),
  load("Inter Tnum", "InterTnum.woff2", { weight: "400 600" }),
  load("JetBrains Mono", "JetBrainsMono.woff2", {}),
]);
```

Load them before the first frame. If a font comes later, call `Atlas::clear`: what was drawn until then is in another font.

A canvas can not be told about `tnum`, nor about `opsz`. Neither has to be known here. Inter Tnum is a font of its own, in which `1` is the one for
columns, and both stay at `opsz` 14, where any other variable Inter gets narrower as it gets larger.

## The adapter

```js
// In the order of FontFace.
const FONTS = [
  (px) => `400 ${px}px Inter`,
  (px) => `400 ${px}px "Inter Tnum", Inter`,
  (px) => `600 ${px}px Inter`,
  (px) => `600 ${px}px "Inter Tnum", Inter`,
  (px) => `400 ${px}px "JetBrains Mono"`,
  (px) => `${px}px "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif`,
];
const EMOJI = 5;
// In the order of AtlasKind.
const FORMATS = ["r8unorm", "rgba8unorm"];
const LARGEST_LETTER = 1024;

export class Stamp {
  constructor(device, side) {
    this.device = device;
    this.textures = [this.texture(0, side), this.texture(1, side)];
    this.canvas = new OffscreenCanvas(LARGEST_LETTER, LARGEST_LETTER);
    this.context = this.canvas.getContext("2d");
    this.context.textRendering = "geometricPrecision";
    this.context.fillStyle = "white"; // Its red is as much as its alpha then, and red is all that r8unorm keeps.
  }

  texture(kind, side) {
    const { TEXTURE_BINDING, COPY_SRC, COPY_DST, RENDER_ATTACHMENT } = GPUTextureUsage;
    const usage = TEXTURE_BINDING | COPY_SRC | COPY_DST | RENDER_ATTACHMENT;
    return this.device.createTexture({ size: [side, side], format: FORMATS[kind], usage });
  }

  // Makes a picture larger. All that is in it stays where it is. Make another bind group after this.
  grow(kind, side) {
    const old = this.textures[kind];
    this.textures[kind] = this.texture(kind, side);
    const encoder = this.device.createCommandEncoder();
    encoder.copyTextureToTexture({ texture: old }, { texture: this.textures[kind] }, [old.width, old.height]);
    this.device.queue.submit([encoder.finish()]);
    old.destroy();
  }

  // How large the letter is, and where it begins. Nothing if there is nothing to see.
  measure(face, cluster, px, shift) {
    this.context.font = FONTS[face](px);
    // Some emoji are text unless they are told not to be.
    this.text = face === EMOJI && [...cluster].length === 1 ? cluster + "\uFE0F" : cluster;
    const box = this.context.measureText(this.text);
    this.shift = shift;
    this.left = Math.floor(shift - box.actualBoundingBoxLeft);
    this.above = Math.ceil(box.actualBoundingBoxAscent);
    const w = Math.ceil(shift + box.actualBoundingBoxRight) - this.left;
    const h = Math.ceil(box.actualBoundingBoxDescent) + this.above;
    const fits = Math.min(w, h) > 0 && Math.max(w, h) <= LARGEST_LETTER - 2;
    return fits ? Int16Array.of(w, h, this.left, this.above) : undefined;
  }

  // Draws what was measured last, with a clear pixel on each side.
  stamp(kind, x, y, w, h) {
    this.context.clearRect(0, 0, w, h);
    this.context.fillText(this.text, 1 - this.left + this.shift, 1 + this.above);
    const to = { texture: this.textures[kind], origin: [x, y], premultipliedAlpha: true };
    this.device.queue.copyExternalImageToTexture({ source: this.canvas }, to, [w, h]);
  }
}
```

In Rust, with `wasm-bindgen`:

```rust
use tinytext_glyph::{
    Atlas, AtlasKind, AtlasSlot, Drawn, FontFace, GlyphBackend, GlyphQuad, Painter, RasterMetrics,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    pub type Stamp;
    #[wasm_bindgen(method)]
    fn measure(this: &Stamp, face: u8, cluster: &str, px: u16, shift: f32) -> Option<Vec<i16>>;
    #[wasm_bindgen(method)]
    fn stamp(this: &Stamp, kind: u8, x: u16, y: u16, w: u16, h: u16);
    #[wasm_bindgen(method)]
    fn grow(this: &Stamp, kind: u8, side: u16);
}

impl GlyphBackend for Stamp {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        let [w, h, bearing_x, bearing_y] = self.measure(face as u8, cluster, size_px, shift)?.try_into().ok()?;
        let kind = if face == FontFace::Emoji { AtlasKind::ColorRgba } else { AtlasKind::MaskR8 };
        let slot = alloc(kind, w.try_into().ok()?, h.try_into().ok()?)?;
        self.stamp(kind as u8, slot.x, slot.y, slot.w, slot.h);
        Some(RasterMetrics { slot, bearing_x, bearing_y })
    }
}

/// A frame, with larger pictures if it needs them. 4096 pixels take 16 MB for text and 64 MB for emoji, so there is no need for more.
fn frame(
    atlas: &mut Atlas<4096>,
    stamp: &mut Stamp,
    scale: f32,
    quads: &mut [GlyphQuad],
    mut draw: impl FnMut(&mut Painter<'_, 4096>),
) -> Drawn {
    let mut drawn = atlas.frame(stamp, scale, quads, &mut draw);
    // device.limits.maxTextureDimension2D may be less than that.
    while let Some((kind, side)) = atlas.too_small(4096) {
        stamp.grow(kind as u8, side);
        atlas.grow(kind, side);
        drawn = atlas.frame(stamp, scale, quads, &mut draw);
    }
    drawn
}
```

## The shader

```wgsl
struct Quad {
  @location(0) pos: vec2f,
  @location(1) size: vec2f,
  @location(2) uv_pos: vec2u,
  @location(3) uv_size: vec2u,
  @location(4) color: vec4f,
  @location(5) flags: u32,
}

struct Corner {
  @builtin(position) at: vec4f,
  @location(0) uv: vec2f, // In pixels of the picture.
  @location(1) color: vec4f,
  @location(2) @interpolate(flat) flags: u32,
}

@group(0) @binding(0) var<uniform> screen: vec2f; // In pixels.
@group(0) @binding(1) var mask: texture_2d<f32>;
@group(0) @binding(2) var color: texture_2d<f32>;
@group(0) @binding(3) var linear: sampler;

@vertex fn corner(@builtin(vertex_index) index: u32, quad: Quad) -> Corner {
  let share = vec2f(f32(index & 1), f32(index >> 1));
  let at = (quad.pos + share * quad.size) / screen * 2 - 1;
  let uv = vec2f(quad.uv_pos) + share * vec2f(quad.uv_size);
  return Corner(vec4f(at.x, -at.y, 0, 1), uv, quad.color, quad.flags);
}

@fragment fn pixel(in: Corner) -> @location(0) vec4f {
  let covered = textureSampleLevel(mask, linear, in.uv / vec2f(textureDimensions(mask)), 0).r;
  let picture = textureSampleLevel(color, linear, in.uv / vec2f(textureDimensions(color)), 0);
  let text = vec4f(in.color.rgb * in.color.a, in.color.a) * covered;
  return select(text, picture * in.color.a, (in.flags & 1) == 1);
}
```

Everything is multiplied with its alpha once, and once only. A canvas keeps emoji like that, `premultipliedAlpha` has the copy leave them so, and the
blending below takes them as they are. Only text, of which the picture has no colour, is multiplied here.

`format` below is what `navigator.gpu.getPreferredCanvasFormat()` says, and not one that ends in `-srgb`. Colours are blended as they are then, which
is how browsers blend text. Otherwise light text on a dark ground gets fatter, dark text on a light one gets thinner, and `color` would have to be
made linear.

## The draw call

```js
export function createPipeline(device, format, code) {
  const module = device.createShaderModule({ code });
  const attributes = [
    ["float32x2", 0], // pos
    ["float32x2", 8], // size
    ["uint16x2", 16], // uv_pos
    ["uint16x2", 20], // uv_size
    ["unorm8x4", 24], // color
    ["uint32", 28], // flags
  ].map(([format, offset], shaderLocation) => ({ format, offset, shaderLocation }));
  const over = { srcFactor: "one", dstFactor: "one-minus-src-alpha" };
  return device.createRenderPipeline({
    layout: "auto",
    vertex: { module, buffers: [{ arrayStride: 32, stepMode: "instance", attributes }] },
    fragment: { module, targets: [{ format, blend: { color: over, alpha: over } }] },
    primitive: { topology: "triangle-strip" },
  });
}

// `screen` is a uniform buffer with the width and the height of what is drawn on. This has to be done anew after `Stamp.grow`.
export function createGroup(device, pipeline, screen, stamp) {
  const linear = device.createSampler({ magFilter: "linear", minFilter: "linear" });
  const resources = [{ buffer: screen }, ...stamp.textures.map((texture) => texture.createView()), linear];
  const entries = resources.map((resource, binding) => ({ binding, resource }));
  return device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries });
}

// `quads` is a buffer with what `Atlas::frame` has written.
export function drawQuads(pass, pipeline, group, quads, count) {
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, group);
  pass.setVertexBuffer(0, quads);
  pass.draw(4, count);
}
```

Call `Atlas::frame` first, and submit the pass after it. All copies into the textures are done by then, as a queue does things in the order they came
in.
