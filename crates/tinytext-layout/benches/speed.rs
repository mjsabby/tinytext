//! How long things take.
//!
//!     cargo bench
//!
//! Give it the name of one of them and how often to do it, to look at nothing but that with hardware counters. Cargo says where it is:
//!
//!     cargo bench --bench speed --no-run
//!     taskset -c 2 perf stat -e cycles:u,instructions:u,branch-misses:u,L1-dcache-load-misses:u <where it is> wrap 10000
//!
//! On WebAssembly, build and time the exported `main` with Node:
//!
//!     RUSTFLAGS="-C strip=symbols" cargo build --release --target wasm32-unknown-unknown --bench speed
//!     node --no-liftoff crates/tinytext-layout/benches/wasm.mjs

use std::hint::black_box;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
use tinytext_layout::{Align, Editor, Erase, Extent, Layout, Measure, Motion, Run, Text, breaks, ellipsis_into};

/// As cheap as measuring can be, so that what is not measuring shows.
struct Table([f32; 256]);

impl Measure for Table {
    type Style = f32;

    fn width(&self, text: &str, style: &f32) -> f32 {
        text.bytes().filter_map(|byte| self.0.get(usize::from(byte))).sum::<f32>() * style
    }

    fn extent(&self, style: &f32) -> Extent {
        Extent { above: 12.0 * style, below: 4.0 * style }
    }
}

const WORDS: &str = "the of and to a in is you that it he was for on are with as his they be at one have this from or had by hot \
    some what there we can out other were all your when up use word how said an each she which do their time if will way about many";
const ENDS: [&str; 12] = ["", "", "", "", "", "", ",", ".", "-known", "’s", " 2026-12-31", " 👍🏽"];

/// Words in no order, as a processor remembers how it went with a text that says the same again and again.
fn prose(len: usize) -> String {
    let (words, mut dice, mut text) =
        (WORDS.split_whitespace().collect::<Vec<_>>(), 0x2545_f491_4f6c_dd1d_u64, String::new());
    let mut roll = |below: usize| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        (dice >> 8).checked_rem(below as u64).unwrap_or(0) as usize
    };
    while text.len() < len {
        text.extend([words.get(roll(words.len())), ENDS.get(roll(ENDS.len()))].into_iter().flatten().copied());
        text.push(if roll(80) == 0 { '\n' } else { ' ' });
    }
    text
}

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    let (wanted, times): (Option<String>, Option<u32>) = {
        let given: Vec<String> = std::env::args().skip(1).filter(|given| !given.starts_with('-')).collect();
        (given.first().cloned(), given.get(1).and_then(|times| times.parse().ok()))
    };
    #[cfg(target_arch = "wasm32")]
    let wanted: Option<String> = option_env!("TINYTEXT_CASE").filter(|case| !case.is_empty()).map(str::to_owned);

    let mut found = false;
    let mut bench = |name: &str, run: &mut dyn FnMut()| {
        if wanted.as_deref().is_some_and(|given| given != name) {
            return;
        }
        found = true;
        #[cfg(not(target_arch = "wasm32"))]
        {
            run();
            let start = Instant::now();
            let mut done = 0_u32;
            while times.map_or(start.elapsed().as_millis() < 300, |times| done < times) {
                run();
                done = done.saturating_add(1);
            }
            println!("{name:<12}{:>12.0} ns", start.elapsed().as_nanos() as f64 / f64::from(done.max(1)));
        }
        #[cfg(target_arch = "wasm32")]
        {
            for _ in 0..10_u32 {
                run();
            }
        }
    };

    let measure = Table(std::array::from_fn(|byte| if byte < 0x80 { 5.0 + (byte % 7) as f32 / 2.0 } else { 2.5 }));
    let (text, long_word, mut layout, mut cut) =
        (prose(10_000), "abcdefghij".repeat(1_000), Layout::default(), String::new());
    let words = text.split_inclusive(' ').scan(0_usize, |at, word| {
        let from = *at;
        *at = at.saturating_add(word.len());
        Some(Run::new(from..*at, 1.1))
    });
    let runs: Vec<Run<f32>> = words.step_by(3).collect();

    bench("breaks", &mut || {
        black_box(breaks(black_box(&text)).count());
    });
    bench("breaks-word", &mut || {
        black_box(breaks(black_box(&long_word)).count());
    });
    let plain = Text::new(&text, &1.0, &measure);
    bench("wrap", &mut || black_box(plain).lay_out_into(Some(480.0), Align::Start, &mut layout));
    bench("unwrapped", &mut || black_box(plain).lay_out_into(None, Align::Start, &mut layout));
    bench("runs", &mut || {
        Text { runs: &runs, ..black_box(plain) }.lay_out_into(Some(480.0), Align::Start, &mut layout)
    });
    let word = Text::new(&long_word, &1.0, &measure);
    bench("long-word", &mut || black_box(word).lay_out_into(Some(480.0), Align::Start, &mut layout));
    let label = Text::new("Hello, world", &1.0, &measure);
    bench("label", &mut || black_box(label).lay_out_into(Some(480.0), Align::Center, &mut layout));
    bench("ellipsis", &mut || ellipsis_into(black_box("A label that is too long"), &1.0, 90.0, &measure, &mut cut));

    for (name, len) in [("type-1k", 1_000), ("type-100k", 100_000)] {
        if wanted.as_deref().is_some_and(|given| given != name) {
            continue;
        }
        let mut editor = Editor::new(Table(measure.0), 1.0);
        editor.set_width(Some(480.0));
        editor.insert(&prose(len));
        for _ in 0..len / 200 {
            editor.go(Motion::Up, false);
        }
        bench(name, &mut || {
            editor.insert("x");
            editor.erase(Erase::Before);
        });
    }
    assert!(found, "unknown benchmark");
}
