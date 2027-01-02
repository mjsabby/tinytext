//! Text that is being edited.

use crate::breaks::is_line_break;
use crate::letters::{last_place, letter_end, letter_start, words_from};
use crate::{Align, Ending, Layout, Line, Measure, Point, Rect, Text};
use alloc::borrow::ToOwned;
use alloc::string::String;
use core::ops::Range;

/// Where the caret goes from where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// By a letter.
    Left,
    /// By a letter.
    Right,
    /// To where a word begins.
    WordLeft,
    /// To where a word ends.
    WordRight,
    /// To the line above, as far to the right as it was when it began to go up and down.
    Up,
    /// To the line below, likewise.
    Down,
    /// To the start of the line.
    LineStart,
    /// To the end of the line.
    LineEnd,
    /// To the start of the text.
    TextStart,
    /// To the end of the text.
    TextEnd,
}

/// What a press at a point selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Nothing: the caret goes there.
    Place,
    /// The word there, as for a double click.
    Word,
    /// Everything between two line breaks, as for a triple click.
    Line,
    /// From what was selected first up to there, as for a click with the Shift key.
    UpTo,
    /// The same as the pointer is dragged: by the word or by the line, if that is how it began.
    Drag,
}

/// What goes if nothing is selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erase {
    /// The letter before the caret. Of a letter with an accent it is the accent.
    Before,
    /// Back to where a word begins.
    WordBefore,
    /// The letter after the caret.
    After,
    /// Up to where the next word begins.
    WordAfter,
}

/// A place between two letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Caret {
    at: usize,
    /// Whether it belongs to the letter before it. Where a line is broken, it is at the end of that then, and not at the start of the next.
    after: bool,
}

/// What a selection grows by.
#[derive(Clone, Copy, Debug)]
enum Grain {
    Letter,
    /// Whole words, or whole lines, starting with what is in between these.
    Word([Caret; 2]),
    Line([Caret; 2]),
}

/// A text with a caret and a selection, all in one style. With every change, the paragraphs that it is in are laid out anew.
///
/// Places in it are byte offsets, and boxes are from its top-left corner.
///
/// ```
/// # use tinytext_layout::{Editor, Erase, Extent, Measure, Motion};
/// # struct Terminal;
/// # impl Measure for Terminal {
/// #     type Style = ();
/// #     fn width(&self, text: &str, _: &()) -> f32 { text.chars().count() as f32 }
/// #     fn extent(&self, _: &()) -> Extent { Extent { above: 1.0, below: 0.0 } }
/// # }
/// let mut editor = Editor::new(Terminal, ());
/// editor.insert("hello brave world");
/// editor.go(Motion::WordLeft, false);
/// editor.erase(Erase::WordBefore);
/// assert_eq!(editor.text(), "hello world");
/// editor.go(Motion::LineEnd, true);
/// assert_eq!(editor.selected_text(), Some("world"));
/// ```
pub struct Editor<M: Measure> {
    measure: M,
    style: M::Style,
    text: String,
    width: Option<f32>,
    layout: Layout,
    composed: Option<Range<usize>>,
    has_caret: bool,
    anchor: Caret,
    focus: Caret,
    grain: Grain,
    /// How far to the right the caret wants to be while it goes up and down.
    goal: Option<f32>,
    version: u64,
    /// Where paragraphs are laid out anew before they go into the layout. It is kept for its memory.
    spare: Layout,
}

impl<M: Measure> Editor<M> {
    /// One without any text.
    pub fn new(measure: M, style: M::Style) -> Self {
        let mut editor = Self {
            measure,
            style,
            text: String::new(),
            width: None,
            layout: Layout::default(),
            composed: None,
            has_caret: true,
            anchor: Caret::default(),
            focus: Caret::default(),
            grain: Grain::Letter,
            goal: None,
            version: 0,
            spare: Layout::default(),
        };
        editor.refresh();
        editor
    }

    /// All of the text, with what is being composed in it.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text as it is laid out.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Where the selection began, and where the caret is.
    pub fn selection(&self) -> (usize, usize) {
        (self.anchor.at, self.focus.at)
    }

    /// What is selected, if that is anything. While something is being composed, nothing is.
    pub fn selected_text(&self) -> Option<&str> {
        (!self.is_collapsed() && self.composed.is_none()).then(|| self.text.get(self.range())).flatten()
    }

    /// What an input method is still composing. It is in the text only for as long as that takes.
    pub fn composed(&self) -> Option<Range<usize>> {
        self.composed.clone()
    }

    /// Another number whenever there is something else to be drawn.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Replaces all of the text. The selection stays where it is as far as there is text.
    pub fn set_text(&mut self, text: &str) {
        text.clone_into(&mut self.text);
        (self.composed, self.has_caret) = (None, true);
        self.refresh();
    }

    /// Has lines broken to fit into a width, or only where the text says so.
    pub fn set_width(&mut self, width: Option<f32>) {
        self.width = width;
        self.refresh();
    }

    /// Selects from one place to another, where the caret is then. Does nothing if either is inside a character.
    pub fn select(&mut self, from: usize, to: usize) {
        if self.text.is_char_boundary(from) && self.text.is_char_boundary(to) {
            self.set([self.place_of(from), self.place_of(to)], Grain::Letter);
        }
    }

    /// Selects with the pointer.
    pub fn select_at(&mut self, at: Point, pick: Pick) {
        match (pick, self.grain) {
            (Pick::Place, _) => self.set_caret(self.caret_near(at)),
            (Pick::Word, _) => {
                let word @ [start, end] = self.word_near(at);
                // There is none after the last line break.
                self.set(word, if start == end { Grain::Letter } else { Grain::Word(word) });
            }
            (Pick::Line, _) => {
                let line = self.whole_line_near(at);
                self.set(line, Grain::Line(line));
            }
            (Pick::UpTo | Pick::Drag, Grain::Letter) => self.set([self.anchor, self.caret_near(at)], Grain::Letter),
            (Pick::UpTo, grain @ (Grain::Word([start, end]) | Grain::Line([start, end]))) => {
                let caret = self.caret_near(at);
                self.set([if caret.at < start.at { end } else { start }, caret], grain);
            }
            (Pick::Drag, grain @ Grain::Word(first)) => self.set(grown(self.word_near(at), first), grain),
            (Pick::Drag, grain @ Grain::Line(first)) => self.set(grown(self.line_near(at), first), grain),
        }
    }

    /// Moves the caret, and the end of the selection with it if `extend`.
    pub fn go(&mut self, to: Motion, extend: bool) {
        let (focus, lets_go) = (self.focus, !extend && !self.is_collapsed());
        let mut goal = None;
        let caret = match to {
            // What is selected is let go of, and the caret is at one of its ends.
            Motion::Left if lets_go => self.ends().0,
            Motion::Right if lets_go => self.ends().1,
            Motion::Left => self.left_of(focus),
            Motion::Right => self.right_of(focus),
            Motion::WordLeft => self.word_left_of(focus),
            Motion::WordRight => self.word_right_of(focus),
            Motion::Up | Motion::Down => {
                let (caret, wanted) = self.step_line(to == Motion::Down);
                goal = wanted;
                caret
            }
            Motion::LineStart => self.line_start(self.line_of(focus)),
            Motion::LineEnd => self.line_end(self.line_of(focus)),
            Motion::TextStart => self.place_of(0),
            Motion::TextEnd => self.place_of(self.text.len()),
        };
        self.set([if extend { self.anchor } else { caret }, caret], Grain::Letter);
        self.goal = goal;
    }

    /// Puts text in the place of what is selected. The caret is after it then.
    pub fn insert(&mut self, text: &str) {
        let range = self.range();
        let end = range.start.saturating_add(text.len());
        self.splice(range, text);
        self.set_caret(self.caret_at(end, !text.ends_with(is_line_break)));
    }

    /// Takes away what is selected, or else what `what` says.
    pub fn erase(&mut self, what: Erase) {
        if !self.is_collapsed() {
            return self.insert("");
        }
        let at = self.focus.at;
        let range = match what {
            Erase::Before => self.letter_before(at).map(|letter| {
                let text = self.text.get(letter.clone()).unwrap_or_default();
                let accent = text.char_indices().next_back().map_or(0, |(at, _)| at);
                let is_whole = text.starts_with(is_line_break) || is_emoji(text);
                if is_whole { letter } else { letter.start.saturating_add(accent)..letter.end }
            }),
            Erase::WordBefore => Some(self.word_before(at)..at),
            Erase::After => self.letter_after(at),
            Erase::WordAfter => Some(at..self.word_after(at)),
        };
        if let Some(range) = range {
            let start = range.start;
            self.splice(range, "");
            if what != Erase::After {
                self.set_caret(self.caret_at(start, false));
            }
        }
    }

    /// Shows text that an input method is composing, in the place of what it showed before or of what is selected. `selection` is within that
    /// text, and without one there is no caret.
    ///
    /// Once it is done, call [`Editor::clear_composed`] and [`Editor::insert`]. If the text changes in any other way before that, what is
    /// being composed is text like any other.
    pub fn compose(&mut self, text: &str, selection: Option<(usize, usize)>) {
        let range = self.composed.take().unwrap_or_else(|| self.range());
        let start = range.start;
        self.splice(range, text);
        (self.composed, self.has_caret) = (Some(start..start.saturating_add(text.len())), selection.is_some());
        let (from, to) = selection.unwrap_or_default();
        self.set([from, to].map(|at| self.place_of(start.saturating_add(at))), Grain::Letter);
    }

    /// Takes away what is being composed.
    pub fn clear_composed(&mut self) {
        if let Some(range) = self.composed.take() {
            let start = range.start;
            self.splice(range, "");
            self.set_caret(self.place_of(start));
        }
    }

    /// The caret, so wide. Nothing while an input method does not want one.
    pub fn caret(&self, width: f32) -> Option<Rect> {
        self.has_caret.then(|| self.box_of(self.focus, width))
    }

    /// Where a caret would be at some place, without any width.
    pub fn caret_box(&self, at: usize) -> Rect {
        self.box_of(self.caret_at(at, false), 0.0)
    }

    /// The boxes around what is selected, one for each line.
    pub fn selected_boxes(&self) -> impl Iterator<Item = Rect> {
        let ends = if self.anchor.at <= self.focus.at { [self.anchor, self.focus] } else { [self.focus, self.anchor] };
        self.boxes_between(ends)
    }

    /// The boxes around a part of the text, one for each line.
    pub fn boxes(&self, range: Range<usize>) -> impl Iterator<Item = Rect> {
        self.boxes_between([range.start, range.end].map(|at| self.caret_at(at, false)))
    }

    /// The box around what is being written: what is being composed, or else what is selected in the caret's line. The list of an input method
    /// goes beside that, and not over it.
    pub fn writing_area(&self) -> Rect {
        if let Some(composed) = self.composed.clone() {
            let ends = [composed.start, composed.end].map(|at| self.place_of(at));
            let all = self.boxes_between(ends).reduce(Rect::and);
            return all.unwrap_or_else(|| self.caret_box(composed.end));
        }
        let caret = self.box_of(self.focus, 0.0);
        self.selected_boxes().filter(|rect| rect.y == caret.y).fold(caret, Rect::and)
    }

    fn laid_out(&self) -> Text<'_, M> {
        Text::new(&self.text, &self.style, &self.measure)
    }

    /// Lays all of the text out.
    fn refresh(&mut self) {
        let text = Text::new(&self.text, &self.style, &self.measure);
        text.lay_out_into(self.width, Align::Start, &mut self.layout);
        self.settle();
    }

    /// Has the caret and the selection be between letters after a change to the text.
    fn settle(&mut self) {
        (self.anchor, self.focus) = (self.settled(self.anchor), self.settled(self.focus));
        self.grain = match self.grain {
            Grain::Letter => Grain::Letter,
            Grain::Word(first) => Grain::Word(first.map(|caret| self.settled(caret))),
            Grain::Line(first) => Grain::Line(first.map(|caret| self.settled(caret))),
        };
        self.version = self.version.wrapping_add(1);
    }

    /// Replaces a part of the text. What was being composed is text like any other then.
    fn splice(&mut self, range: Range<usize>, new: &str) {
        if self.text.get(range.clone()).is_none() {
            return;
        }
        let (lines, more) = (self.paragraphs_around(range.clone()), new.len().wrapping_sub(range.len()));
        self.text.replace_range(range, new);
        (self.composed, self.has_caret) = (None, true);
        if lines.len() == self.layout.lines.len() {
            return self.refresh();
        }
        self.lay_out_lines(lines, more);
        self.settle();
    }

    /// The lines of all paragraphs that a part of the text is in or next to. What is next to it counts as two characters can become a single
    /// line break.
    fn paragraphs_around(&self, range: Range<usize>) -> Range<usize> {
        let (lines, is_broken) = (&self.layout.lines, |line: &Line| line.ending == Ending::Break);
        let first = lines.partition_point(|line| line.range.start < range.start).saturating_sub(1);
        let last = if range.start == range.end {
            let mut idx = first;
            while lines.get(idx).is_some_and(|line| line.range.end <= range.end) {
                idx = idx.wrapping_add(1);
            }
            idx
        } else {
            lines.partition_point(|line| line.range.end <= range.end)
        };
        let start = lines.iter().take(first).rposition(is_broken).map_or(0, |line| line.wrapping_add(1));
        let rest = lines.iter().skip(last).position(is_broken);
        start..rest.map_or(lines.len(), |rest| last.wrapping_add(rest).wrapping_add(1))
    }

    /// Lays whole paragraphs out anew that have become so many bytes longer. Those below them stay as they are, and only move.
    fn lay_out_lines(&mut self, lines: Range<usize>, more: usize) {
        let Layout { lines: all, pieces: all_pieces, width, height } = &mut self.layout;
        let old = all.get(lines.clone()).unwrap_or_default();
        let (Some(first), Some(last)) = (old.first(), old.last()) else { return };
        let (start, end_byte) = (first.range.start, last.range.end.wrapping_add(more));
        let (pieces, mut y) = (first.pieces.start..last.pieces.end, first.y);
        let old_para_max = old.iter().map(|line| line.width).fold(0.0_f32, f32::max);
        let text = Text::new(self.text.get(start..end_byte).unwrap_or_default(), &self.style, &self.measure);
        text.lay_out_into(self.width, Align::Start, &mut self.spare);
        let Layout { lines: new, pieces: new_pieces, .. } = &mut self.spare;
        if lines.end < all.len() {
            // They end in a line break, and the line after that is there already.
            new.pop();
        }
        // All lines are in one style, so their letters stand as far below their top as those of the first do.
        let above = new.first().map_or(0.0, |line| line.baseline);
        let (from_line, from_piece) = (lines.start, pieces.start);
        let new_len = new.len();
        let new_pieces_len = new_pieces.len();
        let same_lines = new_len == lines.len();
        let same_pieces = new_pieces_len == pieces.len();
        let (more_lines, more_pieces) = (new_len.wrapping_sub(lines.len()), new_pieces_len.wrapping_sub(pieces.len()));

        let by = |range: &Range<usize>, delta: usize| range.start.wrapping_add(delta)..range.end.wrapping_add(delta);
        // Relocate the newly laid-out paragraph while it is tiny and hot in L1 cache.
        let mut new_para_max = 0.0_f32;
        for line in new.iter_mut() {
            line.range = by(&line.range, start);
            line.pieces = by(&line.pieces, from_piece);
            (line.y, line.baseline) = (y, y + above);
            y += line.height;
            new_para_max = new_para_max.max(line.width);
        }
        for piece in new_pieces.iter_mut() {
            let local_line = piece.line;
            piece.range = by(&piece.range, start);
            piece.line = local_line.wrapping_add(from_line);
            piece.baseline = new.get(local_line).map_or(0.0, |line| line.baseline);
        }

        let end = from_line.wrapping_add(new_len);
        let pieces_end = from_piece.wrapping_add(new_pieces_len);
        if same_lines {
            if let Some(slot) = all.get_mut(lines) {
                slot.clone_from_slice(new);
            }
            new.clear();
        } else {
            all.splice(lines, new.drain(..));
        }
        if same_pieces {
            if let Some(slot) = all_pieces.get_mut(pieces) {
                slot.clone_from_slice(new_pieces);
            }
            new_pieces.clear();
        } else {
            all_pieces.splice(pieces, new_pieces.drain(..));
        }

        if same_lines {
            // Line count is unchanged and all lines share one style, so every following line keeps its exact y and baseline.
            if more != 0 || !same_pieces {
                for line in all.get_mut(end..).unwrap_or_default() {
                    line.range = by(&line.range, more);
                    if !same_pieces {
                        line.pieces = by(&line.pieces, more_pieces);
                    }
                }
            }
            if more != 0 {
                for piece in all_pieces.get_mut(pieces_end..).unwrap_or_default() {
                    piece.range = by(&piece.range, more);
                }
            }
        } else {
            for line in all.get_mut(end..).unwrap_or_default() {
                line.range = by(&line.range, more);
                line.pieces = by(&line.pieces, more_pieces);
                let baseline = y + above;
                (line.y, line.baseline) = (y, baseline);
                y += line.height;
                for piece in all_pieces.get_mut(line.pieces.clone()).unwrap_or_default() {
                    piece.range = by(&piece.range, more);
                    piece.line = piece.line.wrapping_add(more_lines);
                    piece.baseline = baseline;
                }
            }
            *height = y;
        }

        if new_para_max >= *width {
            *width = new_para_max;
        } else if old_para_max >= *width {
            *width = all.iter().map(|line| line.width).fold(0.0, f32::max);
        }
    }

    fn set(&mut self, [anchor, focus]: [Caret; 2], grain: Grain) {
        if [anchor, focus] != [self.anchor, self.focus] {
            self.version = self.version.wrapping_add(1);
        }
        (self.anchor, self.focus, self.grain, self.goal) = (anchor, focus, grain, None);
    }

    fn set_caret(&mut self, caret: Caret) {
        self.set([caret; 2], Grain::Letter);
    }

    fn is_collapsed(&self) -> bool {
        self.anchor.at == self.focus.at
    }

    fn range(&self) -> Range<usize> {
        self.anchor.at.min(self.focus.at)..self.anchor.at.max(self.focus.at)
    }

    /// The ends of the selection, the upper left one first.
    fn ends(&self) -> (Caret, Caret) {
        let place = |caret: Caret| (self.line_of(caret), self.x_of(caret));
        if place(self.anchor) < place(self.focus) { (self.anchor, self.focus) } else { (self.focus, self.anchor) }
    }

    // Letters.

    fn letter_before(&self, at: usize) -> Option<Range<usize>> {
        let start = letter_start(&self.text, at.checked_sub(1)?);
        Some(start..letter_end(&self.text, start))
    }

    fn letter_after(&self, at: usize) -> Option<Range<usize>> {
        let start = letter_start(&self.text, at);
        (start < self.text.len()).then(|| start..letter_end(&self.text, start))
    }

    /// A caret that is between letters, and where there is text.
    fn caret_at(&self, at: usize, after: bool) -> Caret {
        self.letter_after(at).map_or(Caret { at: self.text.len(), after: true }, |letter| Caret {
            at: letter.start,
            after: after && letter.start > 0,
        })
    }

    fn settled(&self, caret: Caret) -> Caret {
        self.caret_at(caret.at, caret.after)
    }

    /// The end of the text belongs to what is before it.
    fn place_of(&self, at: usize) -> Caret {
        self.caret_at(at, at >= self.text.len())
    }

    // Lines.

    fn last_line(&self) -> usize {
        self.layout.lines.len().saturating_sub(1)
    }

    fn ending(&self, line: usize) -> Option<Ending> {
        self.layout.lines.get(line).map(|line| line.ending)
    }

    /// The line that begins at a place because there was no more room in the one before it.
    fn wrapped_at(&self, at: usize) -> Option<usize> {
        let line = self.layout.lines.partition_point(|line| line.range.start < at);
        let begins = self.layout.lines.get(line).is_some_and(|line| line.range.start == at);
        (begins && self.ending(line.checked_sub(1)?) == Some(Ending::Wrap)).then_some(line)
    }

    fn line_of(&self, caret: Caret) -> usize {
        if let Some(line) = self.wrapped_at(caret.at) {
            return if caret.after { line.saturating_sub(1) } else { line };
        }
        self.layout.lines.partition_point(|line| line.range.start <= caret.at).saturating_sub(1)
    }

    fn line_start(&self, line: usize) -> Caret {
        self.caret_at(self.layout.lines.get(line).map_or(0, |line| line.range.start), false)
    }

    fn line_end(&self, line: usize) -> Caret {
        let end = self.layout.lines.get(line).map_or(self.text.len(), |line| self.laid_out().end_of(line));
        self.caret_at(end, self.ending(line) != Some(Ending::Break))
    }

    fn x_of(&self, caret: Caret) -> f32 {
        self.layout.lines.get(self.line_of(caret)).map_or(0.0, |line| self.laid_out().x_in(line, caret.at))
    }

    fn box_of(&self, caret: Caret, width: f32) -> Rect {
        let (y, h) = self.layout.lines.get(self.line_of(caret)).map_or((0.0, 0.0), |line| (line.y, line.height));
        Rect { x: self.x_of(caret), y, w: width, h }
    }

    fn boxes_between(&self, [from, to]: [Caret; 2]) -> impl Iterator<Item = Rect> {
        let (first, last) = (self.line_of(from), self.line_of(to));
        let across = move |(at, line): (usize, &Line)| {
            let start = if at == first { self.x_of(from) } else { 0.0 };
            let end = if at == last {
                self.x_of(to)
            } else {
                // A line break that is selected looks like a space.
                let beyond = if line.ending == Ending::Break { self.measure.width(" ", &self.style) } else { 0.0 };
                self.laid_out().x_in(line, self.laid_out().end_of(line)) + beyond
            };
            Rect { x: start, y: line.y, w: end - start, h: line.height }
        };
        let lines = self.layout.lines.iter().enumerate().take(last.saturating_add(1)).skip(first);
        lines.map(across).filter(move |rect| rect.w > 0.0 && from.at != to.at)
    }

    // Points.

    fn line_at(&self, y: f32) -> usize {
        self.layout.lines.partition_point(|line| y >= line.y + line.height).min(self.last_line())
    }

    /// The letter at a point in a line or nearest to it, and whether the point is in its left half.
    fn letter_at(&self, line: usize, x: f32) -> Option<(Range<usize>, bool)> {
        let line = self.layout.lines.get(line)?;
        let (text, end) = (self.laid_out(), self.laid_out().end_of(line));
        let line_break =
            || self.letter_after(end).filter(|_| line.ending == Ending::Break).map(|letter| (letter, true));
        if end <= line.range.start {
            return line_break();
        }
        let (seen, from) = (self.text.get(line.range.start..end)?, line.range.start);
        let passed = last_place(seen, |len| text.x_in(line, from.saturating_add(len)) < x);
        let letter = self.letter_after(from.saturating_add(passed))?;
        let (left, right) = (text.x_in(line, letter.start), text.x_in(line, letter.end));
        if x > right
            && let Some(found) = line_break()
        {
            return Some(found);
        }
        Some((letter, x <= (left + right) / 2.0))
    }

    fn caret_in(&self, line: usize, x: f32) -> Caret {
        match self.letter_at(line, x) {
            Some((letter, true)) => self.caret_at(letter.start, false),
            Some((letter, false)) => self.caret_at(letter.end, true),
            None => self.caret_at(self.text.len(), false),
        }
    }

    fn caret_near(&self, at: Point) -> Caret {
        self.caret_in(self.line_at(at.y), at.x)
    }

    fn word_near(&self, at: Point) -> [Caret; 2] {
        let len = self.text.len();
        let Some((letter, _)) = self.letter_at(self.line_at(at.y), at.x) else { return [self.place_of(len); 2] };
        let (mut start, mut end) = (0, len);
        for word in words_from(&self.text, letter.start) {
            if word > letter.start {
                end = word;
                break;
            }
            start = word;
        }
        [start, end].map(|at| self.caret_at(at, true))
    }

    /// A line as it is on screen.
    fn line_near(&self, at: Point) -> [Caret; 2] {
        let line = self.line_of(self.caret_near(at));
        [self.line_start(line), self.line_end(line)]
    }

    /// Everything between two line breaks.
    fn whole_line_near(&self, at: Point) -> [Caret; 2] {
        let line = self.line_of(self.caret_near(at));
        let is_broken = |line: &usize| self.ending(*line) == Some(Ending::Break);
        let first = (0..line).rev().take_while(|before| !is_broken(before)).last().unwrap_or(line);
        let last = (line..=self.last_line()).find(is_broken).unwrap_or(self.last_line());
        [self.line_start(first), self.line_end(last)]
    }

    // Motions.

    fn left_of(&self, caret: Caret) -> Caret {
        // From the start of a line to the end of the one before it, which is the same place in the text.
        if !caret.after && self.wrapped_at(caret.at).is_some() {
            return self.caret_at(caret.at, true);
        }
        self.letter_before(caret.at).map_or(caret, |letter| self.caret_at(letter.start, false))
    }

    fn right_of(&self, caret: Caret) -> Caret {
        if caret.after && self.wrapped_at(caret.at).is_some() {
            return self.caret_at(caret.at, false);
        }
        self.letter_after(caret.at).map_or(caret, |letter| self.caret_at(letter.end, true))
    }

    /// To where a word begins. From the start of a line to the end of the one before it, if that is in a word or next to one.
    fn word_left_of(&self, caret: Caret) -> Caret {
        let near = self.left_of(caret);
        let words = self.whole_words_from(near.at).take_while(|word| *word <= near.at);
        let start = words.filter(|word| !self.is_blank(*word)).last().unwrap_or(0);
        if start == near.at { near } else { self.caret_at(start, false) }
    }

    /// To where a word ends, likewise.
    fn word_right_of(&self, caret: Caret) -> Caret {
        let near = self.right_of(caret);
        let is_end = |at: usize| self.letter_before(at).is_some_and(|letter| !self.is_blank(letter.start));
        let mut words = self.whole_words_from(near.at).filter(|word| *word >= near.at);
        let end = words.find(|word| is_end(*word)).unwrap_or(self.text.len());
        if end == near.at { near } else { self.caret_at(end, true) }
    }

    /// Where the caret comes to by going up or down, and how far to the right it wants to be from then on.
    fn step_line(&self, down: bool) -> (Caret, Option<f32>) {
        let line = self.line_of(self.focus);
        let to = if down { line.checked_add(1).filter(|to| *to <= self.last_line()) } else { line.checked_sub(1) };
        let Some(to) = to else { return (if down { self.line_end(line) } else { self.line_start(line) }, None) };
        let x = self.goal.unwrap_or_else(|| self.x_of(self.focus));
        (self.caret_in(to, x), Some(x))
    }

    // Words.

    /// Where words begin, but for those that begin inside a letter, which a caret can not go to.
    fn whole_words_from(&self, at: usize) -> impl Iterator<Item = usize> {
        let mut letter = None;
        words_from(&self.text, at).filter(move |word| {
            let letter = letter.get_or_insert(*word);
            while *letter < *word {
                *letter = letter_end(&self.text, *letter);
            }
            *letter == *word
        })
    }

    /// Whether the letter at a place is a space. A line break is none, so the caret stops there.
    fn is_blank(&self, at: usize) -> bool {
        self.text.get(at..).is_some_and(|text| text.starts_with([' ', '\u{a0}']))
    }

    fn begins_word(&self, at: &usize) -> bool {
        self.text.get(*at..).is_some_and(|text| !text.starts_with(char::is_whitespace))
    }

    fn word_before(&self, at: usize) -> usize {
        let before = words_from(&self.text, at.saturating_sub(1)).take_while(|word| *word < at);
        before.filter(|word| self.begins_word(word)).last().unwrap_or(0)
    }

    fn word_after(&self, at: usize) -> usize {
        let mut after = words_from(&self.text, at).filter(|word| *word > at);
        after.find(|word| self.begins_word(word)).unwrap_or(self.text.len())
    }
}

/// Selects from what was selected first to something else, whichever of the two comes first. The caret is at the far end.
fn grown(to: [Caret; 2], first: [Caret; 2]) -> [Caret; 2] {
    let ([start, end], [first_start, first_end]) = (to, first);
    let low = if first_start.at < start.at { first_start } else { start };
    let high = if first_end.at > end.at { first_end } else { end };
    if start.at >= first_start.at { [low, high] } else { [high, low] }
}

/// Whether several characters are a single emoji, such as a flag or a family.
fn is_emoji(letter: &str) -> bool {
    let joins = |c: char| matches!(c, '\u{200d}' | '\u{20e3}' | '\u{fe0f}' | '\u{1f1e6}'..='\u{1f1ff}' | '\u{1f3fb}'..='\u{1f3ff}');
    letter.chars().nth(1).is_some() && letter.chars().any(joins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Dice, Look, Typewriter};
    use unicode_segmentation::UnicodeSegmentation;

    fn editor(text: &str, width: Option<f32>) -> Editor<Typewriter> {
        let mut editor = Editor::new(Typewriter, Look { wide: 1.0, high: 10.0 });
        editor.set_width(width);
        editor.insert(text);
        editor
    }

    fn at(x: f32, line: u8) -> Point {
        Point { x, y: f32::from(line) * 10.0 + 5.0 }
    }

    #[test]
    fn the_caret_goes_by_letter_word_and_line() {
        let mut e = editor("cap > 25 and pe", None);
        e.go(Motion::WordLeft, false);
        e.erase(Erase::WordBefore);
        assert_eq!(e.text(), "cap > 25 pe");
        e.go(Motion::LineEnd, true);
        assert_eq!(e.selected_text(), Some("pe"));
        e.erase(Erase::After);
        assert_eq!((e.text(), e.selection()), ("cap > 25 ", (9, 9)));
        e.go(Motion::TextStart, false);
        e.go(Motion::WordRight, false);
        assert_eq!(e.selection(), (3, 3));
        e.erase(Erase::WordAfter);
        assert_eq!(e.text(), "cap> 25 ");
    }

    #[test]
    fn what_is_one_letter_goes_as_one() {
        // Of letters with accents it is the accent that goes.
        for (letter, left) in
            [("🇺🇸", ""), ("👩\u{200d}💻", ""), ("👍🏽", ""), ("1\u{fe0f}\u{20e3}", ""), ("\r\n", ""), ("e\u{301}", "e")]
        {
            let mut e = editor("a b", None);
            e.insert(letter);
            e.go(Motion::Left, false);
            assert_eq!(e.selection(), (3, 3), "{letter:?}");
            e.go(Motion::Right, false);
            e.erase(Erase::Before);
            assert_eq!(e.text(), format!("a b{left}"));
        }
        let mut e = editor("a b", None);
        e.erase(Erase::WordBefore);
        assert_eq!(e.text(), "a ");
    }

    #[test]
    fn a_place_where_a_line_is_broken_is_in_both_lines() {
        // "one two " and "three".
        let mut e = editor("one two three", Some(8.0));
        e.go(Motion::LineStart, false);
        let places = |e: &Editor<Typewriter>| (e.selection().1, e.caret(1.0).map(|caret| (caret.x, caret.y)));
        assert_eq!(places(&e), (8, Some((0.0, 10.0))));
        e.go(Motion::Left, false);
        assert_eq!(places(&e), (8, Some((8.0, 0.0))));
        e.go(Motion::Left, false);
        assert_eq!(places(&e), (7, Some((7.0, 0.0))));
        e.go(Motion::LineEnd, false);
        assert_eq!(places(&e), (8, Some((8.0, 0.0))));
    }

    #[test]
    fn resizing_keeps_the_selection_and_word_boundaries() {
        let mut e = editor("one two\r\n👩‍💻", None);
        e.select(4, 7);
        let version = e.version();
        e.set_width(Some(4.0));
        assert_ne!(e.version(), version);
        assert_eq!(e.layout().lines.len(), 3);
        assert_eq!(e.selected_text(), Some("two"));
        e.go(Motion::WordLeft, false);
        assert_eq!(e.selection(), (4, 4));
        e.set_width(None);
        e.go(Motion::TextEnd, false);
        e.go(Motion::Left, false);
        assert_eq!(e.selection(), (9, 9));
        e.go(Motion::Left, false);
        assert_eq!(e.selection(), (7, 7));
    }

    #[test]
    fn going_up_and_down_keeps_to_a_column() {
        let mut e = editor("a long line\nx\nanother line", None);
        e.select(6, 6);
        for (motion, to) in [(Motion::Down, 13), (Motion::Down, 20), (Motion::Up, 13), (Motion::Up, 6), (Motion::Up, 0)]
        {
            e.go(motion, false);
            assert_eq!(e.selection().1, to, "{motion:?}");
        }
    }

    #[test]
    fn presses_select_words_and_lines_and_drags_go_on_by_them() {
        let mut e = editor("first line\nsecond one", None);
        e.select_at(at(2.2, 1), Pick::Place);
        assert_eq!(e.selection(), (13, 13));
        e.select_at(at(2.2, 1), Pick::Word);
        assert_eq!(e.selected_text(), Some("second"));
        e.select_at(at(7.5, 1), Pick::Drag);
        assert_eq!(e.selected_text(), Some("second one"));
        e.select_at(at(7.5, 0), Pick::Drag);
        assert_eq!((e.selected_text(), e.selection()), (Some("line\nsecond"), (17, 6)));
        e.select_at(at(2.2, 0), Pick::Line);
        assert_eq!(e.selected_text(), Some("first line"));
        e.select_at(at(3.2, 1), Pick::UpTo);
        assert_eq!(e.selected_text(), Some("first line\nsec"));
        // Beyond everything there is.
        e.select_at(Point { x: 99.0, y: 99.0 }, Pick::Place);
        assert_eq!(e.selection(), (21, 21));
    }

    #[test]
    fn what_is_selected_has_a_box_in_every_line() {
        let mut e = editor("one two\nthree", Some(4.0));
        e.select(1, 12);
        let boxes: Vec<_> = e.selected_boxes().map(|b| (b.x, b.y, b.w)).collect();
        // The line break counts as a space.
        assert_eq!(boxes, [(1.0, 0.0, 3.0), (0.0, 10.0, 4.0), (0.0, 20.0, 4.0)]);
        assert_eq!((e.boxes(0..1).count(), e.boxes(3..3).count()), (1, 0));
    }

    #[test]
    fn composed_text_is_there_until_it_is_cleared() {
        let mut e = editor("ab", None);
        e.select(1, 2);
        e.compose("ni", Some((2, 2)));
        assert_eq!((e.text(), e.composed(), e.selection(), e.selected_text()), ("ani", Some(1..3), (3, 3), None));
        e.compose("nih", None);
        assert_eq!((e.text(), e.caret(1.0)), ("anih", None));
        assert_eq!(e.writing_area(), Rect { x: 1.0, y: 0.0, w: 3.0, h: 10.0 });
        e.clear_composed();
        assert_eq!((e.text(), e.composed(), e.selection()), ("a", None, (1, 1)));
        assert!(e.caret(1.0).is_some());
    }

    /// Whatever is done to a text, it says what a plain string would, and the caret is between two letters that are where it is.
    #[test]
    fn any_edits_leave_everything_in_its_place() {
        const TEXTS: [&str; 10] =
            ["a", " ", "word", "\n", "\r", "x-ray, ", "e\u{301}", "👩\u{200d}💻", "🇺🇸", "the quick brown fox "];
        const MOTIONS: [Motion; 10] = [
            Motion::Left,
            Motion::Right,
            Motion::WordLeft,
            Motion::WordRight,
            Motion::Up,
            Motion::Down,
            Motion::LineStart,
            Motion::LineEnd,
            Motion::TextStart,
            Motion::TextEnd,
        ];
        const PICKS: [Pick; 5] = [Pick::Place, Pick::Word, Pick::Line, Pick::UpTo, Pick::Drag];
        for seed in 1..200 {
            let mut dice = Dice(seed);
            // Lines are not a whole number of pixels high, for which sums are not exact.
            let mut e = Editor::new(Typewriter, Look { wide: 1.0, high: 10.3 });
            e.set_width((seed % 3 > 0).then_some(12.0));
            for _ in 0..60 {
                let (before, (from, to), version) = (e.text().to_owned(), e.selection(), e.version());
                let place = (e.caret(1.0), e.selected_boxes().collect::<Vec<_>>());
                let (n, extend) = (dice.roll(1_000), dice.roll(2) == 0);
                match dice.roll(8) {
                    0..=2 => {
                        let new = TEXTS[n % TEXTS.len()];
                        e.insert(new);
                        let (low, high) = (from.min(to), from.max(to));
                        assert_eq!(e.text(), format!("{}{new}{}", &before[..low], &before[high..]));
                    }
                    3..=5 => e.go(MOTIONS[n % MOTIONS.len()], extend),
                    6 => e.select_at(at((n % 15) as f32 - 1.0, (n / 15 % 6) as u8), PICKS[n % PICKS.len()]),
                    _ => e.erase([Erase::Before, Erase::WordBefore, Erase::After, Erase::WordAfter][n % 4]),
                }
                let letters: Vec<usize> =
                    e.text().grapheme_indices(true).map(|(at, _)| at).chain([e.text().len()]).collect();
                let (anchor, focus) = e.selection();
                assert!(letters.contains(&anchor) && letters.contains(&focus), "{:?} at {anchor}, {focus}", e.text());
                let caret = e.caret(0.0).unwrap();
                assert!(caret.x >= 0.0 && caret.bottom() <= e.layout().height + 0.01, "{:?}: {caret:?}", e.text());
                // What is laid out bit by bit is what it would be if it were laid out at once.
                assert_eq!(*e.layout(), e.laid_out().lay_out(e.width, Align::Start), "{:?}", e.text());
                let now = (e.caret(1.0), e.selected_boxes().collect::<Vec<_>>());
                assert!(e.version() != version || (e.text() == before && now == place), "something changed unseen");
            }
        }
    }
}
