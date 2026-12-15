//! Pixel-exact capture of the window's client area, taken the instant before a
//! theme change. The theme reveal paints this image outside the expanding
//! circle, so the old look stays on screen until the circle reaches it and the
//! live (already re-themed) interface shows inside the circle. Nothing is ever
//! replaced by a flat colour, so there is no flash.
use gpui_kit::{RenderImage, Window};
use std::sync::Arc;

/// Copy what the user currently sees in the client area into a GPU image.
/// Returns `None` when the window cannot be read, in which case the caller
/// applies the new theme without an animation instead of risking a flash.
#[cfg(windows)]
pub(super) fn capture(window: &Window) -> Option<Arc<RenderImage>> {
    use super::appearance::win32_hwnd;
    use image::{Frame, RgbaImage};
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
        GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

    const MAX_SIDE: i32 = 16_384;
    let hwnd = win32_hwnd(window)?;
    // SAFETY: every handle below is created and released inside this function,
    // `pixels` is exactly `width * height * 4` bytes and the DIB header
    // describes a top-down 32-bit surface of the same size.
    unsafe {
        let mut rect: RECT = zeroed();
        if GetClientRect(hwnd, &mut rect) == 0 {
            return None;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width <= 0 || height <= 0 || width > MAX_SIDE || height > MAX_SIDE {
            return None;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(hwnd, &mut origin) == 0 {
            return None;
        }
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let mut copied_lines = 0;
        if !memory.is_null() && !bitmap.is_null() {
            let previous = SelectObject(memory, bitmap);
            // `CAPTUREBLT` includes layered / DWM-composited content (Mica, Acrylic).
            let ok = BitBlt(
                memory,
                0,
                0,
                width,
                height,
                screen,
                origin.x,
                origin.y,
                SRCCOPY | CAPTUREBLT,
            ) != 0;
            // A bitmap must not be selected into a DC while it is read back.
            SelectObject(memory, previous);
            if ok {
                let mut info: BITMAPINFO = zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                };
                copied_lines = GetDIBits(
                    memory,
                    bitmap,
                    0,
                    height as u32,
                    pixels.as_mut_ptr().cast(),
                    &mut info,
                    DIB_RGB_COLORS,
                );
            }
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !memory.is_null() {
            DeleteDC(memory);
        }
        ReleaseDC(null_mut(), screen);
        if copied_lines != height {
            return None;
        }
        // The screen copy has no alpha channel; the image must be fully opaque.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        // GPUI uploads these bytes as BGRA, which is what GDI produced.
        let buffer = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
        Some(Arc::new(RenderImage::new(vec![Frame::new(buffer)])))
    }
}

#[cfg(not(windows))]
pub(super) fn capture(_: &Window) -> Option<Arc<RenderImage>> {
    None
}
