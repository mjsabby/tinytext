//! DirectWrite, as much of it as is needed here. It says what a letter is made of, and how much of each pixel that covers.

use crate::Error;
use crate::letter::Bounds;
use core::ffi::c_void;
use core::mem::ManuallyDrop;
use core::slice;
use std::sync::{Arc, Mutex, PoisonError};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_AXIS_RANGE, DWRITE_FONT_AXIS_TAG_WEIGHT, DWRITE_FONT_AXIS_VALUE,
    DWRITE_FONT_FACE_TYPE_UNKNOWN, DWRITE_FONT_FILE_TYPE_UNKNOWN, DWRITE_FONT_SIMULATIONS_NONE,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_GLYPH_OFFSET, DWRITE_GLYPH_RUN,
    DWRITE_GLYPH_RUN_DESCRIPTION, DWRITE_GRID_FIT_MODE_DISABLED, DWRITE_MATRIX, DWRITE_MEASURING_MODE,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC, DWRITE_STRIKETHROUGH,
    DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, DWRITE_TEXT_METRICS, DWRITE_TEXTURE_ALIASED_1x1, DWRITE_UNDERLINE,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteFontFace,
    IDWriteFontFace5, IDWriteFontFile, IDWriteInMemoryFontFileLoader, IDWriteInlineObject, IDWritePixelSnapping_Impl,
    IDWriteTextFormat3, IDWriteTextLayout, IDWriteTextRenderer, IDWriteTextRenderer_Impl,
};
use windows_core::{BOOL, HSTRING, IUnknown, Interface, PCWSTR, Ref, implement, w};

/// More than any font has that text was measured with.
const AXES: usize = 8;
/// No letter is as wide.
const ANY_WIDTH: f32 = 65_536.0;

/// Makes everything else, and keeps the fonts that are in memory.
pub struct Factory {
    factory: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
}

impl Factory {
    pub fn new() -> Result<Self, Error> {
        let why = |why| Error::because("there is no DirectWrite as of Windows 10", why);
        // SAFETY: There is nothing that it needs.
        let factory: IDWriteFactory5 = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.map_err(why)?;
        // SAFETY: The factory is alive.
        let loader = unsafe { factory.CreateInMemoryFontFileLoader() }.map_err(why)?;
        // SAFETY: Both are alive. It is unregistered when this goes.
        unsafe { factory.RegisterFontFileLoader(&loader) }.map_err(why)?;
        Ok(Self { factory, loader })
    }

    /// Takes a copy of a font.
    pub fn file(&self, bytes: &[u8]) -> Result<IDWriteFontFile, Error> {
        let size = u32::try_from(bytes.len()).map_err(|_| Error::new("a font is too large"))?;
        // SAFETY: There are `size` bytes, and they are copied, as nobody is said to own them.
        let file = unsafe {
            self.loader.CreateInMemoryFontFileReference(&self.factory, bytes.as_ptr().cast(), size, None::<&IUnknown>)
        };
        file.map_err(|why| Error::because("DirectWrite does not take a font", why))
    }

    /// A font at a weight, if it is to have one. It is an error if it can not have it, as it would be drawn with another.
    pub fn font(&self, file: &IDWriteFontFile, weight: Option<f32>) -> Result<Font, Error> {
        let why = |why| Error::because("DirectWrite does not take a font", why);
        let (mut is_known, mut kind, mut count) = (BOOL(0), DWRITE_FONT_FILE_TYPE_UNKNOWN, 0);
        let mut face_type = DWRITE_FONT_FACE_TYPE_UNKNOWN;
        // SAFETY: The file is alive, and it only writes to these four.
        unsafe { file.Analyze(&raw mut is_known, &raw mut kind, Some(&raw mut face_type), &raw mut count) }
            .map_err(why)?;
        if !is_known.as_bool() {
            return Err(Error::new("DirectWrite does not know the format of a font"));
        }
        let files = [Some(file.clone())];
        // SAFETY: The file is alive, and the face keeps it.
        let face = unsafe { self.factory.CreateFontFace(face_type, &files, 0, DWRITE_FONT_SIMULATIONS_NONE) };
        let face = face.map_err(why)?;
        let Some(weight) = weight else { return Ok(Font(face)) };

        let varied = face.cast::<IDWriteFontFace5>().map_err(why)?;
        // SAFETY: The face is alive.
        let resource = unsafe { varied.GetFontResource() }.map_err(why)?;
        // SAFETY: The resource is alive.
        let count = unsafe { resource.GetFontAxisCount() } as usize;
        let mut ranges = [DWRITE_FONT_AXIS_RANGE::default(); AXES];
        let ranges = ranges.get_mut(..count).ok_or(Error::new("a font has too many axes"))?;
        // SAFETY: The resource is alive, and there is room for as many as it has.
        unsafe { resource.GetFontAxisRanges(ranges) }.map_err(why)?;
        let has_weight = |range: &DWRITE_FONT_AXIS_RANGE| {
            range.axisTag == DWRITE_FONT_AXIS_TAG_WEIGHT && (range.minValue..=range.maxValue).contains(&weight)
        };
        if !ranges.iter().any(has_weight) {
            return Err(Error::new("a font does not have the weights 400 and 600"));
        }
        let axes = [DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT, value: weight }];
        // SAFETY: The resource is alive. All other axes are where they are by themselves.
        let face = unsafe { resource.CreateFontFace(DWRITE_FONT_SIMULATIONS_NONE, &axes) }.map_err(why)?;
        Ok(Font(face.into()))
    }

    /// A font in memory with all its weights, as something that text can be laid out in.
    pub fn family_of(&self, file: &IDWriteFontFile) -> Result<Family, Error> {
        let make = || {
            // SAFETY: The factory is alive.
            let builder = unsafe { self.factory.CreateFontSetBuilder() }?;
            // SAFETY: Both are alive, and the builder keeps the file.
            unsafe { builder.AddFontFile(file) }?;
            // SAFETY: The builder is alive.
            let set = unsafe { builder.CreateFontSet() }?;
            // SAFETY: Both are alive, and the collection keeps the set.
            let fonts = unsafe { self.factory.CreateFontCollectionFromFontSet(&set) }?;
            // SAFETY: The collection is alive, and has one family at least, as it is an error otherwise.
            let names = unsafe { fonts.GetFontFamily(0)?.GetFamilyNames() }?;
            // SAFETY: There is always a first name.
            let length = unsafe { names.GetStringLength(0) }? as usize;
            // It ends with a 0.
            let mut name = vec![0; length.saturating_add(1)];
            // SAFETY: There is room for the name.
            unsafe { names.GetString(0, &mut name) }?;
            name.truncate(length);
            Ok(Family { name: HSTRING::from_wide(&name), fonts: Some(fonts.cast()?) })
        };
        make().map_err(|why: windows_core::Error| Error::because("DirectWrite does not take a font", why))
    }

    /// Takes text apart into what it is drawn with. What the family lacks comes from the system.
    pub fn layout(&self, text: &str, family: &Family, weight: i32, size_px: u16) -> Option<Layout> {
        let (text, name) = (text.encode_utf16().collect::<Vec<_>>(), PCWSTR(family.name.as_ptr()));
        // SAFETY: All of them are alive, and the name ends with a 0.
        let format = unsafe {
            self.factory.CreateTextFormat(
                name,
                family.fonts.as_ref(),
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_px.into(),
                w!("en-us"),
            )
        };
        let format = format.ok()?;
        if let Ok(format) = format.cast::<IDWriteTextFormat3>() {
            // A font with all weights is at this one then, and not at the nearest that has a name.
            let axes = [DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT, value: weight as f32 }];
            // SAFETY: The format is alive, and the values are copied.
            let _ = unsafe { format.SetFontAxisValues(&axes) };
        }
        // SAFETY: The factory and the format are alive, and the text is copied.
        let layout = unsafe { self.factory.CreateTextLayout(&text, &format, ANY_WIDTH, ANY_WIDTH) }.ok()?;
        // SAFETY: The layout is alive.
        unsafe { layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP) }.ok()?;
        Some(Layout(layout))
    }

    /// Writes down how much of each pixel a part of a letter covers that begins `shift` pixels right of the pen. Nothing if there is nothing to see.
    pub fn cover(&self, run: &Run, shift: f32, pixels: &mut Vec<u8>) -> Option<Bounds> {
        let mut raw = run.as_raw()?;
        // A part of a pixel is given like this by all browsers, and so it is the one that is known to be heeded.
        let moved = DWRITE_MATRIX { m11: 1.0, m22: 1.0, dx: run.right + shift, ..Default::default() };
        // SAFETY: What `raw` points to is in `run`. All letters are drawn as they are, with nothing moved to whole pixels.
        let analysis = unsafe {
            self.factory.CreateGlyphRunAnalysis(
                &raw const raw,
                Some(&raw const moved),
                DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC,
                DWRITE_MEASURING_MODE_NATURAL,
                DWRITE_GRID_FIT_MODE_DISABLED,
                DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                0.0,
                0.0,
            )
        };
        // SAFETY: Nobody looks at it any more.
        unsafe { ManuallyDrop::drop(&mut raw.fontFace) };
        let analysis = analysis.ok()?;
        // It is called aliased, and is the one for shades of gray as well.
        // SAFETY: The analysis is alive.
        let found = unsafe { analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1) }.ok()?;
        let [w, h] = [found.right.checked_sub(found.left)?, found.bottom.checked_sub(found.top)?];
        let bounds = Bounds::new(found.left, found.top.checked_neg()?, w, h)?;
        pixels.clear();
        pixels.resize(usize::from(bounds.w).checked_mul(bounds.h.into())?, 0);
        // SAFETY: The analysis is alive, and there is a byte for each pixel.
        unsafe { analysis.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &raw const found, pixels) }.ok()?;
        Some(bounds)
    }
}

impl Drop for Factory {
    fn drop(&mut self) {
        // SAFETY: Both are alive, and it was registered. What was made of it keeps what it needs.
        let _ = unsafe { self.factory.UnregisterFontFileLoader(&self.loader) };
    }
}

/// Fonts of one name, in memory or of the system.
pub struct Family {
    name: HSTRING,
    fonts: Option<IDWriteFontCollection>,
}

impl Family {
    pub fn of_system(name: &str) -> Self {
        Self { name: name.into(), fonts: None }
    }
}

/// One of the fonts that text was measured with, at a weight.
pub struct Font(IDWriteFontFace);

impl Font {
    /// What a character is drawn with. Nothing if the font does not have it.
    pub fn run(&self, c: char, size_px: u16) -> Option<Run> {
        let (c, mut glyph) = (u32::from(c), 0);
        // SAFETY: There is one character, and room for one glyph. The face is alive.
        unsafe { self.0.GetGlyphIndices(&raw const c, 1, &raw mut glyph) }.ok()?;
        (glyph != 0).then(|| Run {
            face: self.0.clone(),
            size: size_px.into(),
            glyphs: vec![glyph],
            advances: vec![0.0],
            offsets: vec![DWRITE_GLYPH_OFFSET::default()],
            is_sideways: BOOL(0),
            bidi_level: 0,
            right: 0.0,
            down: 0.0,
        })
    }
}

/// Glyphs of one font next to each other.
#[derive(Clone)]
pub struct Run {
    face: IDWriteFontFace,
    size: f32,
    glyphs: Vec<u16>,
    /// As many as there are glyphs.
    advances: Vec<f32>,
    /// Likewise.
    offsets: Vec<DWRITE_GLYPH_OFFSET>,
    is_sideways: BOOL,
    bidi_level: u32,
    /// How far right of the pen it begins.
    right: f32,
    /// How far its baseline is below the top of its layout.
    down: f32,
}

impl Run {
    pub fn down(&self) -> f32 {
        self.down
    }

    /// The same as DirectWrite has it. It points into this one, and its face has to be dropped.
    fn as_raw(&self) -> Option<DWRITE_GLYPH_RUN> {
        Some(DWRITE_GLYPH_RUN {
            glyphCount: self.glyphs.len().min(self.advances.len()).min(self.offsets.len()).try_into().ok()?,
            fontFace: ManuallyDrop::new(Some(self.face.clone())),
            fontEmSize: self.size,
            glyphIndices: self.glyphs.as_ptr(),
            glyphAdvances: self.advances.as_ptr(),
            glyphOffsets: self.offsets.as_ptr(),
            isSideways: self.is_sideways,
            bidiLevel: self.bidi_level,
        })
    }

    /// # Safety
    ///
    /// It has to point to as many of everything as it says.
    unsafe fn from_raw(raw: &DWRITE_GLYPH_RUN, right: f32, down: f32) -> Option<Self> {
        let count = raw.glyphCount as usize;
        // SAFETY: The caller has promised it.
        let (glyphs, advances, offsets) = unsafe {
            (copied(raw.glyphIndices, count), copied(raw.glyphAdvances, count), copied(raw.glyphOffsets, count))
        };
        Some(Self {
            face: (*raw.fontFace).clone()?,
            size: raw.fontEmSize,
            glyphs,
            advances,
            offsets,
            is_sideways: raw.isSideways,
            bidi_level: raw.bidiLevel,
            right,
            down,
        })
    }

    /// Whether the font lacks some of it. What is not to be seen may be missing, and takes no room then.
    fn lacks_something(&self) -> bool {
        self.glyphs.iter().zip(&self.advances).any(|(glyph, advance)| *glyph == 0 && *advance != 0.0)
    }
}

/// A copy of what is there, or as many of what stands for nothing.
///
/// # Safety
///
/// If `first` is not null, there have to be `count` from there on.
unsafe fn copied<T: Clone + Default>(first: *const T, count: usize) -> Vec<T> {
    if first.is_null() {
        return vec![T::default(); count];
    }
    // SAFETY: The caller has promised it.
    unsafe { slice::from_raw_parts(first, count) }.to_vec()
}

/// Text that was taken apart.
pub struct Layout(pub(super) IDWriteTextLayout);

impl Layout {
    /// Writes down what it is drawn with. Nothing if no font has it.
    pub fn runs(&self, runs: &mut Vec<Run>) -> Option<()> {
        let found = Arc::new(Mutex::new(vec![]));
        let collector: IDWriteTextRenderer = Collector(found.clone()).into();
        // SAFETY: Both are alive. Nothing is kept once it is done.
        unsafe { self.0.Draw(None, &collector, 0.0, 0.0) }.ok()?;
        runs.append(&mut found.lock().unwrap_or_else(PoisonError::into_inner));
        (!runs.is_empty() && !runs.iter().any(Run::lacks_something)).then_some(())
    }

    /// How wide and high it is.
    pub fn size(&self) -> Option<[f32; 2]> {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: The layout is alive, and it only writes to `metrics`.
        unsafe { self.0.GetMetrics(&raw mut metrics) }.ok()?;
        Some([metrics.widthIncludingTrailingWhitespace, metrics.height])
    }
}

/// Draws nothing, and writes down what there is to draw.
#[implement(IDWriteTextRenderer)]
struct Collector(Arc<Mutex<Vec<Run>>>);

impl IDWritePixelSnapping_Impl for Collector_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> windows_core::Result<BOOL> {
        Ok(true.into())
    }

    fn GetCurrentTransform(&self, _: *const c_void, transform: *mut DWRITE_MATRIX) -> windows_core::Result<()> {
        let same = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() };
        // SAFETY: DirectWrite asks for it to be written there.
        unsafe { transform.write(same) };
        Ok(())
    }

    fn GetPixelsPerDip(&self, _: *const c_void) -> windows_core::Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Collector_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const c_void,
        right: f32,
        down: f32,
        _: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> windows_core::Result<()> {
        // SAFETY: DirectWrite gives a run that is there until this returns, or nothing.
        let run = unsafe { run.as_ref().and_then(|run| Run::from_raw(run, right, down)) };
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend(run);
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<IUnknown>,
    ) -> windows_core::Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Ref<IUnknown>,
    ) -> windows_core::Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: Ref<IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<IUnknown>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
}
