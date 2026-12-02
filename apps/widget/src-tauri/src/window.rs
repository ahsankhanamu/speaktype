use crate::logging;
use serde::{Deserialize, Serialize};
use tauri::{PhysicalPosition, WebviewWindow};

const CORNER_MARGIN_X: i32 = 20;
#[cfg(target_os = "macos")]
const CORNER_MARGIN_Y: i32 = 36;
#[cfg(not(target_os = "macos"))]
const CORNER_MARGIN_Y: i32 = 20;

/// A display's visible frame in physical pixels: below the menu bar, above the
/// Dock, so a corner position never sits under either.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A window size in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// Gap between the widget and the edges of the visible frame (spec: 16 pt).
pub const CORNER_INSET: i32 = 16;

/// The Settings → Appearance "Widget position" choices, plus `custom` once the
/// user has dragged the widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum WidgetCorner {
    BottomRight,
    BottomCenter,
    TopRight,
    BottomLeft,
    Custom,
}

impl WidgetCorner {
    /// `None` for `custom` and anything unrecognised: those keep the saved
    /// position instead of snapping to a corner.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "bottom_right" => Some(Self::BottomRight),
            "bottom_center" => Some(Self::BottomCenter),
            "top_right" => Some(Self::TopRight),
            "bottom_left" => Some(Self::BottomLeft),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BottomRight => "bottom_right",
            Self::BottomCenter => "bottom_center",
            Self::TopRight => "top_right",
            Self::BottomLeft => "bottom_left",
            Self::Custom => "custom",
        }
    }
}

/// The widget's top-left origin for `corner`: `CORNER_INSET` from the visible
/// frame's edges. A window wider than the frame still starts at the left edge.
pub fn corner_origin(visible: Region, size: Size, corner: WidgetCorner) -> Point {
    let left = visible.x + CORNER_INSET;
    let right = visible.x + visible.width as i32 - size.width as i32 - CORNER_INSET;
    let top = visible.y + CORNER_INSET;
    let bottom = visible.y + visible.height as i32 - size.height as i32 - CORNER_INSET;
    let (x, y) = match corner {
        WidgetCorner::Custom | WidgetCorner::BottomLeft => (left, bottom),
        WidgetCorner::BottomCenter => (
            (visible.x + visible.width as i32 - size.width as i32) / 2,
            bottom,
        ),
        WidgetCorner::TopRight => (right, top),
        WidgetCorner::BottomRight => (right, bottom),
    };
    Point { x, y }
}

/// The visible frame of the display the widget is on (the active display).
pub fn visible_frame(window: &WebviewWindow) -> Option<Region> {
    let monitor = window.current_monitor().ok().flatten()?;
    let area = monitor.work_area();
    Some(Region {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width,
        height: area.size.height,
    })
}

/// Make `window` float above every app without ever taking keyboard focus:
/// topmost, non-activating and off the taskbar — the Windows counterpart of
/// the non-activating panel macOS sets up in `lib.rs`. Clicking the widget must
/// never move focus off the app being dictated into, or the paste lands in the
/// wrong place. Idempotent, so callers can reapply it on every placement.
///
/// These go through Tauri, not `SetWindowLongPtrW`: tao rebuilds GWL_EXSTYLE
/// from its own flags on every flag change (each click-through toggle of the
/// pointer poll is one), which would silently drop a hand-set
/// WS_EX_NOACTIVATE. Its FOCUSABLE flag is that same bit, kept across rewrites.
#[cfg(target_os = "windows")]
pub(crate) fn float_window(window: &WebviewWindow) {
    let _ = window.set_focusable(false);
    let _ = window.set_always_on_top(true);
    let _ = window.set_skip_taskbar(true);
    // Undecorated windows get a DWM shadow and 1px frame on Windows, which
    // outlines the whole transparent stage around the bubble. macOS draws none.
    let _ = window.set_shadow(false);
}

/// True when a visible, non-topmost window sits above the widget in the
/// z-order: the widget lost its topmost band even if its style says otherwise.
#[cfg(target_os = "windows")]
pub(crate) fn fell_out_of_topmost(window: &WebviewWindow) -> bool {
    window.hwnd().is_ok_and(|h| demoted(h.0 as isize))
}

/// Put the widget back in the topmost band without activating it.
#[cfg(target_os = "windows")]
pub(crate) fn restore_topmost(window: &WebviewWindow) {
    if let Ok(h) = window.hwnd() {
        raise_topmost(h.0 as isize);
    }
}

/// The widget's HWND, for the foreground hook (0: not installed).
#[cfg(target_os = "windows")]
static KEPT_ON_TOP: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Re-raise the widget the moment another window comes to the front.
///
/// Something outside SpeakType (seen with a Teams call and Remote Desktop
/// RemoteApp windows) can push the widget out of the topmost band. tao then
/// writes WS_EX_TOPMOST back into the style on its next style change, so the
/// window *looks* topmost while it sits under normal windows, and
/// `set_always_on_top(true)` does nothing. A window that covers the widget
/// almost always arrives as a foreground change, so that is when we check.
#[cfg(target_os = "windows")]
pub(crate) fn keep_on_top(hwnd: isize) {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, TranslateMessage, EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MINIMIZEEND, MSG, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    };

    unsafe extern "system" fn on_event(
        _hook: HWINEVENTHOOK,
        _event: u32,
        _hwnd: windows_sys::Win32::Foundation::HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        let widget = KEPT_ON_TOP.load(Ordering::SeqCst);
        if widget != 0 && demoted(widget) {
            crate::logging::log_message(&format!(
                "[widget] {:?} came to the front over the widget — putting it back on top",
                crate::paste::get_frontmost_window().map(|w| w.name)
            ));
            raise_topmost(widget);
        }
    }

    if KEPT_ON_TOP.swap(hwnd, Ordering::SeqCst) != 0 {
        return;
    }
    std::thread::spawn(|| unsafe {
        // Out-of-context hooks are delivered to this thread's message queue.
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_MINIMIZEEND,
            std::ptr::null_mut(),
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if hook.is_null() {
            crate::logging::log_message("[widget] Could not watch the foreground window");
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}

/// True when a visible, non-topmost window sits above `hwnd` in the z-order.
#[cfg(target_os = "windows")]
fn demoted(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_HWNDPREV,
        WS_EX_TOPMOST,
    };
    unsafe {
        let hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let mut above = GetWindow(hwnd, GW_HWNDPREV);
        while !above.is_null() {
            let ex = GetWindowLongPtrW(above, GWL_EXSTYLE) as u32;
            if IsWindowVisible(above) != 0 && ex & WS_EX_TOPMOST == 0 {
                return true;
            }
            above = GetWindow(above, GW_HWNDPREV);
        }
    }
    false
}

/// Into the topmost band for real (a style bit alone doesn't move it), without
/// activating it.
#[cfg(target_os = "windows")]
fn raise_topmost(hwnd: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    };
    unsafe {
        SetWindowPos(
            hwnd as _,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

/// Place the widget at `corner` and return the position, for the caller to
/// store.
pub fn place_at_corner(window: &WebviewWindow, corner: WidgetCorner) -> Option<Point> {
    let visible = visible_frame(window)?;
    let (width, height) = window_outer_size(window);
    let point = corner_origin(
        visible,
        Size {
            width: width as u32,
            height: height as u32,
        },
        corner,
    );
    move_window(window, point.x, point.y)
        .map_err(|e| logging::log_message(&format!("[window] Could not place at corner: {e}")))
        .ok()?;
    Some(point)
}

/// The rect the fallback placements work against: on Windows the work area,
/// because the taskbar can sit on any edge and always stays on top — a
/// default or corrected position must not land under it.
#[cfg(target_os = "windows")]
fn monitor_for_window(window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let monitor = window
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| window.current_monitor().ok().flatten())?;
    let area = monitor.work_area();
    Some((
        area.position.x,
        area.position.y,
        area.size.width as i32,
        area.size.height as i32,
    ))
}

#[cfg(not(target_os = "windows"))]
fn monitor_for_window(window: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let monitor = window
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| window.current_monitor().ok().flatten())?;
    let pos = monitor.position();
    let size = monitor.size();
    Some((pos.x, pos.y, size.width as i32, size.height as i32))
}

/// The size placement works with. For the widget that is the square around
/// the bubble, not its (much larger) click-through stage.
fn window_outer_size(window: &WebviewWindow) -> (i32, i32) {
    if window.label() == "main" {
        return crate::widget_frame::square_size(window);
    }
    window
        .outer_size()
        .ok()
        .map(|s| (s.width as i32, s.height as i32))
        .unwrap_or((96, 96))
}

/// Platform default: top-right on macOS, top-left on Windows/Linux.
pub fn default_widget_position(window: &WebviewWindow) -> (f64, f64) {
    let (win_w, _) = window_outer_size(window);

    let Some((mon_x, mon_y, mon_w, _mon_h)) = monitor_for_window(window) else {
        return (CORNER_MARGIN_X as f64, CORNER_MARGIN_Y as f64);
    };

    #[cfg(target_os = "macos")]
    let x = mon_x + mon_w - win_w - CORNER_MARGIN_X;
    #[cfg(not(target_os = "macos"))]
    let x = mon_x + CORNER_MARGIN_X;

    let y = mon_y + CORNER_MARGIN_Y;
    (x as f64, y as f64)
}

/// Return a position guaranteed to be visible on at least one connected monitor.
///
/// On multi-monitor setups the widget may span two screens. Rather than requiring
/// full containment, we find the monitor with the most overlap and clamp within it.
pub fn clamp_to_visible_screens(window: &WebviewWindow, x: f64, y: f64) -> (f64, f64) {
    let (win_w, win_h) = window_outer_size(window);

    let px = x.round() as i32;
    let py = y.round() as i32;

    let monitors = window.available_monitors().unwrap_or_default();
    if monitors.is_empty() {
        return default_widget_position(window);
    }

    // First: exact containment on any monitor
    for monitor in &monitors {
        let pos = monitor.position();
        let size = monitor.size();
        let left = pos.x;
        let top = pos.y;
        let right = pos.x + size.width as i32;
        let bottom = pos.y + size.height as i32;

        if px >= left && py >= top && px + win_w <= right && py + win_h <= bottom {
            return (x, y);
        }
    }

    // Multi-monitor: find the monitor with the most overlap and clamp within it
    let mut best_overlap = 0i32;
    let mut best_monitor: Option<(i32, i32, i32, i32)> = None;
    for monitor in &monitors {
        let pos = monitor.position();
        let size = monitor.size();
        let m_left = pos.x;
        let m_top = pos.y;
        let m_right = pos.x + size.width as i32;
        let m_bottom = pos.y + size.height as i32;

        let ix_left = px.max(m_left);
        let ix_top = py.max(m_top);
        let ix_right = (px + win_w).min(m_right);
        let ix_bottom = (py + win_h).min(m_bottom);

        if ix_left < ix_right && ix_top < ix_bottom {
            let area = (ix_right - ix_left) * (ix_bottom - ix_top);
            if area > best_overlap {
                best_overlap = area;
                best_monitor = Some((m_left, m_top, m_right, m_bottom));
            }
        }
    }

    if let Some((m_left, m_top, m_right, m_bottom)) = best_monitor {
        let cx = px.max(m_left).min(m_right - win_w) as f64;
        let cy = py.max(m_top).min(m_bottom - win_h) as f64;
        logging::log_message(&format!(
            "[window] Position ({}, {}) straddles monitors — clamping to ({}, {})",
            x, y, cx, cy
        ));
        return (cx, cy);
    }

    let fallback = default_widget_position(window);
    logging::log_message(&format!(
        "[window] Saved position ({}, {}) is off-screen — resetting to ({}, {})",
        x, y, fallback.0, fallback.1
    ));
    fallback
}

pub fn apply_saved_position(window: &WebviewWindow, x: f64, y: f64) -> (f64, f64) {
    let (cx, cy) = clamp_to_visible_screens(window, x, y);
    let _ = move_window(window, cx as i32, cy as i32);
    (cx, cy)
}

/// Put a window's top-left at `x, y` (physical). For the widget, that is
/// where the square around the bubble goes; its stage follows.
fn move_window(window: &WebviewWindow, x: i32, y: i32) -> tauri::Result<()> {
    if window.label() == "main" {
        // The widget floats above every app and never takes keyboard focus
        // (see `float_window`). Every placement reapplies it: cheap, idempotent,
        // and it covers the startup placement whichever path takes it.
        #[cfg(target_os = "windows")]
        float_window(window);
        return crate::widget_frame::move_square_to(window, PhysicalPosition::new(x, y));
    }
    window.set_position(tauri::Position::Physical(PhysicalPosition { x, y }))
}

pub fn place_at_default_position(window: &WebviewWindow) -> (f64, f64) {
    let (x, y) = default_widget_position(window);
    logging::log_message(&format!(
        "[window] Placing widget at default corner ({}, {})",
        x, y
    ));
    apply_saved_position(window, x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1512 × 950 Retina frame below a 38 px menu bar.
    fn visible() -> Region {
        Region {
            x: 0,
            y: 38,
            width: 1512,
            height: 912,
        }
    }

    const SIZE: Size = Size {
        width: 96,
        height: 96,
    };

    #[test]
    fn widget_corner_frames() {
        let frame = visible();
        assert_eq!(
            corner_origin(frame, SIZE, WidgetCorner::BottomRight),
            Point { x: 1400, y: 838 }
        );
        assert_eq!(
            corner_origin(frame, SIZE, WidgetCorner::BottomCenter),
            Point { x: 708, y: 838 }
        );
        assert_eq!(
            corner_origin(frame, SIZE, WidgetCorner::TopRight),
            Point { x: 1400, y: 54 }
        );
        assert_eq!(
            corner_origin(frame, SIZE, WidgetCorner::BottomLeft),
            Point { x: 16, y: 838 }
        );
    }

    #[test]
    fn corner_origin_uses_the_offset_display_and_the_inset() {
        let second = Region {
            x: 1512,
            y: 0,
            width: 1280,
            height: 800,
        };
        assert_eq!(
            corner_origin(second, SIZE, WidgetCorner::TopRight),
            Point { x: 2680, y: 16 }
        );
        assert_eq!(
            corner_origin(second, SIZE, WidgetCorner::BottomLeft),
            Point { x: 1528, y: 688 }
        );
    }

    #[test]
    fn widget_corner_wire_names() {
        for (corner, wire) in [
            (WidgetCorner::BottomRight, "bottom_right"),
            (WidgetCorner::BottomCenter, "bottom_center"),
            (WidgetCorner::TopRight, "top_right"),
            (WidgetCorner::BottomLeft, "bottom_left"),
            (WidgetCorner::Custom, "custom"),
        ] {
            assert_eq!(corner.as_str(), wire);
            assert_eq!(serde_json::to_value(corner).unwrap(), wire);
        }
        assert_eq!(
            WidgetCorner::parse("bottom_center"),
            Some(WidgetCorner::BottomCenter)
        );
        assert_eq!(WidgetCorner::parse("custom"), None);
        assert_eq!(WidgetCorner::parse("middle"), None);
    }
}
