use crate::focus_probe::{self, Focus};
use crate::logging::log_message;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub name: String,
    #[cfg(target_os = "macos")]
    pub bundle_id: Option<String>,
    pub pid: Option<u32>,
    /// The window's caption at capture time, used to pick the same window out
    /// of its process's windows when the remembered handle is gone.
    #[cfg(target_os = "windows")]
    pub title: Option<String>,
    /// The HWND of the window that had focus. Stored as an integer so
    /// `WindowInfo` stays `Send` and portable across the paste thread.
    #[cfg(target_os = "windows")]
    pub hwnd: Option<isize>,
}

const TERMINAL_NAMES: &[&str] = &[
    "terminal",
    "iterm",
    "hyper",
    "kitty",
    "alacritty",
    "wezterm",
];

#[cfg(target_os = "macos")]
const TERMINAL_BUNDLE_IDS: &[&str] = &[
    "com.apple.terminal",
    "com.googlecode.iterm2",
    "co.zeit.hyper",
    "net.kovidgoyal.kitty",
    "org.alacritty",
    "com.github.wez.wezterm",
];

/// Get the currently active (frontmost) window, skipping SpeakType itself.
/// Returns the frontmost non-SpeakType app.
///
/// Uses `NSWorkspace` directly instead of spawning `osascript` so the window
/// tracker in the background thread costs ~nothing and never touches the
/// Accessibility server. `pid` is always filled on macOS and is the most
/// reliable identity for re-activation later — it survives stale
/// LaunchServices registrations (e.g. an .app that was moved) that make
/// `tell application id …` fail with `-43`.
pub fn get_frontmost_window() -> Option<WindowInfo> {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        let ws = NSWorkspace::sharedWorkspace();
        let front = ws.frontmostApplication()?;
        let pid = front.processIdentifier();
        if pid == std::process::id() as i32 {
            return None;
        }
        let name = front
            .localizedName()
            .map(|s| s.to_string())
            .unwrap_or_default();
        #[cfg(target_os = "macos")]
        let bundle_id = front.bundleIdentifier().map(|s| s.to_string());
        Some(WindowInfo {
            name,
            bundle_id,
            pid: Some(pid as u32),
        })
    }
    #[cfg(target_os = "windows")]
    {
        windows::frontmost_window()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

/// Run one `osascript` invocation and report whether it exited successfully.
fn run_osascript(script: &str) -> bool {
    match std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
    {
        Ok(output) => output.status.success(),
        Err(_) => false,
    }
}

/// Focus a previously captured window and wait until it is actually frontmost.
///
/// Native `NSRunningApplication` activation is preferred: it needs neither the
/// Automation (Apple Events) grant nor a syscall round-trip through `osascript`,
/// and the poll makes the following synthetic keystroke deterministic instead
/// of racing a fixed 50 ms sleep.
pub fn focus_window(window: &WindowInfo) -> bool {
    #[cfg(target_os = "windows")]
    if window.pid.is_some() && windows::activate(window) {
        log_message(&format!(
            "[window] Focus {:?}: ok (window {:?})",
            window.name, window.title
        ));
        return true;
    }

    if let Some(pid) = window.pid {
        if activate_by_pid(pid) {
            log_message(&format!(
                "[window] Focus {:?}: ok (by pid {})",
                window.name, pid
            ));
            return true;
        }
    }

    if focus_by_name(window) {
        return true;
    }

    log_message(&format!(
        "[window] Focus {:?} failed: could not activate",
        window.name
    ));
    false
}

#[cfg(target_os = "macos")]
fn activate_by_pid(pid: u32) -> bool {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};

    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid as i32)
    else {
        return false;
    };
    if !app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows) {
        return false;
    }

    let deadline = Instant::now() + Duration::from_millis(600);
    loop {
        let is_front = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|front| front.processIdentifier() == pid as i32)
            .unwrap_or(false);
        if is_front {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(target_os = "windows")]
fn activate_by_pid(pid: u32) -> bool {
    windows::activate_pid(pid)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn activate_by_pid(_pid: u32) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn focus_by_name(window: &WindowInfo) -> bool {
    // Bundle-id activation via LaunchServices. Kept as a fallback for processes
    // NSRunningApplication cannot resolve (e.g. a moved .app).
    if let Some(id) = window
        .bundle_id
        .as_deref()
        .filter(|s| !s.is_empty() && s.contains('.'))
    {
        let script = format!("tell application id \"{}\" to activate", id);
        if run_osascript(&script) {
            std::thread::sleep(Duration::from_millis(150));
            return true;
        }
    }

    if !window.name.is_empty() {
        let script = format!(
            "tell application \"System Events\" to set frontmost of \
             application process \"{}\" to true",
            window.name
        );
        if run_osascript(&script) {
            std::thread::sleep(Duration::from_millis(150));
            return true;
        }
    }

    false
}

#[cfg(target_os = "windows")]
fn focus_by_name(window: &WindowInfo) -> bool {
    // Windows has no LaunchServices equivalent: the process image name is the
    // app's identity, so re-run the same HWND/pid walk the captured handle
    // already takes.
    windows::activate(window)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn focus_by_name(_window: &WindowInfo) -> bool {
    false
}

/// Check if the window is a terminal application
pub fn is_terminal(window: &WindowInfo) -> bool {
    let name_lower = window.name.to_lowercase();
    if TERMINAL_NAMES.iter().any(|t| name_lower.contains(t)) {
        return true;
    }

    #[cfg(target_os = "macos")]
    if let Some(ref bid) = window.bundle_id {
        let bid_lower = bid.to_lowercase();
        if TERMINAL_BUNDLE_IDS.iter().any(|t| bid_lower.contains(t)) {
            return true;
        }
    }

    false
}

/// Send ⌘V as a synthetic keyboard event. Every Mac app pastes the clipboard
/// with ⌘V, terminals included; ⌘⇧V in Terminal is Paste Selection, which
/// pastes whatever text is selected in the window instead.
///
/// `CGEventPost` requires only the Accessibility grant. The previous
/// `osascript` approach also required the user to allow SpeakType to control
/// System Events (Automation), so a granted Accessibility toggle alone was not
/// enough for pasting to work.
#[cfg(target_os = "macos")]
fn simulate_paste() -> bool {
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    const KEY_V: u16 = 0x09;

    let source = match CGEventSource::new(CGEventSourceStateID::CombinedSessionState) {
        Ok(source) => source,
        Err(_) => {
            log_message("[paste] Failed to create CGEventSource");
            return false;
        }
    };

    let flags = CGEventFlags::CGEventFlagCommand;

    let (Ok(down), Ok(up)) = (
        CGEvent::new_keyboard_event(source.clone(), KEY_V, true),
        CGEvent::new_keyboard_event(source, KEY_V, false),
    ) else {
        log_message("[paste] Failed to create CGEvent for the paste keystroke");
        return false;
    };

    down.set_flags(flags);
    down.post(CGEventTapLocation::HID);
    std::thread::sleep(Duration::from_millis(12));
    up.set_flags(flags);
    up.post(CGEventTapLocation::HID);
    true
}

#[cfg(target_os = "windows")]
fn simulate_paste() -> bool {
    windows::simulate_paste()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn simulate_paste() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn simulate_keypress(key_name: &str) -> bool {
    use core_graphics::event::{CGEvent, CGEventTapLocation, KeyCode};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    let source = match CGEventSource::new(CGEventSourceStateID::CombinedSessionState) {
        Ok(source) => source,
        Err(_) => {
            log_message("[post-paste] Failed to create CGEventSource");
            return false;
        }
    };

    if key_name.chars().count() == 1 {
        let Ok(down) = CGEvent::new_keyboard_event(source.clone(), 0, true) else {
            return false;
        };
        down.set_string(key_name);
        down.post(CGEventTapLocation::HID);
        if let Ok(up) = CGEvent::new_keyboard_event(source, 0, false) {
            up.post(CGEventTapLocation::HID);
        }
        return true;
    }

    let keycode = match key_name {
        "enter" | "return" => KeyCode::RETURN,
        "tab" => KeyCode::TAB,
        "space" => KeyCode::SPACE,
        "escape" | "esc" => KeyCode::ESCAPE,
        "backspace" => KeyCode::DELETE,
        "delete" => KeyCode::FORWARD_DELETE,
        "up" => KeyCode::UP_ARROW,
        "down" => KeyCode::DOWN_ARROW,
        "left" => KeyCode::LEFT_ARROW,
        "right" => KeyCode::RIGHT_ARROW,
        other => {
            log_message(&format!("[post-paste] Unsupported key '{}'", other));
            return false;
        }
    };

    let (Ok(down), Ok(up)) = (
        CGEvent::new_keyboard_event(source.clone(), keycode, true),
        CGEvent::new_keyboard_event(source, keycode, false),
    ) else {
        return false;
    };
    down.post(CGEventTapLocation::HID);
    std::thread::sleep(Duration::from_millis(12));
    up.post(CGEventTapLocation::HID);
    true
}

#[cfg(target_os = "windows")]
fn simulate_keypress(key_name: &str) -> bool {
    windows::simulate_keypress(key_name)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn simulate_keypress(_key_name: &str) -> bool {
    false
}

/// The text the permissions page's Test typing types. One line, ASCII, so it
/// lands the same in every app.
pub const TEST_TYPING_TEXT: &str = "SpeakType test";

/// Type `text` into the focused element as Unicode keystrokes (`CGEvent`
/// string events are Unicode-correct, so no key code table is needed).
#[cfg(target_os = "macos")]
pub fn type_test_text(text: &str) -> Result<(), String> {
    use core_graphics::event::CGEventTapLocation;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
        .map_err(|_| "Couldn't reach the keyboard.".to_string())?;
    for ch in text.chars() {
        let down = core_graphics::event::CGEvent::new_keyboard_event(source.clone(), 0, true)
            .map_err(|_| "Couldn't type.".to_string())?;
        down.set_string(String::from(ch).as_str());
        down.post(CGEventTapLocation::HID);
        let up = core_graphics::event::CGEvent::new_keyboard_event(source.clone(), 0, false)
            .map_err(|_| "Couldn't type.".to_string())?;
        up.post(CGEventTapLocation::HID);
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn type_test_text(text: &str) -> Result<(), String> {
    windows::type_text(text)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn type_test_text(_text: &str) -> Result<(), String> {
    Err("Test typing is available on macOS only.".to_string())
}

/// Press configured keys after pasting, if any.
fn press_post_paste_keys(post_paste_keys: Option<&str>) {
    let keys_str = match post_paste_keys {
        Some(k) if !k.is_empty() => k,
        _ => return,
    };

    std::thread::sleep(Duration::from_millis(100));

    for key_name in keys_str.split('+') {
        let key = key_name.trim().to_lowercase();
        if !simulate_keypress(&key) {
            log_message(&format!("[post-paste] Could not send key '{}'", key));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Paste text into the target window and report whether the keystroke was
/// delivered. On failure the transcript is deliberately left on the clipboard
/// so it can still be pasted manually.
/// How a paste ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Delivery {
    /// ⌘V went to an editable field (confirmed when the app reports text length).
    Pasted,
    /// Nothing to paste into, or the text didn't land: it stays on the clipboard.
    Copied,
    /// The paste couldn't be attempted (clipboard, permission, or focus).
    Failed,
}

/// How long to wait for a pasted field to report its new text.
const LAND_TIMEOUT: Duration = Duration::from_millis(500);

pub fn paste_text(
    text: &str,
    target_window: Option<&WindowInfo>,
    post_paste_keys: Option<&str>,
) -> Delivery {
    let old_clipboard = arboard::Clipboard::new()
        .ok()
        .and_then(|mut cb| cb.get_text().ok());

    match arboard::Clipboard::new() {
        Ok(mut clipboard) => {
            if let Err(e) = clipboard.set_text(text) {
                log_message(&format!("[paste] Failed to set clipboard: {}", e));
                return Delivery::Failed;
            }
        }
        Err(e) => {
            log_message(&format!("[paste] Failed to open clipboard: {}", e));
            return Delivery::Failed;
        }
    }

    if !crate::permissions::check_accessibility(false) {
        log_message(
            "[paste] Accessibility permission missing — text left on clipboard; enable SpeakType \
             under Privacy & Security → Accessibility",
        );
        return Delivery::Failed;
    }

    let Some(window) = target_window else {
        log_message("[paste] No target window — text kept on clipboard");
        return Delivery::Failed;
    };
    if !focus_window(window) {
        log_message("[paste] Could not focus window — text kept on clipboard");
        return Delivery::Failed;
    }

    // A non-activating panel can hand off focus a beat after activation, so
    // give the target one more moment before posting the keystroke.
    std::thread::sleep(Duration::from_millis(80));

    // Terminals often draw their own text and hide it from Accessibility, so
    // they always get the paste.
    let terminal = is_terminal(window);
    let before = match window.pid {
        Some(pid) if !terminal => focus_probe::probe(pid),
        _ => Focus::Unknown,
    };
    if before == Focus::NotEditable {
        log_message(&format!(
            "[paste] Nothing editable has focus in {} — text kept on clipboard",
            window.name
        ));
        return Delivery::Copied;
    }

    if !simulate_paste() {
        log_message("[paste] Failed to send paste keystroke — text kept on clipboard");
        return Delivery::Failed;
    }

    // Wait for the field to report the pasted text, where it reports length.
    let mut landed = None;
    if let (Focus::Editable { chars: Some(_) }, Some(pid)) = (before, window.pid) {
        let deadline = Instant::now() + LAND_TIMEOUT;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            landed = focus_probe::landed(before, focus_probe::probe(pid));
            if landed == Some(true) {
                break;
            }
        }
    }
    if landed == Some(false) {
        log_message(&format!(
            "[paste] The text didn't land in {} — kept on clipboard",
            window.name
        ));
        return Delivery::Copied;
    }

    press_post_paste_keys(post_paste_keys);

    // Only a paste we saw land gives the clipboard back; otherwise the words
    // stay on it, so ⌘V still recovers them.
    if landed == Some(true) {
        if let Some(old) = old_clipboard {
            std::thread::sleep(Duration::from_millis(600));
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                let _ = clipboard.set_text(old);
            }
        }
    }

    Delivery::Pasted
}

/// Map the post-paste key names the macOS build understands to Win32 virtual
/// key codes. Kept platform-independent so the mapping is unit-tested here on
/// every host, not only on a Windows machine.
#[cfg(any(target_os = "windows", test))]
fn vk_for_key(key_name: &str) -> Option<u16> {
    let key = key_name.to_ascii_lowercase();
    Some(match key.as_str() {
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "space" => 0x20,
        "escape" | "esc" => 0x1B,
        "backspace" => 0x08,
        "delete" => 0x2E,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        _ => return None,
    })
}

/// Bring one of SpeakType's own windows (Settings, History, About) to the front.
#[cfg(target_os = "windows")]
pub fn bring_to_front(hwnd: isize) -> bool {
    windows::bring_to_front(hwnd)
}

/// Windows shell surfaces that take the foreground while the user reaches for
/// something: the taskbar and its tray overflow, Start and Search, the desktop,
/// menus. Tool windows (palettes, popups) are never a dictation target either.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn is_shell_surface(class: &str, tool_window: bool) -> bool {
    const SHELL: &[&str] = &[
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "XamlExplorerHostIslandWindow",
        "Windows.UI.Core.CoreWindow",
        "Progman",
        "WorkerW",
        "#32768",
        "ForegroundStaging",
        "MultitaskingViewFrame",
        "TaskSwitcherWnd",
    ];
    tool_window || SHELL.contains(&class)
}

#[cfg(target_os = "windows")]
mod windows {
    use super::WindowInfo;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, TRUE};
    use windows_sys::Win32::System::Threading::{
        AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow,
        GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow, GWL_EXSTYLE,
        GW_OWNER, SW_RESTORE, WNDENUMPROC, WS_EX_TOOLWINDOW,
    };

    /// Build one keyboard `INPUT` for a virtual key or a Unicode code unit.
    fn key_input(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn send(inputs: &[INPUT]) -> bool {
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        sent as usize == inputs.len()
    }

    fn title_of(hwnd: HWND) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return String::new();
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    /// The executable's file stem ("chrome", "WindowsTerminal"), which is the
    /// Windows stand-in for macOS's localized app name.
    fn process_name(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let ok =
                QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 || len == 0 {
                return None;
            }
            let path = OsString::from_wide(&buf[..len as usize]);
            std::path::Path::new(&path)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        }
    }

    fn class_of(hwnd: HWND) -> String {
        unsafe {
            let mut buf = [0u16; 256];
            let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n.max(0) as usize])
        }
    }

    pub fn frontmost_window() -> Option<WindowInfo> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || pid == std::process::id() {
                return None;
            }
            // The taskbar, the tray overflow, Start and menus are in front only
            // while the user reaches for something (often SpeakType's own tray
            // icon). They are never where dictation should land, so the tracker
            // keeps the app the user was in before.
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if IsWindowVisible(hwnd) == 0
                || super::is_shell_surface(&class_of(hwnd), ex_style & WS_EX_TOOLWINDOW != 0)
            {
                return None;
            }
            let title = title_of(hwnd);
            let name = process_name(pid)
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| title.clone());
            Some(WindowInfo {
                name,
                pid: Some(pid),
                title: Some(title),
                hwnd: Some(hwnd as isize),
            })
        }
    }

    struct WindowSearch {
        pid: u32,
        title: Option<String>,
        first: isize,
        titled: isize,
    }

    unsafe extern "system" fn find_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let search = unsafe { &mut *(lparam as *mut WindowSearch) };
        if unsafe { IsWindowVisible(hwnd) } == 0 {
            return TRUE;
        }
        if !unsafe { GetWindow(hwnd, GW_OWNER) }.is_null() {
            return TRUE;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != search.pid {
            return TRUE;
        }
        if search.first == 0 {
            search.first = hwnd as isize;
        }
        if let Some(title) = search.title.as_deref().filter(|t| !t.is_empty()) {
            if title_of(hwnd) == title {
                search.titled = hwnd as isize;
                return 0;
            }
        }
        TRUE
    }

    /// The captured HWND when it still exists in that process, else the same
    /// window by caption, else the process's first visible top-level window.
    fn find_window(
        pid: u32,
        title: Option<&str>,
        hwnd: Option<isize>,
    ) -> Option<HWND> {
        unsafe {
            if let Some(raw) = hwnd.filter(|h| *h != 0) {
                let candidate = raw as HWND;
                let mut wpid = 0u32;
                GetWindowThreadProcessId(candidate, &mut wpid);
                if IsWindow(candidate) != 0 && IsWindowVisible(candidate) != 0 && wpid == pid {
                    return Some(candidate);
                }
            }
            let mut search = WindowSearch {
                pid,
                title: title.map(str::to_owned),
                first: 0,
                titled: 0,
            };
            let callback: WNDENUMPROC = Some(find_proc);
            EnumWindows(callback, &mut search as *mut _ as LPARAM);
            let found = if search.titled != 0 {
                search.titled
            } else {
                search.first
            };
            if found == 0 {
                None
            } else {
                Some(found as HWND)
            }
        }
    }

    /// A bare ALT tap makes Windows treat SpeakType as the app the user was
    /// last typing into, which lifts the `SetForegroundWindow` restriction.
    fn alt_tap() {
        let inputs = [
            key_input(VK_MENU, 0, 0),
            key_input(VK_MENU, 0, KEYEVENTF_KEYUP),
        ];
        send(&inputs);
    }

    fn raise(hwnd: HWND) -> bool {
        unsafe {
            if GetForegroundWindow() == hwnd {
                return true;
            }
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }

            // Try the plain hand-off first: an ALT tap is only needed when
            // Windows refuses it, and it can flash the menu bar of a classic
            // Win32 app that happens to be in front.
            if SetForegroundWindow(hwnd) != 0 && GetForegroundWindow() == hwnd {
                return true;
            }
            alt_tap();

            let foreground = GetForegroundWindow();
            let foreground_thread = if foreground.is_null() {
                0
            } else {
                GetWindowThreadProcessId(foreground, std::ptr::null_mut())
            };
            let target_thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
            let current = GetCurrentThreadId();

            let attached_foreground = foreground_thread != 0
                && foreground_thread != current
                && AttachThreadInput(current, foreground_thread, TRUE) != 0;
            let attached_target = target_thread != 0
                && target_thread != current
                && target_thread != foreground_thread
                && AttachThreadInput(current, target_thread, TRUE) != 0;

            SetForegroundWindow(hwnd);
            BringWindowToTop(hwnd);

            if attached_target {
                AttachThreadInput(current, target_thread, 0);
            }
            if attached_foreground {
                AttachThreadInput(current, foreground_thread, 0);
            }

            let deadline = Instant::now() + Duration::from_millis(600);
            loop {
                if GetForegroundWindow() == hwnd {
                    return true;
                }
                if Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    pub fn activate(window: &WindowInfo) -> bool {
        let Some(pid) = window.pid else {
            return false;
        };
        find_window(pid, window.title.as_deref(), window.hwnd).is_some_and(raise)
    }

    /// Bring one of SpeakType's own windows to the front. The widget never
    /// activates, so SpeakType is never the foreground app and a plain
    /// `set_focus` is refused: the window would open behind the app in front.
    pub fn bring_to_front(hwnd: isize) -> bool {
        hwnd != 0 && raise(hwnd as HWND)
    }

    pub fn activate_pid(pid: u32) -> bool {
        find_window(pid, None, None).is_some_and(raise)
    }

    /// Key-ups for the modifiers the user may still be physically holding from
    /// the dictation hotkey. Left down, they would turn ⌃V into e.g. Win+Ctrl+V
    /// and the paste would never land.
    fn release_held_modifiers() {
        let held: Vec<u16> = [VK_LWIN, VK_RWIN, VK_MENU, VK_CONTROL, VK_SHIFT]
            .into_iter()
            .filter(|vk| unsafe { GetAsyncKeyState(*vk as i32) } < 0)
            .collect();
        if held.is_empty() {
            return;
        }
        if held.iter().any(|vk| *vk == VK_LWIN || *vk == VK_RWIN) {
            // Windows opens the Start menu on a bare Win key-up. A keystroke
            // in between (Shift, which does nothing alone) cancels that.
            send(&[
                key_input(VK_SHIFT, 0, 0),
                key_input(VK_SHIFT, 0, KEYEVENTF_KEYUP),
            ]);
            std::thread::sleep(Duration::from_millis(10));
        }
        let ups: Vec<INPUT> = held
            .iter()
            .map(|vk| key_input(*vk, 0, KEYEVENTF_KEYUP))
            .collect();
        send(&ups);
        std::thread::sleep(Duration::from_millis(15));
    }

    pub fn simulate_paste() -> bool {
        release_held_modifiers();
        let inputs = [
            key_input(VK_CONTROL, 0, 0),
            key_input(VK_V, 0, 0),
            key_input(VK_V, 0, KEYEVENTF_KEYUP),
            key_input(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ];
        if !send(&inputs) {
            crate::logging::log_message("[paste] Failed to send the paste keystroke");
            return false;
        }
        true
    }

    pub fn type_text(text: &str) -> Result<(), String> {
        for unit in text.encode_utf16() {
            let inputs = [
                key_input(0, unit, KEYEVENTF_UNICODE),
                key_input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ];
            if !send(&inputs) {
                return Err("Couldn't type.".to_string());
            }
        }
        Ok(())
    }

    pub fn simulate_keypress(key_name: &str) -> bool {
        let mut chars = key_name.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return type_text(&ch.to_string()).is_ok();
        }
        let Some(vk) = super::vk_for_key(key_name) else {
            crate::logging::log_message(&format!("[post-paste] Unsupported key '{}'", key_name));
            return false;
        };
        if !send(&[key_input(vk, 0, 0)]) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(12));
        send(&[key_input(vk, 0, KEYEVENTF_KEYUP)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_typing_text_is_one_plain_line() {
        assert_eq!(TEST_TYPING_TEXT, "SpeakType test");
        assert!(TEST_TYPING_TEXT.is_ascii());
        assert!(!TEST_TYPING_TEXT.contains('\n'));
    }

    #[test]
    fn the_taskbar_tray_and_menus_are_never_a_paste_target() {
        for class in [
            "Shell_TrayWnd",
            "TopLevelWindowForOverflowXamlIsland",
            "NotifyIconOverflowWindow",
            "Windows.UI.Core.CoreWindow",
            "#32768",
        ] {
            assert!(is_shell_surface(class, false), "{class}");
        }
        assert!(is_shell_surface("Chrome_WidgetWin_1", true));
        assert!(!is_shell_surface("CASCADIA_HOSTING_WINDOW_CLASS", false));
        assert!(!is_shell_surface("Chrome_WidgetWin_1", false));
    }

    #[test]
    fn post_paste_key_names_map_to_virtual_keys() {
        assert_eq!(vk_for_key("enter"), Some(0x0D));
        assert_eq!(vk_for_key("Return"), Some(0x0D));
        assert_eq!(vk_for_key("tab"), Some(0x09));
        assert_eq!(vk_for_key("space"), Some(0x20));
        assert_eq!(vk_for_key("escape"), Some(0x1B));
        assert_eq!(vk_for_key("esc"), Some(0x1B));
        assert_eq!(vk_for_key("backspace"), Some(0x08));
        assert_eq!(vk_for_key("delete"), Some(0x2E));
        assert_eq!(vk_for_key("up"), Some(0x26));
        assert_eq!(vk_for_key("down"), Some(0x28));
        assert_eq!(vk_for_key("left"), Some(0x25));
        assert_eq!(vk_for_key("right"), Some(0x27));
        assert_eq!(vk_for_key("f5"), None);
        assert_eq!(vk_for_key(""), None);
    }
}
