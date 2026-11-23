#[cfg(target_os = "macos")]
use crate::logging::log_message;
#[cfg(target_os = "macos")]
use std::time::{SystemTime, UNIX_EPOCH};

/// Read a PNG's width/height straight from its IHDR chunk. Used everywhere we
/// need pixel dimensions up front (capture metadata).
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if bytes.len() >= 24 && bytes[0..8] == PNG_SIGNATURE {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        Some((w, h))
    } else {
        None
    }
}

/// Capture a screenshot with macOS's own region/window picker.
///
/// We launch `/usr/sbin/screencapture -i`, the same native interaction that
/// the system screenshot shortcuts use: a crosshair appears, the user drags a
/// region or hits Space + clicks a window, and the image is written to the
/// chosen path. Saving into the session's capture directory means no "find the
/// new file" step — the intent and the retrieval are the same action.
///
/// Returns `(absolute_image_path, "WxH" dimensions)`. Returns an `Err` when the
/// user cancels (Esc) so the caller can treat it as a deliberate no-op.
#[cfg(target_os = "macos")]
pub fn capture_interactive_screenshot(session_id: i64) -> Result<(String, String), String> {
    let dir = crate::session_cmds::session_capture_dir(session_id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let file_name = format!("screenshot-{}.png", ts);
    let abs_path = dir.join(&file_name);
    let abs_str = abs_path.to_string_lossy().to_string();

    // -x: no shutter sound; -t png: force PNG regardless of the user's
    // `com.apple.screencapture type` preference; -i: interactive selection.
    let status = std::process::Command::new("/usr/sbin/screencapture")
        .args(["-x", "-t", "png", "-i"])
        .arg(&abs_str)
        .status()
        .map_err(|e| format!("Failed to launch screencapture: {}", e))?;

    if !status.success() || !abs_path.exists() {
        let _ = std::fs::remove_file(&abs_path);
        return Err("Screenshot capture cancelled".to_string());
    }

    let dims = match std::fs::read(&abs_path)
        .ok()
        .and_then(|b| png_dimensions(&b))
    {
        Some((w, h)) => format!("{}x{}", w, h),
        None => "unknown".to_string(),
    };
    log_message(&format!(
        "[capture] Screenshot saved: {} ({})",
        abs_str, dims
    ));
    Ok((abs_str, dims))
}

#[cfg(target_os = "windows")]
pub fn capture_interactive_screenshot(session_id: i64) -> Result<(String, String), String> {
    windows::capture(session_id)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn capture_interactive_screenshot(_session_id: i64) -> Result<(String, String), String> {
    Err("Screenshot capture is only supported on macOS".to_string())
}

/// Turn a Windows clipboard DIB (a `BITMAPINFOHEADER` or one of its V4/V5
/// extensions, without a `BITMAPFILEHEADER`) into top-down RGBA8.
///
/// Handles the two layouts the snipping tools produce: 24- and 32-bit
/// `BI_RGB`, and 32-bit `BI_BITFIELDS`. A positive `biHeight` means the rows
/// are stored bottom-up; a negative one means top-down. Returns `None` for
/// anything else (palettes, 16 bpp, exotic compression) or a truncated block.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn dib_to_rgba(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }
    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }
    fn channel(value: u32, mask: u32) -> u8 {
        if mask == 0 {
            return 0;
        }
        let shift = mask.trailing_zeros();
        let max = mask >> shift;
        if max == 0 {
            return 0;
        }
        let value = (value & mask) >> shift;
        ((value as u64 * 255 + max as u64 / 2) / max as u64) as u8
    }

    if dib.len() < 40 {
        return None;
    }
    let header_size = u32_at(dib, 0) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let width = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
    let height = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
    let planes = u16_at(dib, 12);
    let bpp = u16_at(dib, 14) as usize;
    let compression = u32_at(dib, 16);

    if width <= 0 || height == 0 || planes != 1 || (bpp != 24 && bpp != 32) {
        return None;
    }
    let width = width as usize;
    let top_down = height < 0;
    let height = (height as i64).unsigned_abs() as usize;

    let (masks, data_offset) = match compression {
        // BI_RGB
        0 => (None, header_size),
        // BI_BITFIELDS: masks live in the V4/V5 header, or right after a
        // plain BITMAPINFOHEADER.
        3 if bpp == 32 => {
            let masks_at = if header_size >= 52 { 40 } else { header_size };
            if dib.len() < masks_at + 12 {
                return None;
            }
            let red = u32_at(dib, masks_at);
            let green = u32_at(dib, masks_at + 4);
            let blue = u32_at(dib, masks_at + 8);
            if red | green | blue == 0 {
                return None;
            }
            let offset = if header_size >= 56 {
                header_size
            } else {
                masks_at + 12
            };
            (Some((red, green, blue)), offset)
        }
        _ => return None,
    };

    let stride = (width * bpp).div_ceil(32) * 4;
    let needed = data_offset.checked_add(stride.checked_mul(height)?)?;
    if dib.len() < needed {
        return None;
    }

    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let src_row = if top_down { row } else { height - 1 - row };
        let base = data_offset + src_row * stride;
        for x in 0..width {
            let at = base + x * (bpp / 8);
            let (r, g, b, a) = match masks {
                // Screenshots are opaque; DIB alpha is unreliable (often all
                // zero even when an alpha mask is declared), so ignore it.
                Some((red, green, blue)) => {
                    let value = u32_at(dib, at);
                    (
                        channel(value, red),
                        channel(value, green),
                        channel(value, blue),
                        255,
                    )
                }
                None if bpp == 24 => (dib[at + 2], dib[at + 1], dib[at], 255),
                // 32-bit BI_RGB: BGRX, the fourth byte is padding, not alpha.
                None => (dib[at + 2], dib[at + 1], dib[at], 255),
            };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    Some((width as u32, height as u32, rgba))
}

#[cfg(target_os = "windows")]
mod windows {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
        OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows_sys::Win32::System::Ole::{CF_DIB, CF_DIBV5};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    /// Opens the clipboard, retrying while another app is holding it, and
    /// closes it on drop.
    struct ClipboardGuard;

    impl ClipboardGuard {
        fn open() -> Option<Self> {
            for _ in 0..10 {
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Some(Self);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }

    fn clipboard_bytes(format: u32) -> Option<Vec<u8>> {
        let _guard = ClipboardGuard::open()?;
        unsafe {
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return None;
            }
            let size = GlobalSize(handle);
            if size == 0 {
                return None;
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
            GlobalUnlock(handle);
            Some(bytes)
        }
    }

    fn clipboard_image() -> Option<(u32, u32, Vec<u8>)> {
        for format in [CF_DIBV5 as u32, CF_DIB as u32] {
            if unsafe { IsClipboardFormatAvailable(format) } == 0 {
                continue;
            }
            let Some(bytes) = clipboard_bytes(format) else {
                continue;
            };
            if let Some(image) = super::dib_to_rgba(&bytes) {
                return Some(image);
            }
        }
        None
    }

    /// Hand the snipping request to the system overlay. It returns as soon as
    /// the overlay is up; the result arrives on the clipboard.
    fn launch_snipping_overlay() -> Result<(), String> {
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let uri: Vec<u16> = "ms-screenclip:\0".encode_utf16().collect();
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                uri.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW's return value doubles as an error code when <= 32.
        if result as isize <= 32 {
            return Err(format!(
                "Failed to launch the snipping overlay (ShellExecuteW returned {})",
                result as isize
            ));
        }
        Ok(())
    }

    pub fn capture(session_id: i64) -> Result<(String, String), String> {
        let dir = crate::session_cmds::session_capture_dir(session_id);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let abs_path = dir.join(format!("screenshot-{}.png", ts));
        let abs_str = abs_path.to_string_lossy().to_string();

        let before = unsafe { GetClipboardSequenceNumber() };
        launch_snipping_overlay()?;

        // The overlay is asynchronous: wait for it to put a DIB on the
        // clipboard, which it does once the user finishes a snip.
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if Instant::now() >= deadline {
                crate::logging::log_message("[capture] Snipping overlay timed out");
                return Err("Screenshot capture cancelled".to_string());
            }
            std::thread::sleep(Duration::from_millis(100));
            if unsafe { GetClipboardSequenceNumber() } == before {
                continue;
            }
            let Some((width, height, rgba)) = clipboard_image() else {
                continue;
            };
            let image = image::RgbaImage::from_raw(width, height, rgba)
                .ok_or_else(|| "The snip had an unusable size".to_string())?;
            image
                .save(&abs_path)
                .map_err(|e| format!("Failed to write screenshot: {}", e))?;
            // Read the dimensions back from the PNG so the reported size is
            // the file's, exactly as on macOS.
            let dims = match std::fs::read(&abs_path)
                .ok()
                .and_then(|bytes| super::png_dimensions(&bytes))
            {
                Some((width, height)) => format!("{}x{}", width, height),
                None => "unknown".to_string(),
            };
            crate::logging::log_message(&format!(
                "[capture] Screenshot saved: {} ({})",
                abs_str, dims
            ));
            return Ok((abs_str, dims));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal valid 1x1 transparent PNG (IHDR width/height = 1).
    const ONE_PX_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x04, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0x78,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn png_dimensions_reads_ihdr() {
        assert_eq!(png_dimensions(ONE_PX_PNG), Some((1, 1)));
        assert_eq!(png_dimensions(b"not a png"), None);
    }

    fn dib_header(width: i32, height: i32, bpp: u16, compression: u32) -> Vec<u8> {
        let mut header = vec![0u8; 40];
        header[0..4].copy_from_slice(&40u32.to_le_bytes());
        header[4..8].copy_from_slice(&width.to_le_bytes());
        header[8..12].copy_from_slice(&height.to_le_bytes());
        header[12..14].copy_from_slice(&1u16.to_le_bytes());
        header[14..16].copy_from_slice(&bpp.to_le_bytes());
        header[16..20].copy_from_slice(&compression.to_le_bytes());
        header
    }

    #[test]
    fn a_bottom_up_24_bit_dib_flips_its_rows() {
        let mut dib = dib_header(2, 2, 24, 0);
        // Bottom row (stored first): blue, green, two bytes of padding.
        dib.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0]);
        // Top row: red, white, two bytes of padding.
        dib.extend_from_slice(&[0, 0, 255, 255, 255, 255, 0, 0]);

        let (w, h, rgba) = dib_to_rgba(&dib).expect("dib");
        assert_eq!((w, h), (2, 2));
        assert_eq!(
            rgba,
            vec![
                255, 0, 0, 255, // top-left red
                255, 255, 255, 255, // top-right white
                0, 0, 255, 255, // bottom-left blue
                0, 255, 0, 255, // bottom-right green
            ]
        );
    }

    #[test]
    fn a_top_down_32_bit_dib_keeps_its_rows() {
        let mut dib = dib_header(1, -1, 32, 0);
        // BGRX; the unused fourth byte must not become alpha.
        dib.extend_from_slice(&[30, 20, 10, 0]);
        let (w, h, rgba) = dib_to_rgba(&dib).expect("dib");
        assert_eq!((w, h), (1, 1));
        assert_eq!(rgba, vec![10, 20, 30, 255]);
    }

    #[test]
    fn bitfield_masks_select_the_channels() {
        let mut dib = dib_header(1, 1, 32, 3);
        dib.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
        dib.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
        dib.extend_from_slice(&0x0000_00FFu32.to_le_bytes());
        // 0xAARRGGBB
        dib.extend_from_slice(&0x1122_3344u32.to_le_bytes());
        let (_, _, rgba) = dib_to_rgba(&dib).expect("dib");
        assert_eq!(rgba, vec![0x22, 0x33, 0x44, 255]);
    }

    #[test]
    fn unsupported_or_truncated_dibs_are_rejected() {
        assert_eq!(dib_to_rgba(b"short"), None);
        // 16 bpp palettized.
        let dib = dib_header(4, 4, 16, 0);
        assert_eq!(dib_to_rgba(&dib), None);
        // Header says 4 rows but no pixels follow.
        let dib = dib_header(4, 4, 32, 0);
        assert_eq!(dib_to_rgba(&dib), None);
        // Zero height.
        let dib = dib_header(4, 0, 32, 0);
        assert_eq!(dib_to_rgba(&dib), None);
    }
}
