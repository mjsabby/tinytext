//! Turns text into quads, one for each letter, which the GPU draws all at once.

use crate::atlas::{Atlas, AtlasKind, BORDER, Found, GlyphBackend, LARGEST_TEXT, RasterMetrics, size_in_atlas};
use crate::router::{Cluster, FontFace, Style, UNITS_PER_EM, clusters};
use core::borrow::Borrow;
use tinytext_layout::{Measure, Piece, Text};

/// Set in [`GlyphQuad::flags`] if the letter is in the picture with colours.
pub const IS_COLOR: u32 = 1;

/// A letter on the screen and where it is in its picture, all in pixels. It is 32 bytes, just as the GPU reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlyphQuad {
    /// Its top-left corner.
    pub pos: [f32; 2],
    /// Its width and height.
    pub size: [f32; 2],
    /// Its top-left corner in the picture.
    pub uv_pos: [u16; 2],
    /// Its width and height in the picture.
    pub uv_size: [u16; 2],
    /// Its colour, as in [`Style::color`].
    pub color: u32,
    /// [`IS_COLOR`], or nothing.
    pub flags: u32,
}

const _: () = assert!(size_of::<GlyphQuad>() == 32);

impl GlyphQuad {
    /// As bytes, in the order that the GPU reads them in.
    pub fn to_bytes(self) -> [u8; 32] {
        let [[x, y], [w, h]] = [self.pos, self.size].map(|pair| pair.map(f32::to_bits));
        let [uv_pos, uv_size] = [self.uv_pos, self.uv_size].map(|[x, y]| u32::from(x) | u32::from(y) << 16);
        let mut bytes = [0; 32];
        for (to, word) in bytes.chunks_mut(4).zip([x, y, w, h, uv_pos, uv_size, self.color, self.flags]) {
            to.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }
}

/// What came of a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// How many quads there are. If that is more than there was room for, the rest is not there: draw again with room for as many.
    pub quads: usize,
    /// How many letters are not there because all that are seen at once do not fit into the pictures. Larger ones would help.
    pub left_out: usize,
}

impl<const GLYPHS: usize> Atlas<GLYPHS> {
    /// Puts all text of a frame into quads, from the first on. `scale` is how many pixels there are to each unit of the layout.
    ///
    /// `draw` says what there is, and has to say the same if it is called a second time. It is if a picture was full: that one is emptied, and the
    /// frame begun anew, as letters from before would be somewhere else by now. This happens once at most. What does not fit then is left out.
    pub fn frame(
        &mut self,
        backend: &mut dyn GlyphBackend,
        scale: f32,
        quads: &mut [GlyphQuad],
        mut draw: impl FnMut(&mut Painter<'_, GLYPHS>),
    ) -> Drawn {
        let mut pass = |atlas: &mut Self| {
            let mut painter =
                Painter { atlas, backend: &mut *backend, scale, quads: &mut *quads, drawn: Drawn::default() };
            draw(&mut painter);
            painter.drawn
        };
        let drawn = pass(self);
        if !self.clear_full() {
            return drawn;
        }
        let drawn = pass(self);
        self.forgive_full();
        drawn
    }
}

/// Puts text into the quads of a frame. See [`Atlas::frame`].
pub struct Painter<'f, const GLYPHS: usize> {
    atlas: &'f mut Atlas<GLYPHS>,
    backend: &'f mut dyn GlyphBackend,
    scale: f32,
    quads: &'f mut [GlyphQuad],
    drawn: Drawn,
}

impl<const GLYPHS: usize> Painter<'_, GLYPHS> {
    /// Draws pieces of a text that has been laid out, with the corner of the layout at `x` and `y`.
    pub fn pieces<M: Measure<Style = Style> + ?Sized>(
        &mut self,
        text: &Text<'_, M>,
        pieces: impl IntoIterator<Item = impl Borrow<Piece>>,
        x: f32,
        y: f32,
    ) {
        for piece in pieces {
            let piece: &Piece = piece.borrow();
            let style = piece.run.and_then(|run| text.runs.get(run)).map_or(text.style, |run| &run.style);
            self.text(piece.text(text.text), style, x + piece.x, y + piece.baseline);
        }
    }

    /// Draws text in one style, from `x` on and standing on `baseline`.
    pub fn text(&mut self, text: &str, style: &Style, x: f32, baseline: f32) {
        let (size, mut units) = (style.size * self.scale, 0_i32);
        for cluster in clusters(text, style.font) {
            let pen = x * self.scale + units as f32 * size / UNITS_PER_EM;
            units = units.saturating_add(cluster.advance);
            if cluster.is_blank {
                continue;
            }
            let drawn_size = size_in_atlas(cluster.face, size);
            match self.atlas.find(&cluster, drawn_size, self.backend) {
                Found::Drawn(found) => {
                    let quad = place(&cluster, &found, [pen, baseline * self.scale], size, drawn_size);
                    if let Some(to) = self.quads.get_mut(self.drawn.quads) {
                        *to = GlyphQuad { color: style.color, ..quad };
                    }
                    self.drawn.quads = self.drawn.quads.saturating_add(1);
                }
                Found::Missing => {}
                Found::NoRoom => self.drawn.left_out = self.drawn.left_out.saturating_add(1),
            }
        }
    }
}

/// Where a letter goes that is `size` large, and was drawn with another size into its picture.
fn place(
    cluster: &Cluster<'_>,
    found: &RasterMetrics,
    [pen, baseline]: [f32; 2],
    size: f32,
    drawn_size: u16,
) -> GlyphQuad {
    let (slot, drawn_size) = (found.slot, f32::from(drawn_size));
    let [w, h] = [slot.w, slot.h].map(|side| side.saturating_sub(BORDER.saturating_mul(2)));
    let [wide, high, left, above] =
        [f32::from(w), f32::from(h), f32::from(found.bearing_x), f32::from(found.bearing_y)];
    let (pos, size) = if cluster.face == FontFace::Emoji {
        // In the middle of its room, and no wider than that.
        let (share, room) = (size / drawn_size, cluster.advance as f32 * size / UNITS_PER_EM);
        let fitted = if wide * share > room { room / wide } else { share };
        let middle = baseline - (above - high / 2.0) * share;
        ([pen + (room - wide * fitted) / 2.0, middle - high * fitted / 2.0], [wide * fitted, high * fitted])
    } else {
        // Pixel for pixel, unless it is larger than anything is drawn.
        let share = if size > LARGEST_TEXT.into() { size / drawn_size } else { 1.0 };
        ([whole(pen) + left * share, whole(baseline) - above * share], [wide * share, high * share])
    };
    GlyphQuad {
        pos: pos.map(whole),
        size,
        uv_pos: [slot.x, slot.y].map(|at| at.saturating_add(BORDER)),
        uv_size: [w, h],
        color: 0,
        flags: if slot.kind == AtlasKind::ColorRgba { IS_COLOR } else { 0 },
    }
}

/// The nearest whole pixel.
fn whole(at: f32) -> f32 {
    (at + if at < 0.0 { -0.5 } else { 0.5 }) as i32 as f32
}
