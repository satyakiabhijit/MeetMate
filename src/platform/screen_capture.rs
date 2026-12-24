use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{RgbImage, imageops::FilterType};

const MAX_CAPTURE_EDGE: u32 = 1600;
const JPEG_QUALITY: u8 = 82;

/// In-memory background display capture ready for multimodal AI analysis.
/// Never written to disk.
#[derive(Debug, Clone)]
pub struct CapturedScreen {
    pub jpeg_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Capture the background monitor where MeetMate sits (excluding MeetMate when
/// `WDA_EXCLUDEFROMCAPTURE` is active) and encode as in-memory JPEG.
pub fn capture_background_display(root_hwnd: Option<isize>) -> Result<CapturedScreen, String> {
    #[cfg(windows)]
    {
        capture_windows_display(root_hwnd)
    }

    #[cfg(not(windows))]
    {
        let _ = root_hwnd;
        Err("Screen capture is only supported on Windows.".to_string())
    }
}

/// Encode raw top-down BGRA pixels into a resized (<= 1600 px) in-memory JPEG.
pub fn encode_bgra_to_jpeg(bgra: &[u8], width: u32, height: u32) -> Result<CapturedScreen, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Screenshot dimensions overflowed".to_string())?;
    if width == 0 || height == 0 || bgra.len() < expected {
        return Err("Captured screen buffer was empty or incomplete.".to_string());
    }

    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for px in bgra[..expected].chunks_exact(4) {
        rgb.push(px[2]); // R
        rgb.push(px[1]); // G
        rgb.push(px[0]); // B
    }

    let img = RgbImage::from_raw(width, height, rgb)
        .ok_or_else(|| "Failed building RGB image from display buffer".to_string())?;

    let (out_w, out_h, final_img) = if width > MAX_CAPTURE_EDGE || height > MAX_CAPTURE_EDGE {
        let scale = (MAX_CAPTURE_EDGE as f32 / width.max(height) as f32).min(1.0);
        let nw = ((width as f32 * scale).round() as u32).max(1);
        let nh = ((height as f32 * scale).round() as u32).max(1);
        (nw, nh, image::imageops::resize(&img, nw, nh, FilterType::Triangle))
    } else {
        (width, height, img)
    };

    let mut jpeg_bytes = Vec::with_capacity(256 * 1024);
    {
        let mut cursor = Cursor::new(&mut jpeg_bytes);
        let mut enc = JpegEncoder::new_with_quality(&mut cursor, JPEG_QUALITY);
        enc.encode(
            final_img.as_raw(),
            out_w,
            out_h,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("Failed encoding screenshot JPEG: {e}"))?;
    }

    Ok(CapturedScreen {
        jpeg_bytes,
        width: out_w,
        height: out_h,
    })
}

#[cfg(windows)]
fn capture_windows_display(root_hwnd: Option<isize>) -> Result<CapturedScreen, String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
        GetMonitorInfoW, HDC, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    // Determine target monitor rectangle (physical pixels).
    let (mon_x, mon_y, mon_w, mon_h) = if let Some(raw_hwnd) = root_hwnd.filter(|&h| h != 0) {
        let hwnd = HWND(raw_hwnd as *mut _);
        // SAFETY: Valid top-level window handle.
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Properly initialized MONITORINFO struct.
        if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
            let r = info.rcMonitor;
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        } else {
            let w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
            let h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
            (0, 0, w, h)
        }
    } else {
        let w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        (0, 0, w, h)
    };

    if mon_w <= 0 || mon_h <= 0 {
        return Err("Display reported empty dimensions for capture.".to_string());
    }

    struct ScreenDcGuard(HDC);
    impl Drop for ScreenDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe { ReleaseDC(None, self.0) };
            }
        }
    }
    struct MemDcGuard(HDC);
    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
    }
    struct BitmapGuard(windows::Win32::Graphics::Gdi::HBITMAP);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteObject(self.0.into());
                }
            }
        }
    }

    // SAFETY: Entire desktop DC, compatible memory DC, and bitmap guarded by RAII Drop structs.
    let screen_dc = ScreenDcGuard(unsafe { GetDC(None) });
    if screen_dc.0.is_invalid() {
        return Err("GetDC(NULL) failed when capturing background display.".to_string());
    }
    let mem_dc = MemDcGuard(unsafe { CreateCompatibleDC(Some(screen_dc.0)) });
    if mem_dc.0.is_invalid() {
        return Err("CreateCompatibleDC failed when capturing display.".to_string());
    }
    let bmp = BitmapGuard(unsafe { CreateCompatibleBitmap(screen_dc.0, mon_w, mon_h) });
    if bmp.0.is_invalid() {
        return Err("CreateCompatibleBitmap failed when capturing display.".to_string());
    }

    let prev_obj = unsafe { SelectObject(mem_dc.0, bmp.0.into()) };
    let blt_res = unsafe {
        BitBlt(
            mem_dc.0,
            0,
            0,
            mon_w,
            mon_h,
            Some(screen_dc.0),
            mon_x,
            mon_y,
            SRCCOPY | CAPTUREBLT,
        )
    };
    if let Err(err) = blt_res {
        unsafe { SelectObject(mem_dc.0, prev_obj) };
        return Err(format!("BitBlt display capture failed: {err}"));
    }

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: mon_w,
            biHeight: -mon_h, // Top-down scanlines
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bgra = vec![0u8; (mon_w as usize) * (mon_h as usize) * 4];
    let lines = unsafe {
        GetDIBits(
            mem_dc.0,
            bmp.0,
            0,
            mon_h as u32,
            Some(bgra.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    unsafe { SelectObject(mem_dc.0, prev_obj) };

    if lines == 0 {
        return Err("GetDIBits returned 0 scanlines when reading display pixels.".to_string());
    }

    encode_bgra_to_jpeg(&bgra, mon_w as u32, mon_h as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_bgra_pixels_to_valid_jpeg_in_memory() {
        let mut bgra = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64u8 {
            for x in 0..64u8 {
                bgra.extend_from_slice(&[x * 4, y * 4, 200, 255]);
            }
        }
        let shot = encode_bgra_to_jpeg(&bgra, 64, 64).expect("jpeg encode");
        assert_eq!(shot.width, 64);
        assert_eq!(shot.height, 64);
        assert!(shot.jpeg_bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
    }
}
