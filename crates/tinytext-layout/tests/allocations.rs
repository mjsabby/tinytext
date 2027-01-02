//! Counts allocations. What does not have to keep anything allocates nothing, and what does uses the memory it has.
#![allow(unsafe_code)]

use core::ops::ControlFlow;
use std::alloc::{GlobalAlloc, Layout as Memory, System};
use std::cell::Cell;
use std::hint::black_box;
use tinytext_layout::{
    Align, Editor, Erase, Extent, Layout, Measure, Motion, Pick, Point, Run, Text, breaks, ellipsis, ellipsis_end,
    ellipsis_into,
};

thread_local! {
    /// How often this thread has asked for memory. Tests run next to each other, each in a thread of its own.
    static COUNT: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    COUNT.set(COUNT.get().saturating_add(1));
}

// SAFETY: all of this is done by the system's allocator. Counting does not allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, memory: Memory) -> *mut u8 {
        count();
        unsafe { System.alloc(memory) }
    }

    unsafe fn alloc_zeroed(&self, memory: Memory) -> *mut u8 {
        count();
        unsafe { System.alloc_zeroed(memory) }
    }

    unsafe fn realloc(&self, at: *mut u8, memory: Memory, size: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(at, memory, size) }
    }

    unsafe fn dealloc(&self, at: *mut u8, memory: Memory) {
        unsafe { System.dealloc(at, memory) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// How often something asks for memory.
fn allocations(run: impl FnOnce()) -> usize {
    let before = COUNT.get();
    run();
    COUNT.get().saturating_sub(before)
}

/// Every character is as wide as its style says.
struct Typewriter;

impl Measure for Typewriter {
    type Style = f32;

    fn width(&self, text: &str, style: &f32) -> f32 {
        text.chars().count() as f32 * style
    }

    fn extent(&self, _: &f32) -> Extent {
        Extent { above: 8.0, below: 2.0 }
    }
}

/// Words, all kinds of letters, a word longer than a line, a word with a soft hyphen, and line breaks.
const SAMPLE: &str = "The quick brown fox jumps over the well-known (and/or lazy) dog—“twice”, for $1,234.50.\n\
    👩\u{200d}💻 and 🇺🇸 and 👍🏽 and e\u{301}, and a hyphen\u{ad}ation.\r\n\n\
    https://example.com/a-word/that_is_very_much_longer_than_any_line_could_ever_be?and=so&it=is broken\n";

#[test]
fn counting_works() {
    assert_eq!(allocations(|| drop(black_box(vec![1_u8]))), 1);
}

#[test]
fn looking_at_text_allocates_nothing() {
    let runs = [Run { before: 1.0, after: 1.0, ..Run::new(4..9, 2.0) }, Run::new(20..25, 0.5)];
    let text = Text { runs: &runs, ..Text::new(SAMPLE, &1.0, &Typewriter) };
    let layout = text.lay_out(Some(20.0), Align::Start);
    let asked = allocations(|| {
        black_box(breaks(SAMPLE).count());
        black_box(text.longest_word());
        black_box(text.boxes(&layout, 2..150).count());
        black_box(text.boxes_in(&layout.lines, &layout.pieces, 2..150).count());
        black_box(ellipsis_end("Hello, world", &1.0, 8.0, &Typewriter));
        black_box(layout.full_width());
    });
    assert_eq!(asked, 0);
}

#[test]
fn streaming_layout_allocates_nothing() {
    let runs = [Run { before: 1.0, after: 1.0, ..Run::new(4..9, 2.0) }, Run::new(20..25, 0.5)];
    for runs_slice in [&[][..], &runs[..]] {
        let text = Text { runs: runs_slice, ..Text::new(SAMPLE, &1.0, &Typewriter) };
        for width in [None, Some(0.0), Some(7.0), Some(20.0)] {
            for align in [Align::Start, Align::Center, Align::End] {
                let asked = allocations(|| {
                    let result = text.lay_out_with(width, align, |line, pieces| {
                        black_box(&line);
                        for piece in pieces {
                            black_box(&piece);
                        }
                        ControlFlow::<()>::Continue(())
                    });
                    let _ = black_box(result);
                });
                assert_eq!(asked, 0, "width={width:?} align={align:?}");
            }
        }
    }
}

#[test]
fn a_layout_is_laid_out_again_in_its_own_memory() {
    let runs = [Run { before: 1.0, after: 1.0, ..Run::new(4..9, 2.0) }, Run::new(20..25, 0.5)];
    let text = Text { runs: &runs, ..Text::new(SAMPLE, &1.0, &Typewriter) };
    // No other has as many lines as this.
    let mut layout = text.lay_out(Some(1.0), Align::Start);
    for width in [None, Some(0.0), Some(1.0), Some(7.0), Some(20.0), Some(1_000.0)] {
        for align in [Align::Start, Align::Center, Align::End] {
            assert_eq!(allocations(|| text.lay_out_into(width, align, &mut layout)), 0, "{width:?}");
            assert_eq!(layout, text.lay_out(width, align));
        }
    }
}

#[test]
fn a_label_takes_as_little_as_it_can() {
    // Its line, and its piece.
    let label = Text::new("Hello, world", &1.0, &Typewriter);
    assert_eq!(allocations(|| drop(black_box(label.lay_out(Some(100.0), Align::Start)))), 2);
    let mut cut = String::new();
    assert_eq!(allocations(|| cut = ellipsis("Hello, world", &1.0, 8.0, &Typewriter)), 1);
    assert_eq!(cut, "Hello, …");
    assert_eq!(allocations(|| ellipsis_into("Hi, world", &1.0, 5.0, &Typewriter, &mut cut)), 0);
    assert_eq!(cut, "Hi, …");
}

/// Everything there is to do with an editor.
fn use_all(editor: &mut Editor<Typewriter>) {
    editor.set_text(SAMPLE);
    for width in [None, Some(12.0), Some(25.0)] {
        editor.set_width(width);
        for at in [0, 30, SAMPLE.len()] {
            editor.select(at, at);
            for text in ["a", "b", " ", "\r", "\n", "👍🏽", "e\u{301}", "some more words "] {
                editor.insert(text);
            }
            for what in [Erase::Before, Erase::WordBefore, Erase::After, Erase::WordAfter, Erase::WordBefore] {
                editor.erase(what);
            }
            editor.compose("nih", Some((1, 2)));
            black_box(editor.writing_area());
            editor.compose("nihon", None);
            editor.clear_composed();
            for motion in [
                Motion::WordLeft,
                Motion::Up,
                Motion::Left,
                Motion::LineEnd,
                Motion::WordRight,
                Motion::Down,
                Motion::Right,
                Motion::LineStart,
            ] {
                editor.go(motion, false);
                editor.go(motion, true);
                black_box((editor.caret(1.0), editor.caret_box(5), editor.selected_text()));
                black_box((editor.selected_boxes().count(), editor.boxes(3..60).count(), editor.writing_area()));
            }
            for pick in [Pick::Place, Pick::Word, Pick::Drag, Pick::Line, Pick::Drag, Pick::UpTo] {
                editor.select_at(Point { x: at as f32 / 9.0, y: at as f32 / 7.0 }, pick);
            }
        }
    }
}

#[test]
fn an_editor_allocates_nothing_once_it_has_had_as_much_text() {
    let mut editor = Editor::new(Typewriter, 1.0);
    use_all(&mut editor);
    let before: (String, Layout) = (editor.text().to_owned(), editor.layout().clone());
    assert_eq!(allocations(|| use_all(&mut editor)), 0);
    assert_eq!((editor.text(), editor.layout()), (before.0.as_str(), &before.1));
}
