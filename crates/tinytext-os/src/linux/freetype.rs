//! FreeType, as much of it as is needed here. It draws the letters of a font that is in memory.

use crate::Error;
use crate::letter::Bounds;
use crate::linux::library::library;
use crate::native::{Format, Raster};
use core::ffi::{c_char, c_int, c_long, c_short, c_uchar, c_uint, c_ushort, c_void};
use core::mem::offset_of;
use core::ptr::{self, NonNull};
use core::slice;
use std::rc::Rc;

/// An outline is drawn as it is. What the fonts say about whole pixels would move it, and no other system heeds that.
const LOAD_NO_HINTING: i32 = 1 << 1;
const LOAD_NO_BITMAP: i32 = 1 << 3;
const RENDER_MODE_NORMAL: c_int = 0;
const PIXEL_MODE_GRAY: c_uchar = 2;
/// Has a letter drawn 4 times as large in both directions, and made smaller. It is set where the font says that parts of one lie on top of each other,
/// as the edges would be too dark where two of them meet.
const OUTLINE_OVERLAP: c_int = 0x40;
/// Dots that are no larger than this, in 1/64 of a pixel, would be too small, as a few straight lines are taken for a circle.
const SMALL: c_long = 4 * 64;

#[repr(C)]
struct Vector {
    x: c_long,
    y: c_long,
}

#[repr(C)]
struct Generic {
    data: *mut c_void,
    finalizer: *mut c_void,
}

/// The beginning of `FT_FaceRec`.
#[repr(C)]
struct FaceRec {
    num_faces: c_long,
    face_index: c_long,
    face_flags: c_long,
    style_flags: c_long,
    num_glyphs: c_long,
    family_name: *mut c_char,
    style_name: *mut c_char,
    num_fixed_sizes: c_int,
    available_sizes: *mut c_void,
    num_charmaps: c_int,
    charmaps: *mut c_void,
    generic: Generic,
    bbox: [c_long; 4],
    units_per_em: c_ushort,
    ascender: c_short,
    descender: c_short,
    height: c_short,
    max_advance_width: c_short,
    max_advance_height: c_short,
    underline_position: c_short,
    underline_thickness: c_short,
    glyph: *mut GlyphSlotRec,
}

/// `FT_Bitmap`.
#[repr(C)]
struct Bitmap {
    rows: c_uint,
    width: c_uint,
    pitch: c_int,
    buffer: *mut c_uchar,
    num_grays: c_ushort,
    pixel_mode: c_uchar,
    palette_mode: c_uchar,
    palette: *mut c_void,
}

/// `FT_Outline`.
#[repr(C)]
struct Outline {
    n_contours: c_short,
    n_points: c_short,
    points: *mut c_void,
    tags: *mut c_void,
    contours: *mut c_void,
    flags: c_int,
}

/// The beginning of `FT_GlyphSlotRec`.
#[repr(C)]
struct GlyphSlotRec {
    library: *mut c_void,
    face: *mut FaceRec,
    next: *mut GlyphSlotRec,
    glyph_index: c_uint,
    generic: Generic,
    metrics: [c_long; 8],
    linear_hori_advance: c_long,
    linear_vert_advance: c_long,
    advance: Vector,
    format: c_uint,
    bitmap: Bitmap,
    bitmap_left: c_int,
    bitmap_top: c_int,
    outline: Outline,
}

// What a C compiler makes of the headers, where a pointer is 64 bits.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(offset_of!(FaceRec, units_per_em) == 136 && offset_of!(FaceRec, glyph) == 152);
    assert!(offset_of!(GlyphSlotRec, bitmap) == 152 && offset_of!(GlyphSlotRec, bitmap_left) == 192);
    assert!(offset_of!(GlyphSlotRec, metrics) == 48 && offset_of!(GlyphSlotRec, outline) == 200);
    assert!(offset_of!(Outline, flags) == 32 && size_of::<Bitmap>() == 40 && size_of::<Outline>() == 40);
};

library!(FreeType, "libfreetype.so.6", {
    fn FT_Init_FreeType(library: *mut *mut c_void) -> c_int;
    fn FT_Done_FreeType(library: *mut c_void) -> c_int;
    fn FT_New_Memory_Face(
        library: *mut c_void,
        base: *const c_uchar,
        size: c_long,
        index: c_long,
        face: *mut *mut FaceRec,
    ) -> c_int;
    fn FT_Done_Face(face: *mut FaceRec) -> c_int;
    fn FT_Set_Var_Design_Coordinates(face: *mut FaceRec, count: c_uint, coordinates: *const c_long) -> c_int;
    fn FT_Set_Pixel_Sizes(face: *mut FaceRec, width: c_uint, height: c_uint) -> c_int;
    fn FT_Set_Transform(face: *mut FaceRec, matrix: *const c_void, delta: *const Vector);
    fn FT_Load_Glyph(face: *mut FaceRec, glyph: c_uint, flags: i32) -> c_int;
    fn FT_Render_Glyph(slot: *mut GlyphSlotRec, mode: c_int) -> c_int;
});

/// What all fonts belong to. Each of them keeps it, as it takes them along when it goes.
pub struct Library {
    it: NonNull<c_void>,
    api: &'static FreeType,
}

impl Library {
    pub fn new() -> Result<Rc<Self>, Error> {
        let (api, mut it) = (FreeType::get()?, ptr::null_mut());
        // SAFETY: It writes a pointer to where `it` is, and nothing else.
        let code = unsafe { (api.FT_Init_FreeType)(&raw mut it) };
        let it = NonNull::new(it).filter(|_| code == 0);
        it.map(|it| Rc::new(Self { it, api })).ok_or_else(|| Error::because("FreeType does not start", code))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: It is from `FT_Init_FreeType`, and every `Face` is gone, as each keeps an `Rc` of this.
        unsafe { (self.api.FT_Done_FreeType)(self.it.as_ptr()) };
    }
}

/// A font at a weight.
pub struct Face {
    face: NonNull<FaceRec>,
    size_px: u16,
    /// FreeType reads from this for as long as there is a face.
    _font: Rc<[u8]>,
    library: Rc<Library>,
}

impl Face {
    /// `axes` is where the font is on each of its axes. There are none if it has only one weight.
    pub fn new(library: &Rc<Library>, font: &Rc<[u8]>, axes: &[f32]) -> Result<Self, Error> {
        const WHAT: &str = "FreeType does not take a font";
        let (mut face, size) = (ptr::null_mut(), c_long::try_from(font.len()).map_err(|_| Error::new(WHAT))?);
        // SAFETY: `font` is as long as it says, and is kept in the same place for as long as the face is there. The library is alive.
        let code =
            unsafe { (library.api.FT_New_Memory_Face)(library.it.as_ptr(), font.as_ptr(), size, 0, &raw mut face) };
        let face = NonNull::new(face).filter(|_| code == 0).ok_or_else(|| Error::because(WHAT, code))?;
        let face = Self { face, size_px: 0, _font: font.clone(), library: library.clone() };
        if !axes.is_empty() {
            // In 1/65536.
            let axes: Vec<c_long> = axes.iter().map(|at| (at * 65_536.0) as c_long).collect();
            let count = c_uint::try_from(axes.len()).map_err(|_| Error::new(WHAT))?;
            // SAFETY: There are `count` numbers, and the face is alive.
            let code = unsafe { (library.api.FT_Set_Var_Design_Coordinates)(face.face.as_ptr(), count, axes.as_ptr()) };
            if code != 0 {
                return Err(Error::because("FreeType can not give a font a weight", code));
            }
        }
        Ok(face)
    }

    /// Draws a glyph with its origin right of the pen and above the baseline, both in 1/64 of a pixel. Nothing if there is nothing to see.
    pub fn draw(&mut self, glyph: u32, size_px: u16, right: i32, up: i32) -> Option<Raster<'_>> {
        let api = self.library.api;
        if self.size_px != size_px {
            self.size_px = 0;
            // SAFETY: The face is alive.
            let code = unsafe { (api.FT_Set_Pixel_Sizes)(self.face.as_ptr(), 0, size_px.into()) };
            self.size_px = (code == 0).then_some(size_px)?;
        }
        let delta = Vector { x: right.into(), y: up.into() };
        // SAFETY: The face is alive. No matrix is the one that changes nothing, and `delta` is copied.
        unsafe { (api.FT_Set_Transform)(self.face.as_ptr(), ptr::null(), &raw const delta) };
        // SAFETY: The face is alive. A glyph that it does not have is an error, and nothing worse.
        if unsafe { (api.FT_Load_Glyph)(self.face.as_ptr(), glyph, LOAD_NO_HINTING | LOAD_NO_BITMAP) } != 0 {
            return None;
        }
        // SAFETY: The face is alive, and `FaceRec` begins as `FT_FaceRec` does.
        let mut slot = NonNull::new(unsafe { (*self.face.as_ptr()).glyph })?;
        {
            // SAFETY: The slot belongs to the face, and `GlyphSlotRec` begins as `FT_GlyphSlotRec` does. Nobody else has it, as `self` is borrowed.
            let slot = unsafe { slot.as_mut() };
            let [w, h, ..] = slot.metrics;
            if w.min(h) < SMALL {
                slot.outline.flags |= OUTLINE_OVERLAP;
            }
        }
        // SAFETY: A glyph was loaded into the slot.
        if unsafe { (api.FT_Render_Glyph)(slot.as_ptr(), RENDER_MODE_NORMAL) } != 0 {
            return None;
        }
        // SAFETY: The slot belongs to the face, and `GlyphSlotRec` begins as `FT_GlyphSlotRec` does. Nothing writes to it while `self` is borrowed.
        let slot = unsafe { slot.as_ref() };
        let Bitmap { rows, width, pitch, buffer, pixel_mode, .. } = slot.bitmap;
        let (stride, rows, width) =
            (usize::try_from(pitch).ok()?, i32::try_from(rows).ok()?, i32::try_from(width).ok()?);
        let bounds = Bounds::new(slot.bitmap_left, slot.bitmap_top, width, rows)?;
        if pixel_mode != PIXEL_MODE_GRAY || buffer.is_null() || stride < bounds.w.into() {
            return None;
        }
        let len = stride.checked_mul(bounds.h.into())?;
        // SAFETY: A bitmap with a pitch above 0 has `rows` times as many bytes, and stays until the next glyph is loaded. That takes `&mut self`.
        let pixels = unsafe { slice::from_raw_parts(buffer, len) };
        Some(Raster { bounds, format: Format::Coverage, stride, pixels })
    }
}

impl Drop for Face {
    fn drop(&mut self) {
        // SAFETY: It is from `FT_New_Memory_Face`, and its library is still there.
        unsafe { (self.library.api.FT_Done_Face)(self.face.as_ptr()) };
    }
}
