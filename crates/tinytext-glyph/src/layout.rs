//! What [`tinytext_layout`] wants to know of text, and how what it has laid out is drawn.

use crate::{Painter, Style};
use core::borrow::Borrow;
use tinytext_layout::{Extent, Measure, Piece, Text};

/// Measures text for a layout.
///
/// ```
/// use core::ops::ControlFlow;
/// use tinytext_glyph::{Font, Fonts, Style};
/// use tinytext_layout::{Align, Run, Text};
///
/// let name = Style { font: Font::InterSemiBold { tnum: false }, size: 14.0, leading: 20.0, color: 0xffff_ffff };
/// let change = Style { font: Font::InterRegular { tnum: true }, color: 0xff50_c878, ..name };
/// let runs = [Run::new(4..11, change)];
/// let text = Text { runs: &runs, ..Text::new("AAPL +1.46% 🚀", &name, &Fonts) };
///
/// // In a frame, `Painter::pieces` draws these.
/// let mut ends = Vec::new();
/// let _ = text.lay_out_with(Some(300.0), Align::Start, |_, pieces| {
///     ends.extend(pieces.map(|piece| (piece.text(text.text), piece.x + piece.width)));
///     ControlFlow::<()>::Continue(())
/// });
/// assert_eq!(ends[0], ("AAPL", name.width("AAPL")));
/// assert_eq!(ends[1], (" +1.46%", name.width("AAPL") + change.width(" +1.46%")));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fonts;

impl Measure for Fonts {
    type Style = Style;

    fn width(&self, text: &str, style: &Style) -> f32 {
        style.width(text)
    }

    fn extent(&self, style: &Style) -> Extent {
        Extent::of_font(style.ascent(), style.descent(), style.leading)
    }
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
}
