//! Direct2D on a bitmap of the Windows Imaging Component, as much of both as is needed here. They draw what has colours.

use super::directwrite::Layout;
use core::slice;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory, WICBitmapCacheOnLoad,
    WICBitmapLockRead,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CO_MTA_USAGE_COOKIE, CoCreateInstance, CoDecrementMTAUsage, CoIncrementMTAUsage,
};
use windows_core::{IUnknown, Result};
use windows_numerics::Vector2;

/// Has COM work on this thread for as long as it is there, whatever the program does with it. The thread itself is left as it is: a window wants to
/// say by itself how it is to be used.
struct Com(CO_MTA_USAGE_COOKIE);

impl Com {
    fn new() -> Result<Self> {
        // SAFETY: There is nothing that it needs.
        unsafe { CoIncrementMTAUsage() }.map(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: It is from `CoIncrementMTAUsage`, and is given back once.
        let _ = unsafe { CoDecrementMTAUsage(self.0) };
    }
}

/// A picture that emoji are drawn into one after the other.
///
/// Blue comes first in it. Direct2D draws into no bitmap where red does.
pub struct Canvas {
    target: ID2D1RenderTarget,
    white: ID2D1SolidColorBrush,
    bitmap: IWICBitmap,
    side: u16,
    // This goes last.
    _com: Com,
}

impl Canvas {
    pub fn new(side: u16) -> Result<Self> {
        let com = Com::new()?;
        // SAFETY: COM works on this thread.
        let imaging: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None::<&IUnknown>, CLSCTX_INPROC_SERVER) }?;
        // SAFETY: The factory is alive.
        let bitmap = unsafe {
            imaging.CreateBitmap(side.into(), side.into(), &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)
        }?;
        // SAFETY: There is nothing that it needs.
        let factory: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
        let about = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            // A unit is a pixel then.
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        // SAFETY: Both are alive, and the target keeps the bitmap.
        let target = unsafe { factory.CreateWicBitmapRenderTarget(&bitmap, &raw const about) }?;
        // SAFETY: The target is alive.
        unsafe { target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        let white = D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        // SAFETY: The target is alive.
        let white = unsafe { target.CreateSolidColorBrush(&raw const white, None) }?;
        Ok(Self { target, white, bitmap, side, _com: com })
    }

    /// How wide and high it is.
    pub fn side(&self) -> u16 {
        self.side
    }

    /// Draws a layout with its top-left corner at a place, and takes a copy of everything. Gives how many bytes it is from one row to the next.
    pub fn draw(&self, layout: &Layout, [x, y]: [f32; 2], pixels: &mut Vec<u8>) -> Result<usize> {
        // SAFETY: All of them are alive. What goes wrong in between is said in the end.
        unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&D2D1_COLOR_F::default()));
            self.target.DrawTextLayout(
                Vector2 { x, y },
                &layout.0,
                &self.white,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
            self.target.EndDraw(None, None)
        }?;
        // SAFETY: The bitmap is alive, and nothing is being drawn. All of it is locked until the lock is dropped.
        let lock = unsafe { self.bitmap.Lock(core::ptr::null(), WICBitmapLockRead.0 as u32) }?;
        // SAFETY: The lock is alive.
        let stride = unsafe { lock.GetStride() }?;
        let (mut size, mut first) = (0, core::ptr::null_mut());
        // SAFETY: The lock is alive, and it only writes to these two.
        unsafe { lock.GetDataPointer(&raw mut size, &raw mut first) }?;
        pixels.clear();
        if !first.is_null() {
            // SAFETY: There are `size` bytes for as long as the lock is there, and nobody writes to them.
            pixels.extend_from_slice(unsafe { slice::from_raw_parts(first, size as usize) });
        }
        Ok(stride as usize)
    }
}
