//! Windows. Text is drawn by DirectWrite, from the fonts that it was measured with or from those of the system, and emoji by Direct2D.
//!
//! It takes Windows 10 from version 1709 on, which is the first that gives a font of many weights the one that is asked for.

#[allow(unsafe_code)]
mod directwrite;

#[allow(unsafe_code)]
mod direct2d;

use crate::letter::{LARGEST_LETTER, emoji_text};
use crate::native::{Drawn, Format, Mixed, Raster, Rasterize};
use crate::{Error, FontBlobs};
use direct2d::Canvas;
use directwrite::{Factory, Family, Font, Run};
use tinytext_glyph::FontFace;

pub(crate) struct Rasterizer {
    /// Inter and Inter Tnum at 400, both at 600, and JetBrains Mono.
    fonts: [Font; 5],
    inter: Family,
    mono: Family,
    emoji: Family,
    /// There is none until the first emoji.
    canvas: Option<Canvas>,
    /// What the letter is made of that is drawn.
    runs: Vec<Run>,
    /// How much of each pixel a part of it covers.
    part: Vec<u8>,
    mixed: Mixed,
    /// The pixels of an emoji.
    colors: Vec<u8>,
    /// What an emoji is asked for with.
    text: String,
    factory: Factory,
}

impl Rasterizer {
    pub fn new(fonts: &FontBlobs<'_>) -> Result<Self, Error> {
        let factory = Factory::new()?;
        let [inter, tnum, mono] = [fonts.inter, fonts.inter_tnum, fonts.jetbrains_mono].map(|font| factory.file(font));
        let (inter, tnum, mono) = (inter?, tnum?, mono?);
        let fonts = [
            factory.font(&inter, Some(400.0))?,
            factory.font(&tnum, Some(400.0))?,
            factory.font(&inter, Some(600.0))?,
            factory.font(&tnum, Some(600.0))?,
            factory.font(&mono, None)?,
        ];
        Ok(Self {
            fonts,
            inter: factory.family_of(&inter)?,
            mono: factory.family_of(&mono)?,
            emoji: Family::of_system("Segoe UI Emoji"),
            canvas: None,
            runs: vec![],
            part: vec![],
            mixed: Mixed::default(),
            colors: vec![],
            text: String::new(),
            factory,
        })
    }

    fn draw_text(&mut self, face: FontFace, cluster: &str, size_px: u16, shift: f32) -> Option<Raster<'_>> {
        let (places, family, weight): (&[usize], &Family, i32) = match face {
            FontFace::InterRegular => (&[0], &self.inter, 400),
            FontFace::InterRegularTnum => (&[1, 0], &self.inter, 400),
            FontFace::InterSemiBold => (&[2], &self.inter, 600),
            FontFace::InterSemiBoldTnum => (&[3, 2], &self.inter, 600),
            FontFace::MonoRegular => (&[4], &self.mono, 400),
            FontFace::Emoji => return None,
        };
        self.runs.clear();
        let mut chars = cluster.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let mut fonts = places.iter().filter_map(|place| self.fonts.get(*place));
            self.runs.extend(fonts.find_map(|font| font.run(c, size_px)));
        }
        if self.runs.is_empty() {
            // An accent has to be put in its place, or it takes a font of the system.
            self.factory.layout(cluster, family, weight, size_px)?.runs(&mut self.runs)?;
        }
        let (factory, part) = (&self.factory, &mut self.part);
        self.mixed.draw(&self.runs, |run, with| {
            if let Some(bounds) = factory.cover(run, shift, part) {
                with(&Raster { bounds, format: Format::Coverage, stride: bounds.w.into(), pixels: part });
            }
        })
    }

    fn draw_emoji(&mut self, cluster: &str, size_px: u16) -> Option<Raster<'_>> {
        let layout = self.factory.layout(emoji_text(cluster, &mut self.text), &self.emoji, 400, size_px)?;
        self.runs.clear();
        layout.runs(&mut self.runs)?;
        // Nothing says how far its colours reach, so there is half of its size around it.
        let (size, margin, below) = (layout.size()?, size_px.div_ceil(2), self.runs.first()?.down());
        let down = f32::from(margin) + below.ceil();
        let [w, h] = [size[0] + f32::from(margin), down - below + size[1]].map(|side| side.ceil() + f32::from(margin));
        let drawn = Drawn { w: w as u16, h: h as u16, right: margin, down: down as u16 };
        let side = drawn.w.max(drawn.h);
        if side > LARGEST_LETTER {
            return None;
        }

        let at = [margin.into(), down - below];
        let canvas = self.canvas.take().filter(|canvas| canvas.side() >= side);
        // A canvas can be lost, as when a driver is replaced. Then there is another one.
        let kept = canvas.and_then(|canvas| Some((canvas.draw(&layout, at, &mut self.colors).ok()?, canvas)));
        let (stride, canvas) = match kept {
            Some(kept) => kept,
            None => {
                let canvas = Canvas::new(side.checked_next_power_of_two()?).ok()?;
                (canvas.draw(&layout, at, &mut self.colors).ok()?, canvas)
            }
        };
        self.canvas = Some(canvas);
        drawn.find(&self.colors, stride, Format::Argb32)
    }
}

impl Rasterize for Rasterizer {
    fn draw(&mut self, face: FontFace, cluster: &str, size_px: u16, shift: f32) -> Option<Raster<'_>> {
        match face {
            FontFace::Emoji => self.draw_emoji(cluster, size_px),
            _ => self.draw_text(face, cluster, size_px, shift),
        }
    }
}
