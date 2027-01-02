//! Breaking text into lines, and putting those below each other.

use crate::breaks::{Break, BreakKind, Breaks, SOFT_HYPHEN, is_line_break, is_space};
use crate::letters::{last_place_within, letter_end, letter_start};
use crate::{Extent, Measure, Rect};
#[cfg(feature = "alloc")]
use alloc::string::String;
#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use core::cell::OnceCell;
use core::convert::Infallible;
use core::iter::{self, FusedIterator};
use core::ops::{ControlFlow, Range};

/// Words measured one by one come to a little more or less than the whole line. Where there is so little room to spare, it is measured.
const CLOSE: f32 = 1.0;
const HYPHEN: &str = "-";

/// Where lines are in the room they have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    /// At the left.
    #[default]
    Start,
    /// In the middle.
    Center,
    /// At the right.
    End,
}

/// A part of a text in a style of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Run<S> {
    /// Which part, in bytes.
    pub range: Range<usize>,
    /// What it looks like.
    pub style: S,
    /// Room before it, unless it begins a line.
    pub before: f32,
    /// Room after it.
    pub after: f32,
}

impl<S> Run<S> {
    /// A part with no room around it.
    pub fn new(range: Range<usize>, style: S) -> Self {
        Self { range, style, before: 0.0, after: 0.0 }
    }
}

/// A text to be laid out.
pub struct Text<'a, M: Measure + ?Sized> {
    /// What it says.
    pub text: &'a str,
    /// The style of all that is in no run. No line is lower than one in this style.
    pub style: &'a M::Style,
    /// The parts in other styles, one after another. They must not overlap.
    pub runs: &'a [Run<M::Style>],
    /// What measures it.
    pub measure: &'a M,
}

impl<M: Measure + ?Sized> Clone for Text<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Measure + ?Sized> Copy for Text<'_, M> {}

/// How a line ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// There was no more room, and the text goes on in the next line.
    Wrap,
    /// There is a line break in the text.
    Break,
    /// The text ends.
    Text,
}

/// A line of laid-out text.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The part of the text in it, with the spaces and the line break at its end.
    pub range: Range<usize>,
    /// Which of the layout's pieces are in it.
    pub pieces: Range<usize>,
    /// How it ends.
    pub ending: Ending,
    /// Its left edge.
    pub x: f32,
    /// Its top edge.
    pub y: f32,
    /// How wide it is. Spaces at its end do not count if the text goes on in the next line.
    pub width: f32,
    /// How high it is.
    pub height: f32,
    /// What its letters stand on, from the top of the text.
    pub baseline: f32,
}

/// Something to be drawn: text in one style that is in one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// Which part of the text it is.
    pub range: Range<usize>,
    /// Which run it is in. Nothing if it is in the text's own style.
    pub run: Option<usize>,
    /// Which line it is in.
    pub line: usize,
    /// Where it begins.
    pub x: f32,
    /// What its letters stand on, from the top of the text.
    pub baseline: f32,
    /// How wide it is, with the room after it if its run has any.
    pub width: f32,
    /// Whether it is a hyphen that is not in the text, for a word broken at a soft hyphen.
    pub is_hyphen: bool,
}

impl Piece {
    /// What it says, as a part of the text that was laid out.
    pub fn text<'t>(&self, text: &'t str) -> &'t str {
        if self.is_hyphen { HYPHEN } else { text.get(self.range.clone()).unwrap_or_default() }
    }
}

/// How wide and how high laid-out text is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    /// The width of the widest line.
    pub width: f32,
    /// The height of all lines.
    pub height: f32,
}

/// The [`Piece`]s of one [`Line`] produced by [`Text::lay_out_with`].
pub struct Pieces<'a, M: Measure + ?Sized> {
    kind: PiecesKind<'a, M>,
}

enum PiecesKind<'a, M: Measure + ?Sized> {
    /// Single-style line: already measured, with at most one text piece and one soft hyphen.
    Plain { items: [Option<Piece>; 2], next: usize, remaining: usize },
    /// Styled line: walks the runs in the line without allocating.
    Styled {
        text: Text<'a, M>,
        start: usize,
        at: usize,
        end: usize,
        unbroken: usize,
        next_run: usize,
        line: usize,
        line_x: f32,
        x: f32,
        baseline: f32,
        hyphen: f32,
        last_run: Option<usize>,
        remaining: usize,
    },
}

impl<M: Measure + ?Sized> Iterator for Pieces<'_, M> {
    type Item = Piece;

    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.kind {
            PiecesKind::Plain { items, next, remaining } => {
                while let Some(slot) = items.get_mut(*next) {
                    *next = next.saturating_add(1);
                    if let Some(piece) = slot.take() {
                        *remaining = remaining.saturating_sub(1);
                        return Some(piece);
                    }
                }
                None
            }
            PiecesKind::Styled {
                text,
                start,
                at,
                end,
                unbroken,
                next_run,
                line,
                line_x,
                x,
                baseline,
                hyphen,
                last_run,
                remaining,
            } => {
                if *at < *unbroken {
                    while text.runs.get(*next_run).is_some_and(|run| run.range.end <= *at) {
                        *next_run = next_run.saturating_add(1);
                    }
                    let from = *at;
                    let (range, run, style, before, after) = match text.runs.get(*next_run) {
                        Some(r) if r.range.start <= from => {
                            *at = r.range.end.min(*unbroken);
                            let before = if from == r.range.start { r.before } else { 0.0 };
                            let after = if *at == r.range.end { r.after } else { 0.0 };
                            (from..*at, Some(*next_run), &r.style, before, after)
                        }
                        r => {
                            *at = r.map_or(*unbroken, |r| r.range.start.min(*unbroken));
                            (from..*at, None, text.style, 0.0, 0.0)
                        }
                    };
                    *x += if range.start > *start { before } else { 0.0 };
                    let width = text.measure.width(text.part(range.clone()), style) + after;
                    let piece = Piece {
                        range,
                        run,
                        line: *line,
                        x: *x + *line_x,
                        baseline: *baseline,
                        width,
                        is_hyphen: false,
                    };
                    *x += width;
                    *last_run = run;
                    *remaining = remaining.saturating_sub(1);
                    return Some(piece);
                }
                if *hyphen > 0.0 {
                    let width = *hyphen;
                    *hyphen = 0.0;
                    let piece = Piece {
                        range: *end..*end,
                        run: *last_run,
                        line: *line,
                        x: *x + *line_x,
                        baseline: *baseline,
                        width,
                        is_hyphen: true,
                    };
                    *x += width;
                    *remaining = remaining.saturating_sub(1);
                    return Some(piece);
                }
                None
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.len();
        (len, Some(len))
    }
}

impl<M: Measure + ?Sized> ExactSizeIterator for Pieces<'_, M> {
    fn len(&self) -> usize {
        match &self.kind {
            PiecesKind::Plain { remaining, .. } | PiecesKind::Styled { remaining, .. } => *remaining,
        }
    }
}

impl<M: Measure + ?Sized> FusedIterator for Pieces<'_, M> {}

/// Text that has been laid out.
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// The lines, from top to bottom. There is always one.
    pub lines: Vec<Line>,
    /// All there is to draw, in the order of the text.
    pub pieces: Vec<Piece>,
    /// The width of the widest line.
    pub width: f32,
    /// The height of all lines.
    pub height: f32,
}

#[cfg(feature = "alloc")]
impl Layout {
    /// The width of the widest line, with all spaces at the ends of lines.
    pub fn full_width(&self) -> f32 {
        let ends = self.pieces.iter().map(|piece| piece.x + piece.width);
        ends.fold(0.0, f32::max)
    }

    /// Moves lines that are at the left to where they are in their room, which is as wide as the widest line if there is none given.
    fn align(&mut self, room: Option<f32>, align: Align) {
        let share = align_share(align);
        if share == 0.0 {
            return;
        }
        let room = room.unwrap_or(self.width);
        for line in &mut self.lines {
            line.x = (room - line.width).max(0.0) * share;
            for piece in self.pieces.get_mut(line.pieces.clone()).unwrap_or_default() {
                piece.x += line.x;
            }
        }
    }
}

#[inline]
fn align_share(align: Align) -> f32 {
    match align {
        Align::Start => 0.0,
        Align::Center => 0.5,
        Align::End => 1.0,
    }
}

/// What is known about a line at the moment it ends.
#[derive(Clone, Copy)]
struct LineEnd {
    end: usize,
    ending: Ending,
    hyphen: f32,
    known_width: Option<f32>,
    trailing_space: Option<f32>,
    run_hint: usize,
}

/// Receives lines as they are laid out.
trait Sink<'a, M: Measure + ?Sized + 'a>
where
    M::Style: 'a,
{
    type Break;

    fn space(&self) -> &OnceCell<f32>;

    fn needs_last_line(&self, len: usize) -> bool;

    fn end_line(&mut self, text: Text<'a, M>, ended: LineEnd) -> ControlFlow<Self::Break>;
}

/// A layout that lines are being put into.
#[cfg(feature = "alloc")]
struct Page<'l> {
    layout: &'l mut Layout,
    room: Option<f32>,
    /// What a line takes that is all in the text's own style.
    own: Extent,
    /// How wide a single space is in that style, once it has been measured.
    space: OnceCell<f32>,
    last_end: usize,
    last_ending: Option<Ending>,
}

#[cfg(feature = "alloc")]
impl<'a, M: Measure + ?Sized + 'a> Sink<'a, M> for Page<'_>
where
    M::Style: 'a,
{
    type Break = Infallible;

    #[inline]
    fn space(&self) -> &OnceCell<f32> {
        &self.space
    }

    #[inline]
    fn needs_last_line(&self, len: usize) -> bool {
        self.last_ending.is_none_or(|ending| ending == Ending::Break || self.last_end < len)
    }

    #[inline]
    fn end_line(&mut self, text: Text<'a, M>, ended: LineEnd) -> ControlFlow<Self::Break> {
        let LineEnd { end, ending, hyphen, known_width, trailing_space, run_hint } = ended;
        let start = self.last_end;
        let unbroken = if ending == Ending::Break { text.unbroken(start..end) } else { end };
        let (line, first) = (self.layout.lines.len(), self.layout.pieces.len());
        let (mut x, mut extent) = (0.0, self.own);
        if text.runs.is_empty() {
            let baseline = self.layout.height + extent.above;
            if start < unbroken {
                let width = known_width.unwrap_or_else(|| text.measure.width(text.part(start..unbroken), text.style));
                self.layout.pieces.push(Piece {
                    range: start..unbroken,
                    run: None,
                    line,
                    x: 0.0,
                    baseline,
                    width,
                    is_hyphen: false,
                });
                x = width;
            }
            if hyphen > 0.0 {
                self.layout.pieces.push(Piece {
                    range: end..end,
                    run: None,
                    line,
                    x,
                    baseline,
                    width: hyphen,
                    is_hyphen: true,
                });
                x += hyphen;
            }
            let spaces =
                || trailing_space.unwrap_or_else(|| text.spaces_plain(text.trimmed(start..end)..unbroken, &self.space));
            let beyond = match (ending, self.room) {
                (Ending::Wrap, _) => spaces(),
                (_, Some(room)) if x > room => (x - room).min(spaces()),
                _ => 0.0,
            };
            let Layout { lines, pieces, width, height } = &mut *self.layout;
            let line_width = x - beyond;
            let line_height = extent.above + extent.below;
            lines.push(Line {
                range: start..end,
                pieces: first..pieces.len(),
                ending,
                x: 0.0,
                y: *height,
                width: line_width,
                height: line_height,
                baseline,
            });
            *height += line_height;
            *width = width.max(line_width);
            self.last_end = end;
            self.last_ending = Some(ending);
            return ControlFlow::Continue(());
        }
        for Part { range, run, style, before, after } in text.parts_from(start..unbroken, run_hint) {
            x += if range.start > start { before } else { 0.0 };
            if run.is_some() {
                extent = extent.and(text.measure.extent(style));
            }
            let width = text.measure.width(text.part(range.clone()), style) + after;
            self.layout.pieces.push(Piece { range, run, line, x, baseline: 0.0, width, is_hyphen: false });
            x += width;
        }
        if hyphen > 0.0 {
            let run = self.layout.pieces.last().and_then(|piece| piece.run);
            let (range, width) = (end..end, hyphen);
            self.layout.pieces.push(Piece { range, run, line, x, baseline: 0.0, width, is_hyphen: true });
            x += hyphen;
        }
        let spaces = || {
            trailing_space
                .unwrap_or_else(|| text.spaces_from(text.trimmed(start..end)..unbroken, start, &self.space, run_hint))
        };
        // Where the text goes on in the next line, spaces do not count at all. Elsewhere they do as long as there is room for them.
        let beyond = match (ending, self.room) {
            (Ending::Wrap, _) => spaces(),
            (_, Some(room)) if x > room => (x - room).min(spaces()),
            _ => 0.0,
        };
        let Layout { lines, pieces, width, height } = &mut *self.layout;
        let baseline = *height + extent.above;
        for piece in pieces.get_mut(first..).unwrap_or_default() {
            piece.baseline = baseline;
        }
        let line_width = x - beyond;
        let line_height = extent.above + extent.below;
        lines.push(Line {
            range: start..end,
            pieces: first..pieces.len(),
            ending,
            x: 0.0,
            y: *height,
            width: line_width,
            height: line_height,
            baseline,
        });
        *height += line_height;
        *width = width.max(line_width);
        self.last_end = end;
        self.last_ending = Some(ending);
        ControlFlow::Continue(())
    }
}

/// Streams lines and their pieces directly to a caller callback without allocating.
struct StreamSink<F> {
    room: Option<f32>,
    align_room: f32,
    share: f32,
    own: Extent,
    space: OnceCell<f32>,
    last_end: usize,
    last_ending: Option<Ending>,
    line_index: usize,
    piece_offset: usize,
    width: f32,
    height: f32,
    on_line: F,
}

impl<'a, M: Measure + ?Sized + 'a, B, F: FnMut(Line, Pieces<'a, M>) -> ControlFlow<B>> Sink<'a, M> for StreamSink<F>
where
    M::Style: 'a,
{
    type Break = B;

    #[inline]
    fn space(&self) -> &OnceCell<f32> {
        &self.space
    }

    #[inline]
    fn needs_last_line(&self, len: usize) -> bool {
        self.last_ending.is_none_or(|ending| ending == Ending::Break || self.last_end < len)
    }

    fn end_line(&mut self, text: Text<'a, M>, ended: LineEnd) -> ControlFlow<Self::Break> {
        let LineEnd { end, ending, hyphen, known_width, trailing_space, run_hint } = ended;
        let start = self.last_end;
        let unbroken = if ending == Ending::Break { text.unbroken(start..end) } else { end };
        let line_index = self.line_index;
        let first = self.piece_offset;

        let (x, extent, count, plain_width) = if text.runs.is_empty() {
            let (text_width, text_count) = if start < unbroken {
                (known_width.unwrap_or_else(|| text.measure.width(text.part(start..unbroken), text.style)), 1_usize)
            } else {
                (0.0, 0_usize)
            };
            let has_hyphen = hyphen > 0.0;
            let x = if has_hyphen { text_width + hyphen } else { text_width };
            (x, self.own, text_count.wrapping_add(usize::from(has_hyphen)), text_width)
        } else {
            let (mut x, mut extent, mut count) = (0.0_f32, self.own, 0_usize);
            for Part { range, run, style, before, after } in text.parts_from(start..unbroken, run_hint) {
                x += if range.start > start { before } else { 0.0 };
                if run.is_some() {
                    extent = extent.and(text.measure.extent(style));
                }
                x += text.measure.width(text.part(range), style) + after;
                count = count.saturating_add(1);
            }
            if hyphen > 0.0 {
                x += hyphen;
                count = count.saturating_add(1);
            }
            (x, extent, count, 0.0)
        };

        let spaces = || {
            trailing_space
                .unwrap_or_else(|| text.spaces_from(text.trimmed(start..end)..unbroken, start, &self.space, run_hint))
        };
        let beyond = match (ending, self.room) {
            (Ending::Wrap, _) => spaces(),
            (_, Some(room)) if x > room => (x - room).min(spaces()),
            _ => 0.0,
        };
        let line_width = x - beyond;
        let line_x = if self.share == 0.0 { 0.0 } else { (self.align_room - line_width).max(0.0) * self.share };
        let line_height = extent.above + extent.below;
        let baseline = self.height + extent.above;

        let pieces = if text.runs.is_empty() {
            let first_piece = (start < unbroken).then_some(Piece {
                range: start..unbroken,
                run: None,
                line: line_index,
                x: line_x,
                baseline,
                width: plain_width,
                is_hyphen: false,
            });
            let second_piece = (hyphen > 0.0).then_some(Piece {
                range: end..end,
                run: None,
                line: line_index,
                x: plain_width + line_x,
                baseline,
                width: hyphen,
                is_hyphen: true,
            });
            Pieces { kind: PiecesKind::Plain { items: [first_piece, second_piece], next: 0, remaining: count } }
        } else {
            Pieces {
                kind: PiecesKind::Styled {
                    text,
                    start,
                    at: start,
                    end,
                    unbroken,
                    next_run: advance_run(text.runs, run_hint, start),
                    line: line_index,
                    line_x,
                    x: 0.0,
                    baseline,
                    hyphen,
                    last_run: None,
                    remaining: count,
                },
            }
        };

        let line = Line {
            range: start..end,
            pieces: first..first.saturating_add(count),
            ending,
            x: line_x,
            y: self.height,
            width: line_width,
            height: line_height,
            baseline,
        };

        self.height += line_height;
        self.width = self.width.max(line_width);
        self.last_end = end;
        self.last_ending = Some(ending);
        self.line_index = self.line_index.saturating_add(1);
        self.piece_offset = first.saturating_add(count);

        (self.on_line)(line, pieces)
    }
}

/// Finds the widest line for unwrapped centered or right-aligned streaming layout without allocating.
struct MeasureWidthSink {
    space: OnceCell<f32>,
    last_end: usize,
    last_ending: Option<Ending>,
    width: f32,
}

impl<'a, M: Measure + ?Sized + 'a> Sink<'a, M> for MeasureWidthSink
where
    M::Style: 'a,
{
    type Break = Infallible;

    #[inline]
    fn space(&self) -> &OnceCell<f32> {
        &self.space
    }

    #[inline]
    fn needs_last_line(&self, len: usize) -> bool {
        self.last_ending.is_none_or(|ending| ending == Ending::Break || self.last_end < len)
    }

    fn end_line(&mut self, text: Text<'a, M>, ended: LineEnd) -> ControlFlow<Self::Break> {
        let LineEnd { end, ending, hyphen, known_width, run_hint, .. } = ended;
        let start = self.last_end;
        let unbroken = if ending == Ending::Break { text.unbroken(start..end) } else { end };
        let x = known_width.unwrap_or_else(|| text.width_from(start..unbroken, start, run_hint)) + hyphen;
        self.width = self.width.max(x);
        self.last_end = end;
        self.last_ending = Some(ending);
        ControlFlow::Continue(())
    }
}

#[inline]
fn advance_run<S>(runs: &[Run<S>], mut idx: usize, at: usize) -> usize {
    while runs.get(idx).is_some_and(|run| run.range.end <= at) {
        idx = idx.wrapping_add(1);
    }
    idx
}

/// What of a run is in some part of the text.
struct Part<'a, S> {
    range: Range<usize>,
    run: Option<usize>,
    style: &'a S,
    before: f32,
    after: f32,
}

impl<'a, M: Measure + ?Sized> Text<'a, M> {
    /// Text that is all in one style.
    pub fn new(text: &'a str, style: &'a M::Style, measure: &'a M) -> Self {
        Self { text, style, runs: &[], measure }
    }

    /// What a piece of the text looks like when it has been laid out.
    pub fn style_of(&self, piece: &Piece) -> &'a M::Style {
        piece.run.and_then(|run| self.runs.get(run)).map_or(self.style, |run| &run.style)
    }

    /// Lays the text out. Lines only end where the text says so if there is no `width`.
    ///
    /// A word that is longer than a line is broken between two letters.
    #[cfg(feature = "alloc")]
    pub fn lay_out(&self, width: Option<f32>, align: Align) -> Layout {
        let mut layout = Layout::default();
        self.lay_out_into(width, align, &mut layout);
        layout
    }

    /// Lays the text out in the place of what was laid out before. No memory is allocated if there is enough in that already.
    #[cfg(feature = "alloc")]
    pub fn lay_out_into(&self, width: Option<f32>, align: Align, layout: &mut Layout) {
        layout.lines.clear();
        layout.pieces.clear();
        (layout.width, layout.height) = (0.0, 0.0);
        let mut page = Page {
            layout,
            room: width,
            own: self.measure.extent(self.style),
            space: OnceCell::new(),
            last_end: 0,
            last_ending: None,
        };
        match self.lay_out_to(width, &mut page) {
            ControlFlow::Continue(()) => {}
            ControlFlow::Break(never) => match never {},
        }
        page.layout.align(width, align);
    }

    /// Lays the text out one line at a time without allocating, passing each [`Line`] and its [`Piece`]s to `on_line`.
    ///
    /// Return [`ControlFlow::Break`] to stop early (for instance once `line.y` passes a viewport, or a fixed buffer fills up).
    /// When all lines are visited, returns [`ControlFlow::Continue`] with the overall [`Size`].
    ///
    /// Lines and pieces are identical to those produced by `lay_out`. Without a `Layout` to hold pieces in memory, styled lines
    /// (`!self.runs.is_empty()`) measure their pieces again when iterated, and unwrapped centered or right-aligned text (`width: None`,
    /// `align != Align::Start`) makes an extra pass first to find the widest line.
    pub fn lay_out_with<B>(
        &self,
        width: Option<f32>,
        align: Align,
        on_line: impl FnMut(Line, Pieces<'a, M>) -> ControlFlow<B>,
    ) -> ControlFlow<B, Size> {
        let share = align_share(align);
        let align_room = match (width, share == 0.0) {
            (Some(room), _) => room,
            (None, true) => 0.0,
            (None, false) => {
                let mut measure =
                    MeasureWidthSink { space: OnceCell::new(), last_end: 0, last_ending: None, width: 0.0 };
                match self.lay_out_to(None, &mut measure) {
                    ControlFlow::Continue(()) => measure.width,
                    ControlFlow::Break(never) => match never {},
                }
            }
        };
        let mut sink = StreamSink {
            room: width,
            align_room,
            share,
            own: self.measure.extent(self.style),
            space: OnceCell::new(),
            last_end: 0,
            last_ending: None,
            line_index: 0,
            piece_offset: 0,
            width: 0.0,
            height: 0.0,
            on_line,
        };
        self.lay_out_to(width, &mut sink)?;
        ControlFlow::Continue(Size { width: sink.width, height: sink.height })
    }

    fn lay_out_to<S: Sink<'a, M>>(&self, width: Option<f32>, sink: &mut S) -> ControlFlow<S::Break> {
        match width {
            Some(room) => self.fill(room, sink)?,
            None => self.fill_endless(sink)?,
        }
        ControlFlow::Continue(())
    }

    /// How wide the longest word is: in less room than that, a word has to be broken.
    pub fn longest_word(&self) -> f32 {
        let (mut from, mut longest, mut run_idx) = (0_usize, 0.0_f32, 0_usize);
        let mut it = Breaks::new(self.text);
        while let Some(Break { shown, end, kind }) = it.next_break() {
            run_idx = advance_run(self.runs, run_idx, from);
            let (shown, hyphen) = match kind {
                BreakKind::SingleSpace | BreakKind::HardBreak | BreakKind::Plain => (shown, 0.0),
                BreakKind::Other => {
                    let s = self.trimmed(from..end);
                    let h = if s < end { 0.0 } else { self.hyphen_at_from(end, run_idx) };
                    (s, h)
                }
            };
            longest = longest.max(self.width_from(from..shown, from, run_idx) + hyphen);
            from = end;
        }
        longest
    }

    /// The boxes around a part of the text in a layout of it, one for each line.
    #[cfg(feature = "alloc")]
    pub fn boxes<'l>(&self, layout: &'l Layout, range: Range<usize>) -> impl Iterator<Item = Rect> + use<'a, 'l, M> {
        self.boxes_in(&layout.lines, &layout.pieces, range)
    }

    /// The boxes around a part of the text in lines and pieces laid out from it, one for each line.
    pub fn boxes_in<'l>(
        &self,
        lines: &'l [Line],
        pieces: &'l [Piece],
        range: Range<usize>,
    ) -> impl Iterator<Item = Rect> + use<'a, 'l, M> {
        let (text, first) = (*self, lines.partition_point(|line| line.range.end <= range.start));
        let Range { start, end } = range;
        let lines = lines.iter().skip(first).take_while(move |line| line.range.start < end);
        let boxes = lines.map(move |line| {
            let line_pieces = || pieces.get(line.pieces.clone()).unwrap_or_default().iter().filter(|p| !p.is_hyphen);
            // Nothing has to be measured where a run begins or ends.
            let from = line_pieces().find(|piece| piece.range.start == start).map(|piece| piece.x);
            let to = line_pieces().find(|piece| piece.range.end == end).map(|piece| piece.x + piece.width);
            let x_of = |at: usize| line.x + text.x_in(line, at.max(line.range.start).min(text.end_of(line)));
            let (from, to) = (from.unwrap_or_else(|| x_of(start)), to.unwrap_or_else(|| x_of(end)));
            Rect { x: from, y: line.y, w: to - from, h: line.height }
        });
        boxes.filter(|rect| rect.w > 0.0)
    }

    fn part(&self, range: Range<usize>) -> &'a str {
        self.text.get(range).unwrap_or_default()
    }

    /// Where the spaces and the line break at the end of a part begin.
    fn trimmed(&self, range: Range<usize>) -> usize {
        // That is a single space most often.
        if let Some([before, b' ']) = self.text.as_bytes().get(range.clone()).and_then(<[u8]>::last_chunk)
            && before.is_ascii_graphic()
        {
            return range.end.saturating_sub(1);
        }
        range.start.saturating_add(self.part(range).trim_end_matches(is_space).len())
    }

    /// The end of a part without its line break.
    fn unbroken(&self, range: Range<usize>) -> usize {
        match self.text.as_bytes().get(range.clone()) {
            Some([.., last]) if (*last as i8) >= (b' ' as i8) => range.end,
            Some([.., b'\r', b'\n']) => range.end.saturating_sub(2),
            Some([.., b'\n'..=b'\r']) => range.end.saturating_sub(1),
            _ => {
                let text = self.part(range.clone());
                let rest = text.strip_suffix(is_line_break).unwrap_or(text);
                range.start.saturating_add(rest.len())
            }
        }
    }

    /// Where what there is to see of a line ends, which is before its line break.
    pub(crate) fn end_of(&self, line: &Line) -> usize {
        self.unbroken(line.range.clone())
    }

    /// The parts of the text in different styles within a range, starting from a monotonic run cursor `start_run`.
    #[inline]
    fn parts_from(
        &self,
        range: Range<usize>,
        start_run: usize,
    ) -> impl Iterator<Item = Part<'a, M::Style>> + use<'a, M> {
        let (Self { style, runs, .. }, Range { start: mut at, end }) = (*self, range);
        let mut next = advance_run(runs, start_run, at);
        iter::from_fn(move || {
            if at >= end {
                return None;
            }
            next = advance_run(runs, next, at);
            let from = at;
            match runs.get(next) {
                Some(run) if run.range.start <= from => {
                    at = run.range.end.min(end);
                    let before = if from == run.range.start { run.before } else { 0.0 };
                    let after = if at == run.range.end { run.after } else { 0.0 };
                    Some(Part { range: from..at, run: Some(next), style: &run.style, before, after })
                }
                run => {
                    at = run.map_or(end, |run| run.range.start.min(end));
                    Some(Part { range: from..at, run: None, style, before: 0.0, after: 0.0 })
                }
            }
        })
    }

    /// Measures a part of the text in a line that begins at `start`.
    #[inline]
    fn width(&self, range: Range<usize>, start: usize) -> f32 {
        if range.is_empty() {
            return 0.0;
        }
        if self.runs.is_empty() {
            return self.measure.width(self.part(range), self.style);
        }
        let next = self.runs.partition_point(|run| run.range.end <= range.start);
        self.width_from(range, start, next)
    }

    /// Measures a part of the text in a line that begins at `start`, starting from monotonic run cursor `run_hint`.
    #[inline]
    fn width_from(&self, range: Range<usize>, start: usize, run_hint: usize) -> f32 {
        if range.is_empty() {
            return 0.0;
        }
        if self.runs.is_empty() {
            return self.measure.width(self.part(range), self.style);
        }
        let next = advance_run(self.runs, run_hint, range.start);
        match self.runs.get(next) {
            None => self.measure.width(self.part(range), self.style),
            Some(run) if range.end <= run.range.start => self.measure.width(self.part(range), self.style),
            Some(run) if run.range.start <= range.start && range.end <= run.range.end => {
                let before = if range.start == run.range.start && range.start > start { run.before } else { 0.0 };
                let after = if range.end == run.range.end { run.after } else { 0.0 };
                before + self.measure.width(self.part(range), &run.style) + after
            }
            Some(_) => self.width_from_multi(range, start, next),
        }
    }

    #[cold]
    #[inline(never)]
    fn width_from_multi(&self, range: Range<usize>, start: usize, run_hint: usize) -> f32 {
        let wide = |part: Part<'_, M::Style>| {
            let before = if part.range.start > start { part.before } else { 0.0 };
            before + self.measure.width(self.part(part.range), part.style) + part.after
        };
        self.parts_from(range, run_hint).map(wide).sum()
    }

    /// Measures spaces in single-style text.
    #[inline]
    fn spaces_plain(&self, range: Range<usize>, space: &OnceCell<f32>) -> f32 {
        if range.is_empty() {
            return 0.0;
        }
        if self.text.as_bytes().get(range.clone()) == Some(b" ") {
            return *space.get_or_init(|| self.measure.width(" ", self.style));
        }
        self.measure.width(self.part(range), self.style)
    }

    /// Measures the spaces after a word, using a monotonic run cursor `run_hint`.
    #[inline]
    fn spaces_from(&self, range: Range<usize>, start: usize, space: &OnceCell<f32>, run_hint: usize) -> f32 {
        if range.is_empty() {
            return 0.0;
        }
        if self.runs.is_empty() {
            return self.spaces_plain(range, space);
        }
        let is_usual = self.text.as_bytes().get(range.clone()) == Some(b" ");
        if is_usual {
            let r = advance_run(self.runs, run_hint, range.start);
            if self.runs.get(r).is_none_or(|run| run.range.start >= range.end) {
                return *space.get_or_init(|| self.measure.width(" ", self.style));
            }
        }
        self.width_from(range, start, run_hint)
    }

    /// What the hyphen takes that shows if the text is broken at a place, for single-style text.
    #[inline]
    fn hyphen_at_plain(&self, end: usize) -> f32 {
        if end >= self.text.len() || !self.part(0..end).ends_with(SOFT_HYPHEN) {
            return 0.0;
        }
        self.measure.width(HYPHEN, self.style)
    }

    /// What the hyphen takes that shows if the text is broken at a place, using monotonic run cursor `run_hint`.
    #[inline]
    fn hyphen_at_from(&self, end: usize, run_hint: usize) -> f32 {
        if end >= self.text.len() || !self.part(0..end).ends_with(SOFT_HYPHEN) {
            return 0.0;
        }
        let from = end.saturating_sub(SOFT_HYPHEN.len_utf8());
        if self.runs.is_empty() {
            return self.measure.width(HYPHEN, self.style);
        }
        self.parts_from(from..end, run_hint).map(|part| self.measure.width(HYPHEN, part.style)).sum()
    }

    #[cfg(test)]
    fn hyphen_at(&self, end: usize) -> f32 {
        let next = self.runs.partition_point(|run| run.range.end <= end.saturating_sub(SOFT_HYPHEN.len_utf8()));
        self.hyphen_at_from(end, next)
    }

    /// How far to the right a place in a line is. Letters are fitted to the one after them, so that one has a say in where it begins.
    pub(crate) fn x_in(&self, line: &Line, at: usize) -> f32 {
        let (start, end) = (line.range.start, self.end_of(line));
        if at <= start || at >= end {
            return self.width(start..at, start);
        }
        let end = letter_end(self.part(0..end), at);
        self.width(start..end, start) - self.width(at..end, start)
    }

    /// Ends lines only where the text has a line break.
    fn fill_endless<S: Sink<'a, M>>(&self, sink: &mut S) -> ControlFlow<S::Break> {
        // Hard breaks are `\n`..=`\r`, U+0085 (`C2 85`), U+2028 (`E2 80 A8`), and U+2029 (`E2 80 A9`), with `\r\n` as one.
        let bytes = self.text.as_bytes();
        let (mut at, mut line_start, mut run_hint) = (0_usize, 0_usize, 0_usize);
        while let Some(rest) = bytes.get(at..) {
            let skip = next_line_break_candidate(rest);
            at = at.wrapping_add(skip);
            match bytes.get(at..) {
                Some([b'\r', b'\n', ..]) => at = at.wrapping_add(2),
                Some([b'\n'..=b'\r', ..]) => at = at.wrapping_add(1),
                Some([0xC2, 0x85, ..]) => at = at.wrapping_add(2),
                Some([0xE2, 0x80, 0xA8 | 0xA9, ..]) => at = at.wrapping_add(3),
                Some([0xC2, ..]) => {
                    at = at.wrapping_add(2);
                    continue;
                }
                Some([0xE2, ..]) => {
                    at = at.wrapping_add(3);
                    continue;
                }
                Some([_, ..]) => {
                    at = at.wrapping_add(1);
                    continue;
                }
                _ => break,
            }
            if !self.runs.is_empty() {
                run_hint = advance_run(self.runs, run_hint, line_start);
            }
            sink.end_line(
                *self,
                LineEnd {
                    end: at,
                    ending: Ending::Break,
                    hyphen: 0.0,
                    known_width: None,
                    trailing_space: None,
                    run_hint,
                },
            )?;
            line_start = at;
        }
        if sink.needs_last_line(self.text.len()) {
            if !self.runs.is_empty() {
                run_hint = advance_run(self.runs, run_hint, line_start);
            }
            sink.end_line(
                *self,
                LineEnd {
                    end: self.text.len(),
                    ending: Ending::Text,
                    hyphen: 0.0,
                    known_width: None,
                    trailing_space: None,
                    run_hint,
                },
            )?;
        }
        ControlFlow::Continue(())
    }

    /// Puts as many words as there is room for into each line.
    fn fill<S: Sink<'a, M>>(&self, room: f32, sink: &mut S) -> ControlFlow<S::Break> {
        if self.runs.is_empty() { self.fill_plain(room, sink) } else { self.fill_runs(room, sink) }
    }

    /// Specialized single-style wrapping loop with no run tracking or binary searches.
    fn fill_plain<S: Sink<'a, M>>(&self, room: f32, sink: &mut S) -> ControlFlow<S::Break> {
        let (mut start, mut settled, mut taken, mut hyphened) = (0_usize, 0_usize, 0.0_f32, 0.0_f32);
        let (mut settled_known, mut settled_space) = (None, None);
        let mut cut_hint = 32_usize;
        let mut it = Breaks::new(self.text);
        while let Some(Break { shown: fast_shown, end, kind }) = it.next_break() {
            let (shown, hyphen) = match kind {
                BreakKind::SingleSpace | BreakKind::HardBreak | BreakKind::Plain => (fast_shown, 0.0),
                BreakKind::Other => {
                    let s = self.trimmed(settled..end);
                    let h = if s < end { 0.0 } else { self.hyphen_at_plain(end) };
                    (s, h)
                }
            };
            let mut word = if settled < shown {
                if shown.wrapping_sub(settled) > 256 {
                    let probe = letter_start(self.text, settled.wrapping_add(128));
                    let prefix_w = if probe > settled && probe < shown {
                        self.measure.width(self.part(settled..probe), self.style)
                    } else {
                        0.0
                    };
                    if prefix_w > room {
                        // Provably overflows `room` without measuring the full multi-hundred-byte word up front.
                        prefix_w
                    } else {
                        self.measure.width(self.part(settled..shown), self.style)
                    }
                } else {
                    self.measure.width(self.part(settled..shown), self.style)
                }
            } else {
                0.0
            };
            let mut wide = taken + word + hyphen;
            let mut full_line_width: Option<f32> = None;
            if settled > start && (wide - room).abs() < CLOSE {
                let w = self.measure.width(self.part(start..shown), self.style);
                full_line_width = Some(w);
                wide = w + hyphen;
            }
            let mut split_word = false;
            if shown > settled && wide > room {
                if settled > start {
                    sink.end_line(
                        *self,
                        LineEnd {
                            end: settled,
                            ending: Ending::Wrap,
                            hyphen: hyphened,
                            known_width: settled_known,
                            trailing_space: settled_space,
                            run_hint: 0,
                        },
                    )?;
                    (start, taken, full_line_width) = (settled, 0.0, None);
                }
                while word + hyphen > room {
                    let cut = self.letters_within_plain(start..shown, room, cut_hint).or_else(|| {
                        word = self.measure.width(self.part(start..shown), self.style);
                        (word + hyphen > room)
                            .then(|| self.letters_within_plain(start..shown, room - hyphen, cut_hint))
                            .flatten()
                    });
                    let Some((cut_at, cut_w)) = cut else { break };
                    split_word = true;
                    cut_hint = cut_at.wrapping_sub(start).max(1);
                    sink.end_line(
                        *self,
                        LineEnd {
                            end: cut_at,
                            ending: Ending::Wrap,
                            hyphen: 0.0,
                            known_width: cut_w,
                            trailing_space: Some(0.0),
                            run_hint: 0,
                        },
                    )?;
                    start = cut_at;
                }
            }
            match kind {
                BreakKind::SingleSpace => {
                    let sp = *sink.space().get_or_init(|| self.measure.width(" ", self.style));
                    let prev_settled = settled;
                    (settled, hyphened) = (end, 0.0);
                    taken += word + sp;
                    settled_known = None;
                    settled_space = (shown > prev_settled).then_some(sp);
                }
                BreakKind::Plain => {
                    let prev_settled = settled;
                    let is_single = prev_settled == start || split_word;
                    (settled, hyphened) = (end, 0.0);
                    taken += word;
                    settled_known = if is_single { Some(word) } else { full_line_width };
                    settled_space = (shown > prev_settled).then_some(0.0);
                }
                BreakKind::HardBreak => {
                    let known = if settled == start || split_word { Some(word) } else { full_line_width };
                    sink.end_line(
                        *self,
                        LineEnd {
                            end,
                            ending: Ending::Break,
                            hyphen: 0.0,
                            known_width: known,
                            trailing_space: Some(0.0),
                            run_hint: 0,
                        },
                    )?;
                    (start, settled, taken, hyphened, settled_known, settled_space) = (end, end, 0.0, 0.0, None, None);
                }
                BreakKind::Other => {
                    let unbroken = self.unbroken(shown..end);
                    let prev_settled = settled;
                    (settled, hyphened) = (end, hyphen);
                    if unbroken < end {
                        let known =
                            if (prev_settled == start || split_word) && shown == unbroken { Some(word) } else { None };
                        sink.end_line(
                            *self,
                            LineEnd {
                                end,
                                ending: Ending::Break,
                                hyphen: 0.0,
                                known_width: known,
                                trailing_space: None,
                                run_hint: 0,
                            },
                        )?;
                        (start, taken, settled_known, settled_space) = (end, 0.0, None, None);
                    } else {
                        let sp = self.spaces_plain(shown..unbroken, sink.space());
                        let is_single = (prev_settled == start || split_word) && shown == unbroken;
                        taken += word + sp;
                        settled_known = if is_single {
                            Some(word)
                        } else if shown == unbroken {
                            full_line_width
                        } else {
                            None
                        };
                        settled_space = (shown > prev_settled).then_some(sp);
                    }
                }
            }
        }
        if sink.needs_last_line(self.text.len()) {
            sink.end_line(
                *self,
                LineEnd {
                    end: self.text.len(),
                    ending: Ending::Text,
                    hyphen: 0.0,
                    known_width: settled_known,
                    trailing_space: settled_space,
                    run_hint: 0,
                },
            )?;
        }
        ControlFlow::Continue(())
    }

    /// Multi-style wrapping loop using monotonic run cursors instead of per-word binary searches.
    fn fill_runs<S: Sink<'a, M>>(&self, room: f32, sink: &mut S) -> ControlFlow<S::Break> {
        let (mut start, mut settled, mut taken, mut hyphened) = (0_usize, 0_usize, 0.0_f32, 0.0_f32);
        let (mut line_run, mut cur_run) = (0_usize, 0_usize);
        let mut settled_space: Option<f32> = None;
        let mut cut_hint = 32_usize;
        let mut it = Breaks::new(self.text);
        while let Some(Break { shown: fast_shown, end, kind }) = it.next_break() {
            cur_run = advance_run(self.runs, cur_run, settled);
            let (shown, hyphen) = match kind {
                BreakKind::SingleSpace | BreakKind::HardBreak | BreakKind::Plain => (fast_shown, 0.0),
                BreakKind::Other => {
                    let s = self.trimmed(settled..end);
                    let h = if s < end { 0.0 } else { self.hyphen_at_from(end, cur_run) };
                    (s, h)
                }
            };
            let mut word = self.width_from(settled..shown, start, cur_run);
            let mut wide = taken + word + hyphen;
            if settled > start && (wide - room).abs() < CLOSE {
                wide = self.width_from(start..shown, start, line_run) + hyphen;
            }
            if shown > settled && wide > room {
                if settled > start {
                    sink.end_line(
                        *self,
                        LineEnd {
                            end: settled,
                            ending: Ending::Wrap,
                            hyphen: hyphened,
                            known_width: None,
                            trailing_space: settled_space,
                            run_hint: line_run,
                        },
                    )?;
                    (start, taken, line_run) = (settled, 0.0, cur_run);
                    // A run that begins a line has no room before it.
                    word = self.width_from(start..shown, start, line_run);
                }
                while word + hyphen > room {
                    let cut = self.letters_within_runs(start..shown, room, cut_hint, line_run).or_else(|| {
                        word = self.width_from(start..shown, start, line_run);
                        (word + hyphen > room)
                            .then(|| self.letters_within_runs(start..shown, room - hyphen, cut_hint, line_run))
                            .flatten()
                    });
                    let Some(cut_at) = cut else { break };
                    cut_hint = cut_at.wrapping_sub(start).max(1);
                    sink.end_line(
                        *self,
                        LineEnd {
                            end: cut_at,
                            ending: Ending::Wrap,
                            hyphen: 0.0,
                            known_width: None,
                            trailing_space: Some(0.0),
                            run_hint: line_run,
                        },
                    )?;
                    start = cut_at;
                    line_run = advance_run(self.runs, line_run, start);
                }
            }
            match kind {
                BreakKind::SingleSpace => {
                    let sp_run = advance_run(self.runs, cur_run, shown);
                    let sp = if self.runs.get(sp_run).is_none_or(|run| run.range.start >= end) {
                        *sink.space().get_or_init(|| self.measure.width(" ", self.style))
                    } else {
                        self.width_from(shown..end, start, sp_run)
                    };
                    let prev_settled = settled;
                    (settled, hyphened) = (end, 0.0);
                    taken += word + sp;
                    settled_space = (shown > prev_settled).then_some(sp);
                }
                BreakKind::Plain => {
                    let prev_settled = settled;
                    (settled, hyphened) = (end, 0.0);
                    taken += word;
                    settled_space = (shown > prev_settled).then_some(0.0);
                }
                BreakKind::HardBreak => {
                    sink.end_line(
                        *self,
                        LineEnd {
                            end,
                            ending: Ending::Break,
                            hyphen: 0.0,
                            known_width: None,
                            trailing_space: Some(0.0),
                            run_hint: line_run,
                        },
                    )?;
                    (start, settled, taken, hyphened, settled_space) = (end, end, 0.0, 0.0, None);
                    line_run = advance_run(self.runs, cur_run, end);
                }
                BreakKind::Other => {
                    let unbroken = self.unbroken(shown..end);
                    let prev_settled = settled;
                    (settled, hyphened) = (end, hyphen);
                    if unbroken < end {
                        sink.end_line(
                            *self,
                            LineEnd {
                                end,
                                ending: Ending::Break,
                                hyphen: 0.0,
                                known_width: None,
                                trailing_space: None,
                                run_hint: line_run,
                            },
                        )?;
                        (start, taken, settled_space) = (end, 0.0, None);
                        line_run = advance_run(self.runs, cur_run, end);
                    } else {
                        let sp = self.spaces_from(shown..unbroken, start, sink.space(), cur_run);
                        taken += word + sp;
                        settled_space = (shown > prev_settled).then_some(sp);
                    }
                }
            }
        }
        if sink.needs_last_line(self.text.len()) {
            sink.end_line(
                *self,
                LineEnd {
                    end: self.text.len(),
                    ending: Ending::Text,
                    hyphen: 0.0,
                    known_width: None,
                    trailing_space: settled_space,
                    run_hint: line_run,
                },
            )?;
        }
        ControlFlow::Continue(())
    }

    /// Where a single-style word has to be broken for its first part to fit, returning `(cut_offset, exact_width_if_measured)`.
    #[inline]
    fn letters_within_plain(&self, word: Range<usize>, room: f32, hint: usize) -> Option<(usize, Option<f32>)> {
        let slice = self.part(word.clone());
        let (cut_len, cut_w) = last_place_within(slice, room, hint, |len| {
            self.measure.width(slice.get(..len).unwrap_or_default(), self.style)
        });
        let first = letter_end(self.text, word.start);
        let raw_cut = word.start.wrapping_add(cut_len);
        let (cut, known) = if raw_cut >= first && cut_len > 0 { (raw_cut, Some(cut_w)) } else { (first, None) };
        let is_all = || {
            letter_end(self.text, cut) >= word.end && self.measure.width(self.part(word.clone()), self.style) <= room
        };
        (cut < word.end && !is_all()).then_some((cut, known))
    }

    /// Where a styled word has to be broken for its first part to fit.
    #[inline]
    fn letters_within_runs(&self, word: Range<usize>, room: f32, hint: usize, run_hint: usize) -> Option<usize> {
        let slice = self.part(word.clone());
        let (cut_len, _) = last_place_within(slice, room, hint, |len| {
            self.width_from(word.start..word.start.wrapping_add(len), word.start, run_hint)
        });
        let cut = word.start.wrapping_add(cut_len).max(letter_end(self.text, word.start));
        let is_all =
            || letter_end(self.text, cut) >= word.end && self.width_from(word.clone(), word.start, run_hint) <= room;
        (cut < word.end && !is_all()).then_some(cut)
    }
}

/// Scans past bytes that cannot start any hard line break (`\n`..=`\r`, U+0085, U+2028, U+2029).
#[inline]
fn next_line_break_candidate(bytes: &[u8]) -> usize {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const MIN_SAFE: u64 = LO.wrapping_mul(0x0E);
    const NL_BASE: u64 = LO.wrapping_mul(0x0A);
    const NL_MASK: u64 = LO.wrapping_mul(0xFC);
    const UTF_MASK: u64 = LO.wrapping_mul(0xDF);
    const UTF_VAL: u64 = LO.wrapping_mul(0xC2);
    #[inline]
    fn swar_bad(w: u64) -> u64 {
        let t = (w | HI).wrapping_sub(NL_BASE);
        let z_nl = ((t & NL_MASK) ^ HI) | (w & HI);
        let is_nl = z_nl.wrapping_sub(LO) & !z_nl & HI;
        let z_utf = (w & UTF_MASK) ^ UTF_VAL;
        let is_utf = z_utf.wrapping_sub(LO) & !z_utf & HI;
        is_nl | is_utf
    }
    #[inline]
    fn safe(b: u8) -> bool {
        (b.wrapping_sub(b'\n') > 3) & ((b & 0xDF) != 0xC2)
    }
    let mut at = 0_usize;
    let (chunks8, rem8) = bytes.as_chunks::<8>();
    let (pairs, rem_one) = chunks8.as_chunks::<2>();
    for [c0, c1] in pairs {
        let w0 = u64::from_le_bytes(*c0);
        let w1 = u64::from_le_bytes(*c1);
        // Fast check: all 16 bytes in 0x0E..=0x7F cannot start any line break.
        if ((w0 | w0.wrapping_sub(MIN_SAFE) | w1 | w1.wrapping_sub(MIN_SAFE)) & HI) != 0 {
            let b0 = swar_bad(w0);
            if b0 != 0 {
                return at.wrapping_add((b0.trailing_zeros() >> 3) as usize);
            }
            let b1 = swar_bad(w1);
            if b1 != 0 {
                return at.wrapping_add(8).wrapping_add((b1.trailing_zeros() >> 3) as usize);
            }
        }
        at = at.wrapping_add(16);
    }
    if let Some(c0) = rem_one.first() {
        let w0 = u64::from_le_bytes(*c0);
        if ((w0 | w0.wrapping_sub(MIN_SAFE)) & HI) != 0 {
            let b0 = swar_bad(w0);
            if b0 != 0 {
                return at.wrapping_add((b0.trailing_zeros() >> 3) as usize);
            }
        }
        at = at.wrapping_add(8);
    }
    at.wrapping_add(rem8.iter().position(|&b| !safe(b)).unwrap_or(rem8.len()))
}

/// Where a line of text is cut to fit in `room` with `…` after it, as a byte offset.
///
/// Unlike `ellipsis`, this allocates nothing and measures the text and `…` separately, so kerning between the last letter and `…` is not
/// taken into account.
pub fn ellipsis_end<M: Measure + ?Sized>(text: &str, style: &M::Style, room: f32, measure: &M) -> usize {
    let dot = measure.width("…", style);
    // Without the last letter: the text is too long as it is.
    last_place_within(text, room, 32, |end| measure.width(text.get(..end).unwrap_or_default(), style) + dot).0
}

/// As much of a line of text as there is room for, ending in `…`. If not even one letter fits, that is all there is.
#[cfg(feature = "alloc")]
pub fn ellipsis<M: Measure + ?Sized>(text: &str, style: &M::Style, room: f32, measure: &M) -> String {
    let mut cut = String::new();
    ellipsis_into(text, style, room, measure, &mut cut);
    cut
}

/// The same as [`ellipsis`], in the place of what was in a string before. No memory is allocated if there is enough in that already.
#[cfg(feature = "alloc")]
pub fn ellipsis_into<M: Measure + ?Sized>(text: &str, style: &M::Style, room: f32, measure: &M, cut: &mut String) {
    cut.clear();
    cut.reserve(text.len().saturating_add('…'.len_utf8()));
    let mut last_built = usize::MAX;
    let (end, _) = last_place_within(text, room, 32, |end| {
        cut.clear();
        cut.push_str(text.get(..end).unwrap_or_default());
        cut.push('…');
        last_built = end;
        measure.width(cut, style)
    });
    if last_built != end {
        cut.clear();
        cut.push_str(text.get(..end).unwrap_or_default());
        cut.push('…');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Dice, Look, Typewriter};
    use crate::{Extent, breaks};
    use unicode_segmentation::UnicodeSegmentation;

    const PLAIN: Look = Look { wide: 1.0, high: 10.0 };

    fn collect_stream<M: Measure + ?Sized>(
        text: &Text<'_, M>,
        width: Option<f32>,
        align: Align,
    ) -> (Vec<Line>, Vec<Piece>, Size) {
        let (mut lines, mut pieces) = (Vec::new(), Vec::new());
        let size = match text.lay_out_with(width, align, |line, line_pieces| {
            assert_eq!(line_pieces.len(), line.pieces.len());
            for piece in line_pieces {
                pieces.push(piece);
            }
            lines.push(line);
            ControlFlow::<Infallible>::Continue(())
        }) {
            ControlFlow::Continue(size) => size,
            ControlFlow::Break(never) => match never {},
        };
        (lines, pieces, size)
    }

    fn lines(text: &str, width: f32) -> Vec<String> {
        let text = Text::new(text, &PLAIN, &Typewriter);
        let (lines, pieces, _) = collect_stream(&text, Some(width), Align::Start);
        lines.iter().map(|line| pieces[line.pieces.clone()].iter().map(|p| p.text(text.text)).collect()).collect()
    }

    #[test]
    fn words_go_to_the_next_line_when_there_is_no_room() {
        assert_eq!(lines("one two three", 7.0), ["one two ", "three"]);
        assert_eq!(lines("a well-known fact", 7.0), ["a well-", "known ", "fact"]);
        assert_eq!(lines("one\n\ntwo\n", 7.0), ["one", "", "two", ""]);
        assert_eq!(lines("", 7.0), [""]);
    }

    #[test]
    fn unwrapped_lines_end_only_at_hard_breaks() {
        // Includes non-break UTF-8 sequences starting with `0xC2` (`©`) and `0xE2` (`—`, `’`, ZWJ) alongside all hard breaks.
        let source = "a ©—’👩‍💻 b-c\r\n\r\x0b\x0c\u{85}\u{2028}\u{2029}\n";
        let (lines, pieces, _) = collect_stream(&Text::new(source, &PLAIN, &Typewriter), None, Align::Start);
        let parts: Vec<_> = lines.iter().map(|line| &source[line.range.clone()]).collect();
        assert_eq!(parts, ["a ©—’👩‍💻 b-c\r\n", "\r", "\x0b", "\x0c", "\u{85}", "\u{2028}", "\u{2029}", "\n", ""]);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].text(source), "a ©—’👩‍💻 b-c");
    }

    #[test]
    fn accents_on_the_last_letter_of_a_batch_stay_with_it() {
        for n in [32_usize, 96] {
            let first = format!("{}e\u{301}", "x".repeat(n.saturating_sub(1)));
            let source = format!("{first}🇺🇸");
            assert_eq!(lines(&source, n as f32), [first, "🇺🇸".to_owned()]);
        }
    }

    #[test]
    fn a_word_longer_than_a_line_is_broken_between_letters() {
        assert_eq!(lines("a abcdefgh ij", 3.0), ["a ", "abc", "def", "gh ", "ij"]);
        // Each of these is a single letter, and is never broken.
        assert_eq!(lines("👩\u{200d}💻🇺🇸👍🏽", 1.0), ["👩\u{200d}💻", "🇺🇸", "👍🏽"]);
        assert_eq!(lines("ab", 0.0), ["a", "b"]);
    }

    #[test]
    fn a_soft_hyphen_shows_only_where_a_word_is_broken() {
        assert_eq!(lines("ex\u{ad}ample", 20.0), ["ex\u{ad}ample"]);
        assert_eq!(lines("an ex\u{ad}ample", 6.0), ["an ex\u{ad}-", "ample"]);
        // There is room for the letters, but not for the hyphen.
        assert_eq!(lines("an ex\u{ad}ample", 5.0), ["an ", "ex\u{ad}-", "ample"]);
        assert_eq!(lines("word\u{ad}play", 2.0), ["wo", "r", "d\u{ad}-", "pl", "ay"]);
    }

    #[test]
    fn lines_are_aligned_without_the_spaces_they_end_in() {
        let text = Text::new("one two", &PLAIN, &Typewriter);
        for (align, x) in [(Align::Start, 0.0), (Align::Center, 1.0), (Align::End, 2.0)] {
            let (_, pieces, size) = collect_stream(&text, Some(5.0), align);
            assert_eq!(pieces.iter().map(|piece| (piece.x, piece.baseline)).collect::<Vec<_>>(), [(x, 8.0), (x, 18.0)]);
            assert_eq!((size.width, size.height), (3.0, 20.0));
            #[cfg(feature = "alloc")]
            {
                let layout = text.lay_out(Some(5.0), align);
                assert_eq!((layout.width, layout.height, layout.full_width()), (3.0, 20.0, 4.0 + x));
            }
        }
        // At the end of the text they do count, as something may follow it.
        assert_eq!(collect_stream(&Text::new("one: ", &PLAIN, &Typewriter), None, Align::Start).2.width, 5.0);
    }

    #[test]
    fn runs_have_styles_and_room_of_their_own() {
        let wide = Look { wide: 2.0, high: 10.0 };
        let runs = [Run { before: 3.0, after: 4.0, ..Run::new(2..4, wide) }];
        let text = Text { runs: &runs, ..Text::new("a bb cc", &PLAIN, &Typewriter) };
        let (lines, pieces, _) = collect_stream(&text, None, Align::Start);
        let places: Vec<_> = pieces.iter().map(|p| (p.text(text.text), p.run, p.x, p.width)).collect();
        assert_eq!(places, [("a ", None, 0.0, 2.0), ("bb", Some(0), 5.0, 8.0), (" cc", None, 13.0, 3.0)]);
        assert_eq!(
            text.boxes_in(&lines, &pieces, 2..4).collect::<Vec<_>>(),
            [Rect { x: 5.0, y: 0.0, w: 8.0, h: 10.0 }]
        );
        assert_eq!(
            text.boxes_in(&lines, &pieces, 1..3).collect::<Vec<_>>(),
            [Rect { x: 1.0, y: 0.0, w: 6.0, h: 10.0 }]
        );
        // At the start of a line there is no room before it.
        let (lines, pieces, _) = collect_stream(&text, Some(9.0), Align::Start);
        assert_eq!((lines.len(), pieces[1].x), (3, 0.0));
        assert_eq!(text.longest_word(), 8.0);
    }

    #[test]
    fn a_run_across_lines_keeps_its_index_and_only_its_outer_padding() {
        let runs =
            [Run::new(0..1, PLAIN), Run { before: 1.0, after: 1.0, ..Run::new(1..7, PLAIN) }, Run::new(7..8, PLAIN)];
        let text = Text { runs: &runs, ..Text::new("abcdefgh", &PLAIN, &Typewriter) };
        let (_, pieces, _) = collect_stream(&text, Some(4.0), Align::Start);
        let parts: Vec<_> = pieces.iter().map(|p| (p.run, p.text(text.text), p.x, p.width)).collect();
        assert_eq!(
            parts,
            [
                (Some(0), "a", 0.0, 1.0),
                (Some(1), "bc", 2.0, 2.0),
                (Some(1), "def", 0.0, 3.0),
                (Some(1), "g", 0.0, 2.0),
                (Some(2), "h", 2.0, 1.0),
            ]
        );
    }

    #[test]
    fn a_picture_in_a_line_makes_room_for_itself() {
        let runs = [Run::new(3..6, Look { wide: 30.0, high: 40.0 })];
        let text = Text { runs: &runs, ..Text::new("up \u{fffc} down", &PLAIN, &Typewriter) };
        let (lines, pieces, size) = collect_stream(&text, None, Align::Start);
        assert_eq!((size.width, size.height, lines[0].baseline), (38.0, 40.0, 32.0));
        assert_eq!(pieces[2].x, 33.0);
    }

    #[test]
    fn an_ellipsis_takes_the_place_of_what_does_not_fit() {
        for (room, cut) in [(6.0, "Über…"), (5.0, "Über…"), (4.0, "Übe…"), (2.0, "Ü…"), (1.0, "…"), (0.0, "…")]
        {
            let end = ellipsis_end("Übers", &PLAIN, room, &Typewriter);
            assert_eq!(format!("{}…", &"Übers"[..end]), cut, "{room}");
            #[cfg(feature = "alloc")]
            assert_eq!(ellipsis("Übers", &PLAIN, room, &Typewriter), cut, "{room}");
        }
        let end = ellipsis_end("👩\u{200d}💻👍🏽!", &PLAIN, 2.0, &Typewriter);
        assert_eq!(format!("{}…", &"👩\u{200d}💻👍🏽!"[..end]), "👩\u{200d}💻…");
        #[cfg(feature = "alloc")]
        assert_eq!(ellipsis("👩\u{200d}💻👍🏽!", &PLAIN, 2.0, &Typewriter), "👩\u{200d}💻…");
    }

    #[test]
    fn streaming_can_stop_early_without_measuring_the_rest() {
        struct Counting(core::cell::Cell<usize>);
        impl Measure for Counting {
            type Style = ();
            fn width(&self, text: &str, _: &()) -> f32 {
                self.0.set(self.0.get().saturating_add(1));
                text.chars().count() as f32
            }
            fn extent(&self, _: &()) -> Extent {
                Extent { above: 8.0, below: 2.0 }
            }
        }
        let source = "word ".repeat(200);
        let measure = Counting(core::cell::Cell::new(0));
        let text = Text::new(&source, &(), &measure);
        let mut seen = 0_usize;
        let stopped = text.lay_out_with(Some(10.0), Align::Start, |line, pieces| {
            seen = seen.saturating_add(1);
            assert_eq!(pieces.count(), 1);
            if line.y >= 10.0 { ControlFlow::Break(seen) } else { ControlFlow::Continue(()) }
        });
        assert_eq!(stopped, ControlFlow::Break(2));
        assert!(measure.0.get() < 30, "measured too much after breaking early: {}", measure.0.get());
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn streaming_matches_lay_out_across_styles_widths_and_alignments() {
        let source = "An ex\u{ad}ample with some styled runs, a verylongunbrokenword, and\nmultiple\r\nlines.\n";
        let runs = [
            Run { before: 2.0, after: 1.5, ..Run::new(3..14, Look { wide: 1.5, high: 14.0 }) },
            Run::new(20..31, Look { wide: 0.75, high: 8.0 }),
            Run { before: 1.0, after: 2.0, ..Run::new(36..48, Look { wide: 1.25, high: 12.0 }) },
        ];
        for runs_slice in [&[][..], &runs[..]] {
            let text = Text { runs: runs_slice, ..Text::new(source, &PLAIN, &Typewriter) };
            for width in [None, Some(0.0), Some(6.0), Some(15.0), Some(80.0)] {
                for align in [Align::Start, Align::Center, Align::End] {
                    let layout = text.lay_out(width, align);
                    let (lines, pieces, size) = collect_stream(&text, width, align);
                    assert_eq!(lines, layout.lines, "lines differ: w={width:?} align={align:?}");
                    assert_eq!(pieces, layout.pieces, "pieces differ: w={width:?} align={align:?}");
                    assert_eq!(size, Size { width: layout.width, height: layout.height });
                    assert_eq!(
                        text.boxes_in(&lines, &pieces, 5..40).collect::<Vec<_>>(),
                        text.boxes(&layout, 5..40).collect::<Vec<_>>()
                    );
                }
            }
        }
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn closures_measure_as_well_as_a_type_does() {
        let measure = crate::MeasureWith::new(
            |text: &str, style: &Look| Typewriter.width(text, style),
            |style: &Look| Typewriter.extent(style),
        );
        let large = Look { wide: 2.0, high: 14.0 };
        let runs = [Run::new(4..13, large)];
        let text = Text { runs: &runs, ..Text::new("one ex\u{ad}ample more", &PLAIN, &measure) };
        let layout = text.lay_out(Some(10.0), Align::End);
        let typed = Text { runs: &runs, ..Text::new(text.text, &PLAIN, &Typewriter) };
        assert_eq!(layout, typed.lay_out(Some(10.0), Align::End));

        // A hyphen looks like the word that it is in.
        let looks: Vec<_> = layout.pieces.iter().map(|piece| (piece.text(text.text), *text.style_of(piece))).collect();
        assert_eq!(
            looks,
            [("one ", PLAIN), ("ex\u{ad}", large), ("-", large), ("ample", large), (" ", PLAIN), ("more", PLAIN)]
        );
    }

    #[test]
    fn a_font_is_in_the_middle_of_its_line() {
        assert_eq!(Extent::of_font(8.0, 2.0, 20.0), Extent { above: 13.0, below: 7.0 });
    }

    /// Whatever the text and the room, nothing is lost, nothing sticks out, and no line is shorter than it has to be.
    #[test]
    fn any_text_fits_into_any_room() {
        const PARTS: [&str; 16] = [
            "a",
            "word",
            " ",
            "  ",
            "-",
            "—",
            "\n",
            "\r\n",
            "👩\u{200d}💻",
            "🇺🇸",
            "\u{ad}",
            "\u{a0}",
            "(x),",
            "$5",
            "and/or",
            "e\u{301}",
        ];
        let mut dice = Dice(7);
        for _ in 0..5_000 {
            let source: String = (0..dice.roll(14)).map(|_| PARTS[dice.roll(PARTS.len())]).collect();
            let (text, room) = (Text::new(&source, &PLAIN, &Typewriter), dice.roll(12) as f32);
            let (lines, _, _) = collect_stream(&text, Some(room), Align::Start);
            let letters: Vec<usize> = source.grapheme_indices(true).map(|(at, _)| at).chain([source.len()]).collect();
            let all: Vec<usize> = breaks(&source).collect();
            assert_eq!(lines.first().map(|line| line.range.start), Some(0));
            assert_eq!(lines.last().map(|line| line.range.end), Some(source.len()));
            for (line, next) in lines.iter().zip(lines.iter().skip(1)) {
                assert_eq!(line.range.end, next.range.start, "{source:?} in {room}");
                assert!(letters.contains(&line.range.end), "{source:?} in {room}");
                if line.ending == Ending::Wrap {
                    // The next word would not have fitted, or the word was longer than a line.
                    let word = all.iter().copied().find(|end| *end > line.range.end).unwrap();
                    let with =
                        text.width(line.range.start..text.trimmed(line.range.start..word), 0) + text.hyphen_at(word);
                    assert!(with > room, "{source:?} in {room}");
                    assert!(all.contains(&line.range.end) || line.width <= room.max(1.0), "{source:?} in {room}");
                }
            }
            for line in &lines {
                let seen = line.range.start..text.trimmed(line.range.clone());
                let is_one_letter = letters.iter().filter(|at| seen.contains(at)).count() <= 1;
                assert!(line.width <= room || is_one_letter, "{source:?} in {room}: {line:?}");
            }
        }
    }
}
