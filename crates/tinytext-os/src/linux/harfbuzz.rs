//! HarfBuzz, as much of it as is needed here. It says which glyphs of a font a letter is made of, and where an accent goes.

use crate::Error;
use crate::linux::library::{Owned, library};
use core::ffi::{c_char, c_int, c_uint, c_void};
use core::ptr;
use core::slice;
use std::rc::Rc;

const MEMORY_MODE_READONLY: c_int = 1;
const WEIGHT: u32 = u32::from_be_bytes(*b"wght");
/// More than any font has that text was measured with.
const AXES: usize = 8;

/// `hb_ot_var_axis_info_t`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AxisInfo {
    index: c_uint,
    tag: u32,
    name: c_uint,
    flags: c_uint,
    min: f32,
    default: f32,
    max: f32,
    reserved: c_uint,
}

/// `hb_glyph_info_t`.
#[repr(C)]
struct GlyphInfo {
    codepoint: u32,
    mask: u32,
    cluster: u32,
    vars: [u32; 2],
}

/// `hb_glyph_position_t`.
#[repr(C)]
struct GlyphPosition {
    x_advance: i32,
    y_advance: i32,
    x_offset: i32,
    y_offset: i32,
    var: u32,
}

library!(HarfBuzz, "libharfbuzz.so.0", {
    fn hb_blob_create(
        data: *const c_char,
        length: c_uint,
        mode: c_int,
        user_data: *mut c_void,
        destroy: *const c_void,
    ) -> *mut c_void;
    fn hb_blob_destroy(blob: *mut c_void);
    fn hb_face_create(blob: *mut c_void, index: c_uint) -> *mut c_void;
    fn hb_face_destroy(face: *mut c_void);
    fn hb_ot_var_get_axis_infos(face: *mut c_void, start: c_uint, count: *mut c_uint, axes: *mut AxisInfo) -> c_uint;
    fn hb_font_create(face: *mut c_void) -> *mut c_void;
    fn hb_font_destroy(font: *mut c_void);
    fn hb_font_get_nominal_glyph(font: *mut c_void, character: u32, glyph: *mut u32) -> c_int;
    fn hb_font_set_scale(font: *mut c_void, x: c_int, y: c_int);
    fn hb_font_set_var_coords_design(font: *mut c_void, coordinates: *const f32, count: c_uint);
    fn hb_buffer_create() -> *mut c_void;
    fn hb_buffer_destroy(buffer: *mut c_void);
    fn hb_buffer_reset(buffer: *mut c_void);
    fn hb_buffer_add_utf8(buffer: *mut c_void, text: *const c_char, length: c_int, from: c_uint, count: c_int);
    fn hb_buffer_guess_segment_properties(buffer: *mut c_void);
    fn hb_buffer_get_glyph_infos(buffer: *mut c_void, count: *mut c_uint) -> *const GlyphInfo;
    fn hb_buffer_get_glyph_positions(buffer: *mut c_void, count: *mut c_uint) -> *const GlyphPosition;
    fn hb_shape(font: *mut c_void, buffer: *mut c_void, features: *const c_void, count: c_uint);
});

/// A part of a letter, and where it goes from the pen, in 1/64 of a pixel.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub id: u32,
    pub right: i32,
    pub up: i32,
}

/// Takes text in one font apart.
pub struct Shaper {
    api: &'static HarfBuzz,
    font: Owned,
    buffer: Owned,
    /// Where the font is on each of its axes.
    axes: Vec<f32>,
    /// HarfBuzz reads from this for as long as there is a font.
    _font: Rc<[u8]>,
}

impl Shaper {
    /// Takes a font at a weight, if it is to have one. It is an error if it can not have it, as it would be drawn with another.
    pub fn new(bytes: &Rc<[u8]>, weight: Option<f32>) -> Result<Self, Error> {
        let length = c_uint::try_from(bytes.len()).map_err(|_| Error::new("a font is too large"))?;
        let api = HarfBuzz::get()?;
        // SAFETY: `bytes` is as long as it says, and is kept in the same place for as long as the font is there. Nothing has to be done when it is
        // let go of.
        let blob = unsafe {
            let blob =
                (api.hb_blob_create)(bytes.as_ptr().cast(), length, MEMORY_MODE_READONLY, ptr::null_mut(), ptr::null());
            Owned::new(blob, api.hb_blob_destroy)
        }?;
        // SAFETY: The blob is alive, and the face keeps it.
        let face = unsafe { Owned::new((api.hb_face_create)(blob.as_ptr(), 0), api.hb_face_destroy) }?;
        // SAFETY: The face is alive, and the font keeps it.
        let font = unsafe { Owned::new((api.hb_font_create)(face.as_ptr()), api.hb_font_destroy) }?;
        // SAFETY: There is nothing that it needs.
        let buffer = unsafe { Owned::new((api.hb_buffer_create)(), api.hb_buffer_destroy) }?;
        let mut shaper = Self { api, font, buffer, axes: vec![], _font: bytes.clone() };
        if let Some(weight) = weight {
            shaper.axes =
                axes_at(api, &face, weight).ok_or(Error::new("a font does not have the weights 400 and 600"))?;
            let count = c_uint::try_from(shaper.axes.len()).unwrap_or(0);
            // SAFETY: There are `count` numbers, which are copied, and the font is alive.
            unsafe { (api.hb_font_set_var_coords_design)(shaper.font.as_ptr(), shaper.axes.as_ptr(), count) };
        }
        Ok(shaper)
    }

    pub fn axes(&self) -> &[f32] {
        &self.axes
    }

    /// Writes down what a letter is made of. Says whether the font has all of it.
    pub fn shape(&mut self, text: &str, size_px: u16, glyphs: &mut Vec<Glyph>) -> bool {
        glyphs.clear();
        let mut chars = text.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            // Most are in the font, and nothing in these fonts would have another glyph stand for one that is alone.
            let mut id = 0;
            // SAFETY: The font is alive, and it only writes to `id`.
            let is_there = unsafe { (self.api.hb_font_get_nominal_glyph)(self.font.as_ptr(), c.into(), &raw mut id) };
            if is_there != 0 && id != 0 {
                glyphs.push(Glyph { id, right: 0, up: 0 });
                return true;
            }
            // It may still be put together from a letter and an accent that are.
        }
        let (Ok(length), scale) = (c_int::try_from(text.len()), i32::from(size_px).saturating_mul(64)) else {
            return false;
        };
        let (api, font, buffer) = (self.api, self.font.as_ptr(), self.buffer.as_ptr());
        // SAFETY: Both are alive and nobody else has them. `text` is as long as it says, and is copied.
        unsafe {
            (api.hb_font_set_scale)(font, scale, scale);
            (api.hb_buffer_reset)(buffer);
            (api.hb_buffer_add_utf8)(buffer, text.as_ptr().cast(), length, 0, length);
            (api.hb_buffer_guess_segment_properties)(buffer);
            (api.hb_shape)(font, buffer, ptr::null(), 0);
        }
        let mut pen = (0_i32, 0_i32);
        glyphs.extend(self.infos().iter().zip(self.positions()).map(|(info, at)| {
            let (right, up) = (pen.0.saturating_add(at.x_offset), pen.1.saturating_add(at.y_offset));
            pen = (pen.0.saturating_add(at.x_advance), pen.1.saturating_add(at.y_advance));
            Glyph { id: info.codepoint, right, up }
        }));
        !glyphs.is_empty() && glyphs.iter().all(|glyph| glyph.id != 0)
    }

    fn infos(&self) -> &[GlyphInfo] {
        let mut count = 0;
        // SAFETY: The buffer is alive.
        let first = unsafe { (self.api.hb_buffer_get_glyph_infos)(self.buffer.as_ptr(), &raw mut count) };
        // SAFETY: There are as many as it says until the buffer is written to, and that takes `&mut self`.
        unsafe { self.array(first, count) }
    }

    fn positions(&self) -> &[GlyphPosition] {
        let mut count = 0;
        // SAFETY: The buffer is alive.
        let first = unsafe { (self.api.hb_buffer_get_glyph_positions)(self.buffer.as_ptr(), &raw mut count) };
        // SAFETY: There are as many as it says until the buffer is written to, and that takes `&mut self`.
        unsafe { self.array(first, count) }
    }

    /// # Safety
    ///
    /// If `first` is not null, there have to be `count` from there on for as long as `self` is borrowed.
    unsafe fn array<T>(&self, first: *const T, count: c_uint) -> &[T] {
        if first.is_null() {
            return &[];
        }
        // SAFETY: The caller has promised it.
        unsafe { slice::from_raw_parts(first, count as usize) }
    }
}

/// Where a font is on each of its axes with this weight. Nothing if it can not have it.
fn axes_at(api: &HarfBuzz, face: &Owned, weight: f32) -> Option<Vec<f32>> {
    let (mut axes, mut count) = ([AxisInfo::default(); AXES], AXES as c_uint);
    // SAFETY: There is room for `count` axes, and it says how many it has written. The face is alive.
    unsafe { (api.hb_ot_var_get_axis_infos)(face.as_ptr(), 0, &raw mut count, axes.as_mut_ptr()) };
    let axes = axes.get(..count as usize)?;
    let has_weight = axes.iter().any(|axis| axis.tag == WEIGHT && (axis.min..=axis.max).contains(&weight));
    has_weight.then(|| axes.iter().map(|axis| if axis.tag == WEIGHT { weight } else { axis.default }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_that_is_not_there_is_put_together() {
        let font = Rc::<[u8]>::from(&include_bytes!("../../tests/fonts/Inter.ttf")[..]);
        let (mut shaper, mut glyphs) = (Shaper::new(&font, Some(400.0)).unwrap(), vec![]);
        let mut shape = |text: &str| shaper.shape(text, 32, &mut glyphs).then(|| glyphs.clone());
        let [a, both, apart] = ["a", "\u{101}", "a\u{304}"].map(|text| shape(text).unwrap());
        assert_eq!((a.len(), both.len()), (1, 2));
        // It is the letter of this font, and not of another one.
        assert_eq!(both[0].id, a[0].id);
        assert_eq!(
            both.iter().map(|glyph| glyph.id).collect::<Vec<_>>(),
            apart.iter().map(|glyph| glyph.id).collect::<Vec<_>>()
        );
        assert!(shape("\u{416}").is_none());
    }
}
