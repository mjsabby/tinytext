//! Pango and Cairo, as much of them as is needed here. They draw what the system has fonts for, and above all emoji.

use crate::Error;
use crate::letter::Bounds;
use crate::linux::library::{Owned, library};
use crate::native::{Format, Raster};
use core::ffi::{CStr, c_char, c_double, c_int, c_uint, c_void};
use core::ptr;
use core::slice;
use std::sync::{Mutex, PoisonError};

/// How many units there are to a pixel.
const SCALE: f32 = 1024.0;
const FORMAT_ARGB32: c_int = 0;
const ANTIALIAS_GRAY: c_int = 2;
const HINT_STYLE_NONE: c_int = 1;
const HINT_METRICS_OFF: c_int = 1;
/// The first pictures are this wide and high.
const SMALLEST_SIDE: u16 = 128;

/// `PangoRectangle`.
#[repr(C)]
#[derive(Default)]
struct Rectangle {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

library!(GObject, "libgobject-2.0.so.0", {
    fn g_object_unref(object: *mut c_void);
});

library!(Pango, "libpango-1.0.so.0", {
    fn pango_font_map_create_context(map: *mut c_void) -> *mut c_void;
    fn pango_context_set_round_glyph_positions(context: *mut c_void, round: c_int);
    fn pango_font_description_new() -> *mut c_void;
    fn pango_font_description_free(font: *mut c_void);
    fn pango_font_description_set_family(font: *mut c_void, family: *const c_char);
    fn pango_font_description_set_weight(font: *mut c_void, weight: c_int);
    fn pango_font_description_set_absolute_size(font: *mut c_void, size: c_double);
    fn pango_layout_new(context: *mut c_void) -> *mut c_void;
    fn pango_layout_set_font_description(layout: *mut c_void, font: *const c_void);
    fn pango_layout_set_single_paragraph_mode(layout: *mut c_void, is_single: c_int);
    fn pango_layout_set_text(layout: *mut c_void, text: *const c_char, length: c_int);
    fn pango_layout_get_unknown_glyphs_count(layout: *mut c_void) -> c_int;
    fn pango_layout_get_extents(layout: *mut c_void, ink: *mut Rectangle, logical: *mut Rectangle);
    fn pango_layout_get_baseline(layout: *mut c_void) -> c_int;
});

library!(PangoCairo, "libpangocairo-1.0.so.0", {
    fn pango_cairo_font_map_new() -> *mut c_void;
    fn pango_cairo_context_set_font_options(context: *mut c_void, options: *const c_void);
    fn pango_cairo_show_layout(cairo: *mut c_void, layout: *mut c_void);
});

library!(Cairo, "libcairo.so.2", {
    fn cairo_font_options_create() -> *mut c_void;
    fn cairo_font_options_destroy(options: *mut c_void);
    fn cairo_font_options_set_antialias(options: *mut c_void, antialias: c_int);
    fn cairo_font_options_set_hint_style(options: *mut c_void, style: c_int);
    fn cairo_font_options_set_hint_metrics(options: *mut c_void, metrics: c_int);
    fn cairo_image_surface_create(format: c_int, width: c_int, height: c_int) -> *mut c_void;
    fn cairo_image_surface_get_data(surface: *mut c_void) -> *mut u8;
    fn cairo_image_surface_get_stride(surface: *mut c_void) -> c_int;
    fn cairo_surface_destroy(surface: *mut c_void);
    fn cairo_surface_flush(surface: *mut c_void);
    fn cairo_surface_mark_dirty(surface: *mut c_void);
    fn cairo_create(surface: *mut c_void) -> *mut c_void;
    fn cairo_destroy(cairo: *mut c_void);
    fn cairo_status(cairo: *mut c_void) -> c_uint;
    fn cairo_set_source_rgba(cairo: *mut c_void, r: c_double, g: c_double, b: c_double, a: c_double);
    fn cairo_move_to(cairo: *mut c_void, x: c_double, y: c_double);
});

/// All of them.
#[derive(Clone, Copy)]
struct Api {
    object: &'static GObject,
    pango: &'static Pango,
    both: &'static PangoCairo,
    cairo: &'static Cairo,
}

/// Something went wrong in Cairo. It draws nothing any more from then on, whatever it is asked for.
#[derive(Debug)]
struct Broken;

/// All threads have to wait for each other here. Cairo keeps the open fonts of a whole process in one place, and now and then a letter fails if two
/// threads are there at once.
static TURN: Mutex<()> = Mutex::new(());

/// A picture that letters are drawn into one after the other, each in its first corner.
struct Canvas {
    api: Api,
    cairo: Owned,
    surface: Owned,
    side: u16,
    /// From one row to the next, in bytes.
    stride: usize,
}

impl Canvas {
    fn new(api: Api, side: u16) -> Result<Self, Error> {
        let lib = api.cairo;
        // SAFETY: There is always a surface, if only one that is of no use.
        let surface = unsafe {
            let surface = (lib.cairo_image_surface_create)(FORMAT_ARGB32, side.into(), side.into());
            Owned::new(surface, lib.cairo_surface_destroy)
        }?;
        // SAFETY: The surface is alive, and `cairo` keeps it.
        let cairo = unsafe { Owned::new((lib.cairo_create)(surface.as_ptr()), lib.cairo_destroy) }?;
        // SAFETY: It is alive.
        let status = unsafe { (lib.cairo_status)(cairo.as_ptr()) };
        // SAFETY: The surface is alive.
        let stride = unsafe { (lib.cairo_image_surface_get_stride)(surface.as_ptr()) };
        match usize::try_from(stride) {
            Ok(stride) if status == 0 && stride >= usize::from(side).saturating_mul(4) => {
                // SAFETY: It is alive.
                unsafe { (lib.cairo_set_source_rgba)(cairo.as_ptr(), 1.0, 1.0, 1.0, 1.0) };
                Ok(Self { api, cairo, surface, side, stride })
            }
            _ => Err(Error::because("Cairo gives no picture", status)),
        }
    }

    /// The first rows.
    fn rows(&mut self, count: u16) -> &mut [u8] {
        let (lib, surface) = (self.api.cairo, self.surface.as_ptr());
        // SAFETY: The surface is alive. What is still to be written to it is written now.
        unsafe { (lib.cairo_surface_flush)(surface) };
        // SAFETY: The surface is alive.
        let first = unsafe { (lib.cairo_image_surface_get_data)(surface) };
        if first.is_null() {
            return &mut [];
        }
        let len = self.stride.saturating_mul(count.min(self.side).into());
        // SAFETY: There are `side` rows of `stride` bytes, which were cleared when the surface was made. Nobody else has them, as it takes `&mut self`
        // to draw.
        unsafe { slice::from_raw_parts_mut(first, len) }
    }

    /// Draws a layout with its top-left corner at a place, and with nothing else within its bounds.
    fn show(&mut self, layout: &Owned, x: f32, y: f32, bounds: Bounds) -> Result<(), Broken> {
        let (stride, width) = (self.stride.max(1), usize::from(bounds.w).saturating_mul(4));
        for row in self.rows(bounds.h).chunks_exact_mut(stride) {
            row.get_mut(..width).unwrap_or_default().fill(0);
        }
        let (lib, cairo) = (self.api.cairo, self.cairo.as_ptr());
        // SAFETY: All of them are alive.
        let status = unsafe {
            (lib.cairo_surface_mark_dirty)(self.surface.as_ptr());
            (lib.cairo_move_to)(cairo, x.into(), y.into());
            (self.api.both.pango_cairo_show_layout)(cairo, layout.as_ptr());
            (lib.cairo_status)(cairo)
        };
        if status == 0 { Ok(()) } else { Err(Broken) }
    }
}

/// Draws text in the fonts of the system.
pub struct Pen {
    layout: Owned,
    font: Owned,
    /// The family, the weight and the size that the layout is set in. It takes a while to look for a font.
    set: Option<(&'static CStr, i32, u16)>,
    canvas: Canvas,
}

impl Pen {
    pub fn new() -> Result<Self, Error> {
        let api = Api { object: GObject::get()?, pango: Pango::get()?, both: PangoCairo::get()?, cairo: Cairo::get()? };
        let Api { object, pango, both, cairo } = api;
        // SAFETY: There is nothing that it needs.
        let map = unsafe { Owned::new((both.pango_cairo_font_map_new)(), object.g_object_unref) }?;
        // SAFETY: The map is alive, and the context keeps it.
        let context =
            unsafe { Owned::new((pango.pango_font_map_create_context)(map.as_ptr()), object.g_object_unref) }?;
        // SAFETY: There is nothing that it needs.
        let options = unsafe { Owned::new((cairo.cairo_font_options_create)(), cairo.cairo_font_options_destroy) }?;
        // SAFETY: Both are alive, and the context takes a copy of the options. Letters are drawn as they are and where they are, whatever is set for
        // the desktop.
        unsafe {
            (cairo.cairo_font_options_set_antialias)(options.as_ptr(), ANTIALIAS_GRAY);
            (cairo.cairo_font_options_set_hint_style)(options.as_ptr(), HINT_STYLE_NONE);
            (cairo.cairo_font_options_set_hint_metrics)(options.as_ptr(), HINT_METRICS_OFF);
            (both.pango_cairo_context_set_font_options)(context.as_ptr(), options.as_ptr());
            (pango.pango_context_set_round_glyph_positions)(context.as_ptr(), 0);
        }
        // SAFETY: The context is alive, and the layout keeps it.
        let layout = unsafe { Owned::new((pango.pango_layout_new)(context.as_ptr()), object.g_object_unref) }?;
        // SAFETY: The layout is alive.
        unsafe { (pango.pango_layout_set_single_paragraph_mode)(layout.as_ptr(), 1) };
        // SAFETY: There is nothing that it needs.
        let font = unsafe { Owned::new((pango.pango_font_description_new)(), pango.pango_font_description_free) }?;
        Ok(Self { layout, font, set: None, canvas: Canvas::new(api, SMALLEST_SIDE)? })
    }

    /// Draws text that begins `shift` pixels right of the pen, in white if it has no colours of its own. Nothing if there is no font for it, or if
    /// there is nothing to see.
    pub fn draw(
        &mut self,
        text: &str,
        family: &'static CStr,
        weight: i32,
        size_px: u16,
        shift: f32,
    ) -> Option<Raster<'_>> {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let bounds = match self.paint(text, family, weight, size_px, shift) {
            Ok(bounds) => bounds?,
            // Somebody else in this process may be using Cairo as well.
            Err(Broken) => {
                *self = Self::new().ok()?;
                self.paint(text, family, weight, size_px, shift).ok()??
            }
        };
        let stride = self.canvas.stride;
        Some(Raster { bounds, format: Format::Argb32, stride, pixels: self.canvas.rows(bounds.h) })
    }

    /// Draws text into the first corner of the canvas, and says which pixels it takes.
    fn paint(
        &mut self,
        text: &str,
        family: &'static CStr,
        weight: i32,
        size_px: u16,
        shift: f32,
    ) -> Result<Option<Bounds>, Broken> {
        let (layout, font, pango) = (self.layout.as_ptr(), self.font.as_ptr(), self.canvas.api.pango);
        let Ok(length) = c_int::try_from(text.len()) else { return Ok(None) };
        if self.set != Some((family, weight, size_px)) {
            // SAFETY: Both are alive. `family` is as long as it says, and everything is copied.
            unsafe {
                (pango.pango_font_description_set_family)(font, family.as_ptr());
                (pango.pango_font_description_set_weight)(font, weight);
                (pango.pango_font_description_set_absolute_size)(font, f64::from(size_px) * f64::from(SCALE));
                (pango.pango_layout_set_font_description)(layout, font);
            }
            self.set = Some((family, weight, size_px));
        }
        // SAFETY: The layout is alive. `text` is as long as it says, and is copied.
        unsafe { (pango.pango_layout_set_text)(layout, text.as_ptr().cast(), length) };
        // SAFETY: The layout is alive.
        let unknown = unsafe { (pango.pango_layout_get_unknown_glyphs_count)(layout) };
        let mut ink = Rectangle::default();
        // SAFETY: The layout is alive. It writes to `ink`, and nowhere if there is nothing to write to.
        unsafe { (pango.pango_layout_get_extents)(layout, &raw mut ink, ptr::null_mut()) };
        // SAFETY: The layout is alive.
        let baseline = unsafe { (pango.pango_layout_get_baseline)(layout) } as f32 / SCALE;
        if unknown > 0 || ink.width <= 0 || ink.height <= 0 {
            return Ok(None);
        }
        let [x, y, w, h] = [ink.x, ink.y, ink.width, ink.height].map(|at| at as f32 / SCALE);
        let Some(bounds) = Bounds::around(x + shift, baseline - y, x + shift + w, y + h - baseline) else {
            return Ok(None);
        };
        let side = bounds.w.max(bounds.h);
        if side > self.canvas.side {
            self.canvas = Canvas::new(self.canvas.api, side.next_power_of_two()).map_err(|_| Broken)?;
        }
        let (left, above) = (shift - f32::from(bounds.left), f32::from(bounds.above) - baseline);
        self.canvas.show(&self.layout, left, above, bounds)?;
        Ok(Some(bounds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linux::library::find;

    #[test]
    fn what_is_broken_is_replaced() {
        let mut pen = Pen::new().unwrap();
        let draw = |pen: &mut Pen| pen.draw("🚀", c"emoji", 400, 64, 0.0).unwrap().pixels.to_vec();
        let wanted = draw(&mut pen);
        // SAFETY: This is what it is in the headers of Cairo.
        let restore: unsafe extern "C" fn(*mut c_void) =
            unsafe { find(&pen.canvas.api.cairo._library, "cairo_restore") }.unwrap();
        // SAFETY: The canvas is alive. It is an error to restore what was never saved, and nothing worse.
        unsafe { restore(pen.canvas.cairo.as_ptr()) };
        assert!(pen.paint("🚀", c"emoji", 400, 64, 0.0).is_err(), "it is not broken");
        assert!(draw(&mut pen) == wanted);
    }
}
