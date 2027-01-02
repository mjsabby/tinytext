//! How long things take.
//!
//!     cargo bench -p tinytext-glyph
//!
//! Give it the name of one of them and how often to do it, to look at nothing but that with hardware counters. Cargo says where it is:
//!
//!     cargo bench -p tinytext-glyph --no-run
//!     taskset -c 2 perf stat -e cycles:u,instructions:u,branch-misses:u,L1-dcache-load-misses:u <where it is> frame-small 10000

use std::hint::black_box;
use std::time::Instant;
use tinytext_glyph::{
    Atlas, AtlasKind, AtlasSlot, Font, FontFace, GlyphBackend, GlyphQuad, Painter, RasterMetrics, Style,
};

/// Draws nothing, and says how large it would be. So it is only the atlas that takes time.
struct Boxes;

impl GlyphBackend for Boxes {
    fn rasterize_into_atlas(
        &mut self,
        face: FontFace,
        cluster: &str,
        size_px: u16,
        _shift: f32,
        alloc: &mut dyn FnMut(AtlasKind, u16, u16) -> Option<AtlasSlot>,
    ) -> Option<RasterMetrics> {
        let kind = if face == FontFace::Emoji { AtlasKind::ColorRgba } else { AtlasKind::MaskR8 };
        let wider = u16::from(cluster.as_bytes().first().copied().unwrap_or(0) & 3);
        let slot = alloc(kind, (size_px / 2).saturating_add(wider), size_px.saturating_sub(wider).max(1))?;
        Some(RasterMetrics { slot, bearing_x: 1, bearing_y: i16::try_from(size_px).unwrap_or(0) })
    }
}

const WORDS: &str = "the of and to a in is you that it he was for on are with as his they be at one have this from or had by hot \
    some what there we can out other were all your when up use word how said an each she which do their time if will way about many \
    Type AWAY To LAYOUT Yes Vote JavaScript HTTP/2 x86_64";
const MIXED: [&str; 12] = ["café", "“To”", "it’s", "–", "naïve", "→", "🚀", "👍🏽", "≤", "☑", "€5", "Ä"];

/// The same numbers each time, in no order that a processor could learn.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 8).checked_rem(below as u64).unwrap_or(0) as usize
    }
}

/// Lines of words, with one in so many of `others` in between.
fn lines(count: usize, others: &[&str], one_in: usize) -> Vec<String> {
    let (words, mut dice) = (WORDS.split_whitespace().collect::<Vec<_>>(), Dice(0x2545_f491_4f6c_dd1d));
    let mut line = || {
        let mut line = String::new();
        while line.len() < 80 {
            let from = if others.is_empty() || dice.roll(one_in) > 0 { &words[..] } else { others };
            line.extend(from.get(dice.roll(from.len())).copied());
            line.push(' ');
        }
        line
    };
    (0..count).map(|_| line()).collect()
}

/// Cells of a table with prices.
fn prices(count: usize) -> Vec<String> {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut price = || format!("{},{:03}.{:02}", dice.roll(99), dice.roll(1_000), dice.roll(100));
    (0..count).map(|_| price()).collect()
}

fn main() {
    let given: Vec<String> = std::env::args().skip(1).filter(|given| !given.starts_with('-')).collect();
    let (wanted, times) = (given.first(), given.get(1).and_then(|times| times.parse::<u32>().ok()));
    let mut found = false;
    let mut bench = |name: &str, letters: usize, run: &mut dyn FnMut()| {
        if wanted.is_some_and(|given| given != name) {
            return;
        }
        found = true;
        run();
        let start = Instant::now();
        let mut done = 0_u32;
        while times.map_or(start.elapsed().as_millis() < 300, |times| done < times) {
            run();
            done = done.saturating_add(1);
        }
        let each = start.elapsed().as_nanos() as f64 / f64::from(done.max(1));
        println!("{name:<14}{each:>12.0} ns{:>10.2} ns a letter", each / letters.max(1) as f64);
    };

    let style = |font, size| Style { font, size, color: 0xffff_ffff };
    let (inter, tabular) = (Font::InterRegular { tnum: false }, Font::InterRegular { tnum: true });
    let (prose, mixed, prices) = (lines(60, &[], 1), lines(60, &MIXED, 6), prices(600));
    let count = |texts: &[String]| texts.iter().flat_map(|text| text.chars()).filter(|c| *c != ' ').count();

    for (name, texts, font) in [
        ("width", &prose, inter),
        ("width-tnum", &prices, tabular),
        ("width-mono", &prose, Font::MonoRegular),
        ("width-mixed", &mixed, inter),
    ] {
        let style = style(font, 14.0);
        bench(name, count(texts), &mut || {
            for text in texts {
                black_box(style.width(black_box(text)));
            }
        });
    }

    // Word by word, as something that breaks lines asks for it, and as colored code is drawn.
    let words: Vec<String> = prose.iter().flat_map(|line| line.split_whitespace()).map(String::from).collect();
    let plain = style(inter, 14.0);
    bench("width-words", count(&words), &mut || {
        for word in &words {
            black_box(plain.width(black_box(word)));
        }
    });

    let mut quads = vec![GlyphQuad::default(); 20_000];
    // All letters are in the pictures after the first time, as on a screen that stays much the same.
    for (name, texts, font, size) in [
        ("frame", &prose, inter, 24.0),
        ("frame-small", &prose, inter, 13.0),
        ("frame-tnum", &prices, tabular, 13.0),
        ("frame-mono", &prose, Font::MonoRegular, 13.0),
        ("frame-mixed", &mixed, inter, 13.0),
        ("frame-words", &words, Font::MonoRegular, 13.0),
    ] {
        let (mut atlas, style) = (Box::new(Atlas::<4096>::new(2048)), style(font, size));
        bench(name, count(texts), &mut || {
            black_box(atlas.frame(&mut Boxes, 1.0, black_box(&mut quads), |painter| {
                for (line, text) in texts.iter().enumerate() {
                    painter.text(text, &style, (line % 7) as f32 * 3.3, line as f32 * 20.0);
                }
            }));
        });
    }

    // Nothing is in the pictures, and everything has to be drawn and given a place.
    let (mut atlas, small) = (Box::new(Atlas::<4096>::new(2048)), style(inter, 13.0));
    let draw = |painter: &mut Painter<'_, 4096>| prose.iter().for_each(|text| painter.text(text, &small, 0.3, 20.0));
    bench("frame-cold", count(&prose), &mut || {
        atlas.clear();
        black_box(atlas.frame(&mut Boxes, 1.0, &mut quads, draw));
    });
    // Something else is seen each time, and the picture is full every now and then.
    let (mut atlas, mut size) = (Box::new(Atlas::<2048>::new(256)), 0_u8);
    bench("frame-full", count(&prose), &mut || {
        size = size.wrapping_add(1) % 12;
        let style = style(inter, 12.0 + f32::from(size));
        black_box(atlas.frame(&mut Boxes, 1.0, &mut quads, |painter| {
            prose.iter().for_each(|text| painter.text(text, &style, 0.3, 20.0));
        }));
    });
    assert!(found, "unknown benchmark");
}
