//! CoreText on a bitmap of CoreGraphics, as much of both as is needed here.

use crate::Error;
use crate::native::Format;
use core::ptr::{self, NonNull};
use core::slice;
use objc2_core_foundation::{
    CFAttributedString, CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGAffineTransform,
    CGFloat,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextGetBytesPerRow, CGBitmapContextGetData, CGColorSpace, CGContext,
    CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_core_text::{
    CTFont, CTFontDescriptor, CTFontManagerCreateFontDescriptorFromData, CTLine, CTRun, kCTFontAttributeName,
    kCTFontVariationAttribute, kCTFontVariationAxisIdentifierKey, kCTFontVariationAxisMaximumValueKey,
    kCTFontVariationAxisMinimumValueKey, kCTForegroundColorFromContextAttributeName,
};

const WEIGHT: i32 = i32::from_be_bytes(*b"wght");
/// Changes nothing.
const SAME: CGAffineTransform = CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

/// A font at a weight. It is made anew for each size, which CoreText remembers by itself.
pub struct Font(CFRetained<CTFontDescriptor>);

impl Font {
    /// Takes a copy of a font in memory, at a weight if it is to have one. It is an error if it can not have it, as it would be drawn with another.
    pub fn new(bytes: &[u8], weight: Option<f64>) -> Result<Self, Error> {
        // SAFETY: The data is alive. What is no font gives nothing.
        let font = unsafe { CTFontManagerCreateFontDescriptorFromData(&CFData::from_bytes(bytes)) };
        let font = Self(font.ok_or(Error::new("CoreText does not take a font"))?);
        let Some(weight) = weight else { return Ok(font) };
        if !font.has_weight(weight) {
            return Err(Error::new("a font does not have the weights 400 and 600"));
        }
        let axes = CFDictionary::from_slices(&[&*CFNumber::new_i32(WEIGHT)], &[&*CFNumber::new_f64(weight)]);
        // SAFETY: It is a string that is always there.
        let name = unsafe { kCTFontVariationAttribute };
        let about = CFDictionary::<CFString, CFType>::from_slices(&[name], &[axes.as_ref()]);
        // SAFETY: Under this name there has to be a dictionary of numbers with their axes, and so there is.
        Ok(Self(unsafe { font.0.copy_with_attributes(about.as_opaque()) }))
    }

    /// A font of the system, or the one it has instead.
    pub fn of_system(name: &str) -> Self {
        // SAFETY: There is no name that is not allowed.
        Self(unsafe { CTFontDescriptor::with_name_and_size(&CFString::from_str(name), 0.0) })
    }

    fn at(&self, size_px: u16) -> CFRetained<CTFont> {
        // SAFETY: The descriptor is alive, and no transform is the one that changes nothing.
        unsafe { CTFont::with_font_descriptor(&self.0, size_px.into(), ptr::null()) }
    }

    fn has_weight(&self, weight: f64) -> bool {
        // SAFETY: The font is alive.
        let Some(axes) = (unsafe { self.at(16).variation_axes() }) else { return false };
        // SAFETY: It is an array of dictionaries from strings to numbers and a few other things.
        let axes = unsafe { axes.cast_unchecked::<CFDictionary<CFString, CFType>>() };
        // SAFETY: These are strings that are always there.
        let keys = unsafe {
            [
                kCTFontVariationAxisIdentifierKey,
                kCTFontVariationAxisMinimumValueKey,
                kCTFontVariationAxisMaximumValueKey,
            ]
        };
        axes.iter().any(|axis| {
            let number = |key: &CFString| axis.get(key)?.downcast::<CFNumber>().ok()?.as_f64();
            let [Some(tag), Some(min), Some(max)] = keys.map(number) else { return false };
            tag == f64::from(WEIGHT) && (min..=max).contains(&weight)
        })
    }

    /// Whether the font has the first character of a text.
    pub fn has_start_of(&self, text: &str) -> bool {
        let mut units = [0; 2];
        let Some(c) = text.chars().next() else { return false };
        let (units, mut glyphs) = (c.encode_utf16(&mut units), [0; 2]);
        let count = isize::try_from(units.len()).unwrap_or(0);
        let (units, glyphs) = (NonNull::from(units).cast(), NonNull::from(&mut glyphs).cast());
        // SAFETY: There are `count` units, and there is room for as many glyphs. The font is alive.
        unsafe { self.at(16).glyphs_for_characters(units, glyphs, count) }
    }

    /// Takes text apart into what it is drawn with. What the font lacks comes from the system. Nothing if no font has it.
    pub fn line(&self, text: &str, size_px: u16) -> Option<Line> {
        let (text, font) = (CFString::from_str(text), self.at(size_px));
        // SAFETY: These are strings that are always there.
        let names = unsafe { [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName] };
        let about =
            CFDictionary::<CFString, CFType>::from_slices(&names, &[font.as_ref(), CFBoolean::new(true).as_ref()]);
        // SAFETY: Under these names there have to be a font and a boolean, and so there are.
        let text = unsafe { CFAttributedString::new(None, Some(&text), Some(about.as_opaque())) }?;
        // SAFETY: The text is alive.
        let line = unsafe { CTLine::with_attributed_string(&text) };
        // SAFETY: The line is alive.
        let runs = unsafe { line.glyph_runs() };
        // SAFETY: It is an array of runs.
        let runs = unsafe { runs.cast_unchecked::<CTRun>() };
        (!runs.is_empty() && !runs.iter().any(|run| is_last_resort(&run))).then_some(Line(line))
    }
}

/// Whether nothing better was found than a font that has a box for everything.
fn is_last_resort(run: &CTRun) -> bool {
    // SAFETY: The run is alive.
    let about = unsafe { run.attributes() };
    // SAFETY: It is a dictionary from strings to whatever they stand for.
    let about = unsafe { about.cast_unchecked::<CFString, CFType>() };
    // SAFETY: It is a string that is always there.
    let font = about.get(unsafe { kCTFontAttributeName }).and_then(|font| font.downcast::<CTFont>().ok());
    // SAFETY: The font is alive.
    font.is_some_and(|font| unsafe { font.post_script_name() }.to_string().contains("LastResort"))
}

/// Text that was taken apart.
pub struct Line(CFRetained<CTLine>);

impl Line {
    /// How wide it is, and how far it reaches above the baseline and below it, as far as the font says so.
    pub fn size(&self) -> [f32; 3] {
        let (mut above, mut below): (CGFloat, CGFloat) = (0.0, 0.0);
        // SAFETY: The line is alive, and it only writes to these two.
        let w = unsafe { self.0.typographic_bounds(&raw mut above, &raw mut below, ptr::null_mut()) };
        [w as f32, above as f32, below as f32]
    }
}

/// A picture that letters are drawn into one after the other.
pub struct Canvas {
    context: CFRetained<CGContext>,
    format: Format,
    side: u16,
    /// From one row to the next, in bytes.
    stride: usize,
}

impl Canvas {
    /// With a byte for each pixel, or with red, green, blue and alpha.
    pub fn new(format: Format, side: u16) -> Result<Self, Error> {
        let why = Error::new("CoreGraphics gives no picture");
        let (space, alpha, size) = if format == Format::Coverage {
            (CGColorSpace::new_device_gray(), CGImageAlphaInfo::None, 1)
        } else {
            // SAFETY: It is a string that is always there.
            let name = unsafe { kCGColorSpaceSRGB };
            (CGColorSpace::with_name(Some(name)), CGImageAlphaInfo::PremultipliedLast, 4)
        };
        let info = alpha.0 | if size == 4 { CGImageByteOrderInfo::Order32Big.0 } else { 0 };
        let wide = usize::from(side);
        // SAFETY: It takes memory for the pixels by itself, and as many bytes for a row as it likes.
        let context = unsafe { CGBitmapContextCreate(ptr::null_mut(), wide, wide, 8, 0, space.as_deref(), info) };
        let context = context.ok_or(why.clone())?;
        let on = Some(&*context);
        // Letters are drawn as they are and where they are, in shades of gray, and no fatter than they are.
        CGContext::set_allows_antialiasing(on, true);
        CGContext::set_should_antialias(on, true);
        CGContext::set_allows_font_smoothing(on, false);
        CGContext::set_should_smooth_fonts(on, false);
        CGContext::set_allows_font_subpixel_positioning(on, true);
        CGContext::set_should_subpixel_position_fonts(on, true);
        CGContext::set_allows_font_subpixel_quantization(on, false);
        CGContext::set_should_subpixel_quantize_fonts(on, false);
        if size == 4 {
            CGContext::set_rgb_fill_color(on, 1.0, 1.0, 1.0, 1.0);
        } else {
            CGContext::set_gray_fill_color(on, 1.0, 1.0);
        }
        let stride = CGBitmapContextGetBytesPerRow(on);
        let canvas = Self { context, format, side, stride };
        if stride < wide.saturating_mul(size) { Err(why) } else { Ok(canvas) }
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// How wide and high it is.
    pub fn side(&self) -> u16 {
        self.side
    }

    pub fn stride(&self) -> usize {
        self.stride
    }

    /// The first rows, from the top.
    pub fn rows(&mut self, count: u16) -> &mut [u8] {
        let first = CGBitmapContextGetData(Some(&self.context)).cast::<u8>();
        if first.is_null() {
            return &mut [];
        }
        let len = self.stride.saturating_mul(count.min(self.side).into());
        // SAFETY: There are `side` rows of `stride` bytes for as long as the context is there, which are clear when it is made. Nobody else has them, as
        // it takes `&mut self` to draw.
        unsafe { slice::from_raw_parts_mut(first, len) }
    }

    /// Draws text from so many pixels to the right on, and standing on so many from the top, with nothing else in the first rows.
    pub fn draw(&mut self, line: &Line, right: f32, down: u16, rows: u16) {
        self.rows(rows).fill(0);
        let on = Some(&*self.context);
        CGContext::set_text_matrix(on, SAME);
        // It counts from the bottom.
        CGContext::set_text_position(on, right.into(), self.side.saturating_sub(down).into());
        // SAFETY: Both are alive.
        unsafe { line.0.draw(&self.context) };
    }
}
