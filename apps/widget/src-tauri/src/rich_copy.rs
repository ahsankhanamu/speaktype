//! A session copy that every app can paste: one pasteboard item carrying plain
//! text (words and image paths, for terminals and coding agents), HTML with the
//! images inline (browsers, Docs, Slack), RTFD with the images attached (Notes,
//! Mail, Pages) and a private marker so SpeakType's own clipboard watcher never
//! records the copy as a clip. The app being pasted into takes what it reads.

/// The marker type on every session copy.
pub const MARKER: &str = "com.speaktype.session-copy";

/// What goes on the pasteboard: the plain text, the HTML with inline images,
/// and the HTML with `file://` images that rich text is made from.
pub struct SessionCopy<'a> {
    pub text: &'a str,
    pub html: &'a str,
    pub html_for_rich_text: &'a str,
}

/// The CF_HTML payload the Windows clipboard expects: a header of byte
/// offsets followed by the fragment wrapped in the fragment markers. The
/// offsets are fixed-width, so the header's own length is known before the
/// numbers are filled in and the math stays simple.
///
/// <https://learn.microsoft.com/windows/win32/dataxchg/html-clipboard-format>
#[cfg(any(target_os = "windows", test))]
pub(crate) fn cf_html(fragment: &str) -> String {
    const PREFIX: &str = "<html><body><!--StartFragment-->";
    const SUFFIX: &str = "<!--EndFragment--></body></html>";
    let empty_header = format!(
        "Version:0.9\r\nStartHTML:{:010}\r\nEndHTML:{:010}\r\n\
         StartFragment:{:010}\r\nEndFragment:{:010}\r\n",
        0, 0, 0, 0
    );
    let start_html = empty_header.len();
    let start_fragment = start_html + PREFIX.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + SUFFIX.len();
    format!(
        "Version:0.9\r\nStartHTML:{:010}\r\nEndHTML:{:010}\r\n\
         StartFragment:{:010}\r\nEndFragment:{:010}\r\n{}{}{}",
        start_html, end_html, start_fragment, end_fragment, PREFIX, fragment, SUFFIX
    )
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{SessionCopy, MARKER};
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2_app_kit::{
        NSAttributedStringAppKitDocumentFormats, NSPasteboard, NSPasteboardTypeHTML,
        NSPasteboardTypeRTFD, NSPasteboardTypeString,
    };
    use objc2_foundation::{NSAttributedString, NSData, NSDictionary, NSRange, NSString};

    /// RTFD made from HTML whose images are `file://` URLs. AppKit's HTML import
    /// uses WebKit, so this must run on the main thread.
    pub fn rtfd_from_html(html: &str) -> Option<Retained<NSData>> {
        let data = NSData::with_bytes(html.as_bytes());
        unsafe {
            let text = NSAttributedString::initWithHTML_documentAttributes(
                NSAttributedString::alloc(),
                &data,
                None,
            )?;
            text.RTFDFromRange_documentAttributes(
                NSRange::new(0, text.length()),
                &NSDictionary::new(),
            )
        }
    }

    pub fn write(board: &NSPasteboard, copy: &SessionCopy, rtfd: Option<&NSData>) -> bool {
        let marker = NSString::from_str(MARKER);
        unsafe {
            board.clearContents();
            let mut ok =
                board.setString_forType(&NSString::from_str(copy.text), NSPasteboardTypeString);
            ok &= board.setString_forType(&NSString::from_str(copy.html), NSPasteboardTypeHTML);
            if let Some(rtfd) = rtfd {
                ok &= board.setData_forType(Some(rtfd), NSPasteboardTypeRTFD);
            }
            ok &= board.setData_forType(Some(&NSData::new()), &marker);
            ok
        }
    }

    pub fn has_marker(board: &NSPasteboard) -> bool {
        let marker = NSString::from_str(MARKER);
        board
            .types()
            .is_some_and(|types| types.iter().any(|t| t.isEqualToString(&marker)))
    }
}

/// Put a session copy on the clipboard. Rich text is built on the main thread
/// (AppKit requires it); the pasteboard write itself is thread-safe.
#[cfg(target_os = "macos")]
pub fn write_session_copy(app: &tauri::AppHandle, copy: SessionCopy) -> Result<(), String> {
    use objc2_foundation::MainThreadMarker;
    let rich_html = copy.html_for_rich_text.to_owned();
    let rtfd = if MainThreadMarker::new().is_some() {
        mac::rtfd_from_html(&rich_html).map(|d| d.to_vec())
    } else {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(mac::rtfd_from_html(&rich_html).map(|d| d.to_vec()));
        })
        .map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    };
    let rtfd = rtfd.map(|bytes| objc2_foundation::NSData::with_bytes(&bytes));
    let board = objc2_app_kit::NSPasteboard::generalPasteboard();
    if mac::write(&board, &copy, rtfd.as_deref()) {
        Ok(())
    } else {
        Err("The clipboard didn't accept the copy".into())
    }
}

#[cfg(target_os = "windows")]
mod win {
    use super::{cf_html, SessionCopy, MARKER};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, IsClipboardFormatAvailable, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

    /// Closes the clipboard when the write is done, however it ends.
    struct OpenClipboardGuard;

    impl OpenClipboardGuard {
        fn new() -> Option<Self> {
            // Another app may hold the clipboard for a moment.
            for _ in 0..10 {
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Some(Self);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        }
    }

    impl Drop for OpenClipboardGuard {
        fn drop(&mut self) {
            unsafe { CloseClipboard() };
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn register(name: &str) -> u32 {
        let name = wide(name);
        unsafe { RegisterClipboardFormatW(name.as_ptr()) }
    }

    /// Copy `bytes` into a movable global block and hand it to the clipboard.
    /// The system owns the block afterwards; on failure it is freed here.
    unsafe fn set_bytes(format: u32, bytes: &[u8]) -> bool {
        let block: HGLOBAL = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) };
        if block.is_null() {
            return false;
        }
        let ptr = unsafe { GlobalLock(block) };
        if ptr.is_null() {
            unsafe { GlobalFree(block) };
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
            GlobalUnlock(block);
        }
        if unsafe { SetClipboardData(format, block) }.is_null() {
            unsafe { GlobalFree(block) };
            return false;
        }
        true
    }

    fn nul_terminated_utf8(text: &str) -> Vec<u8> {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        bytes
    }

    pub fn write(copy: &SessionCopy) -> bool {
        let Some(_guard) = OpenClipboardGuard::new() else {
            return false;
        };
        if unsafe { EmptyClipboard() } == 0 {
            return false;
        }

        let text = wide(copy.text);
        // SAFETY: `text` lives until the end of this function and the byte view
        // covers exactly its initialized u16 elements.
        let text_bytes = unsafe {
            std::slice::from_raw_parts(
                text.as_ptr() as *const u8,
                text.len() * std::mem::size_of::<u16>(),
            )
        };
        let html = cf_html(copy.html);
        let marker = register(MARKER);

        unsafe {
            set_bytes(CF_UNICODETEXT as u32, text_bytes)
                && set_bytes(register("HTML Format"), &nul_terminated_utf8(&html))
                && set_bytes(marker, &[0u8])
        }
    }

    pub fn has_marker() -> bool {
        let marker = register(MARKER);
        marker != 0 && unsafe { IsClipboardFormatAvailable(marker) } != 0
    }
}

/// Put a session copy on the clipboard.
#[cfg(target_os = "windows")]
pub fn write_session_copy(_app: &tauri::AppHandle, copy: SessionCopy) -> Result<(), String> {
    if win::write(&copy) {
        Ok(())
    } else {
        Err("The clipboard didn't accept the copy".into())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn write_session_copy(_app: &tauri::AppHandle, copy: SessionCopy) -> Result<(), String> {
    crate::commands::copy_to_clipboard(copy.text.to_owned())
}

/// Whether the clipboard holds a session copy SpeakType made.
pub fn is_session_copy() -> bool {
    #[cfg(target_os = "macos")]
    {
        mac::has_marker(&objc2_app_kit::NSPasteboard::generalPasteboard())
    }
    #[cfg(target_os = "windows")]
    {
        win::has_marker()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

#[cfg(test)]
mod cf_html_tests {
    use super::cf_html;

    fn offset(doc: &str, key: &str) -> usize {
        let at = doc.find(key).expect("header field") + key.len();
        doc[at..at + 10].parse().expect("ten-digit offset")
    }

    #[test]
    fn offsets_point_at_the_fragment_and_the_document_end() {
        let fragment = "<p>hello <b>world</b></p>";
        let doc = cf_html(fragment);
        let start_html = offset(&doc, "StartHTML:");
        let end_html = offset(&doc, "EndHTML:");
        let start_fragment = offset(&doc, "StartFragment:");
        let end_fragment = offset(&doc, "EndFragment:");

        assert_eq!(start_html, doc.find("<html>").expect("document start"));
        assert_eq!(&doc[start_fragment..end_fragment], fragment);
        assert_eq!(
            &doc[start_html..start_fragment],
            "<html><body><!--StartFragment-->"
        );
        assert_eq!(end_html, doc.len());
        assert_eq!(
            &doc[end_fragment..end_html],
            "<!--EndFragment--></body></html>"
        );
    }

    #[test]
    fn an_empty_fragment_still_has_a_valid_header() {
        let doc = cf_html("");
        assert_eq!(offset(&doc, "StartFragment:"), offset(&doc, "EndFragment:"));
        assert_eq!(offset(&doc, "EndHTML:"), doc.len());
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeHTML, NSPasteboardTypeString};

    #[test]
    fn a_session_copy_carries_text_html_and_the_marker() {
        // A private pasteboard: the person's clipboard is never touched.
        let board = NSPasteboard::pasteboardWithUniqueName();
        let copy = SessionCopy {
            text: "hello ![Mark 1](</a b.png>)",
            html: "<p>hello</p>",
            html_for_rich_text: "<p>hello</p>",
        };
        assert!(mac::write(&board, &copy, None));
        let text = unsafe { board.stringForType(NSPasteboardTypeString) }.expect("text");
        let html = unsafe { board.stringForType(NSPasteboardTypeHTML) }.expect("html");
        assert_eq!(text.to_string(), copy.text);
        assert_eq!(html.to_string(), copy.html);
        assert!(mac::has_marker(&board));
    }

    #[test]
    fn an_ordinary_copy_has_no_marker() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        unsafe {
            board.clearContents();
            board.setString_forType(
                &objc2_foundation::NSString::from_str("copied elsewhere"),
                NSPasteboardTypeString,
            );
        }
        assert!(!mac::has_marker(&board));
    }
}
