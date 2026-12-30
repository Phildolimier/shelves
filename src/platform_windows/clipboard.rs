//! Reading and writing the whole clipboard, every format at once.

use std::{ptr, thread, time::Duration};

use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
    OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

/// One clipboard format and its raw bytes. A snapshot keeps every format the app offered
/// (plain text, rich text, HTML, images, files), so pasting a shelf behaves like the original.
pub(super) type Snapshot = Vec<(u32, Vec<u8>)>;

pub(super) fn read_clipboard(window: HWND) -> Option<Snapshot> {
    if !open_clipboard(window) {
        return None;
    }
    let mut snapshot = Vec::new();
    unsafe {
        let mut format = 0;
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                break;
            }
            if !is_copyable(format) {
                continue;
            }
            let handle = GetClipboardData(format);
            if handle.is_null() {
                continue;
            }
            let size = GlobalSize(handle);
            if size == 0 {
                continue;
            }
            let data = GlobalLock(handle) as *const u8;
            if data.is_null() {
                continue;
            }
            snapshot.push((format, std::slice::from_raw_parts(data, size).to_vec()));
            GlobalUnlock(handle);
        }
        CloseClipboard();
    }
    Some(snapshot)
}

pub(super) fn write_clipboard(window: HWND, snapshot: &Snapshot, extra: &[(u32, Vec<u8>)]) -> bool {
    if !open_clipboard(window) {
        return false;
    }
    unsafe {
        replace_contents(snapshot, extra);
        CloseClipboard();
    }
    true
}

/// Puts the user's clipboard back, unless something else was copied since our last write.
pub(super) fn restore_clipboard(window: HWND, snapshot: &Snapshot, extra: &[(u32, Vec<u8>)]) {
    if !open_clipboard(window) {
        return;
    }
    unsafe {
        // Checked while we have the clipboard open, so no copy can slip in before the write.
        if is_ours(window) {
            replace_contents(snapshot, extra);
        }
        CloseClipboard();
    }
}

/// True if we were the last to write to the clipboard. Any app that copies becomes its owner.
pub(super) fn is_ours(window: HWND) -> bool {
    unsafe { GetClipboardOwner() == window }
}

/// Replaces everything on the clipboard, which must be open.
unsafe fn replace_contents(snapshot: &Snapshot, extra: &[(u32, Vec<u8>)]) {
    EmptyClipboard();
    for (format, bytes) in snapshot.iter().chain(extra) {
        set_clipboard_bytes(*format, bytes);
    }
}

unsafe fn set_clipboard_bytes(format: u32, bytes: &[u8]) {
    let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
    if handle.is_null() {
        return;
    }
    let data = GlobalLock(handle) as *mut u8;
    if data.is_null() {
        GlobalFree(handle);
        return;
    }
    ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
    GlobalUnlock(handle);
    // On success the clipboard owns the memory; on failure we still do.
    if SetClipboardData(format, handle).is_null() {
        GlobalFree(handle);
    }
}

/// Another app may have the clipboard open for a moment, so retry briefly.
fn open_clipboard(window: HWND) -> bool {
    for _ in 0..20 {
        if unsafe { OpenClipboard(window) } != 0 {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Formats stored as plain memory blocks can be copied byte for byte. The rest are GDI
/// handles or app-private handles that can't be. Windows recreates the common ones, such as
/// CF_BITMAP from CF_DIB, on its own.
fn is_copyable(format: u32) -> bool {
    !matches!(
        format,
        2 | 3 | 9 | 14 // CF_BITMAP, CF_METAFILEPICT, CF_PALETTE, CF_ENHMETAFILE
            | 0x80 | 0x82 | 0x83 | 0x8E // owner-display and display formats
            | 0x200..=0x3FF // CF_PRIVATEFIRST..CF_GDIOBJLAST
    )
}

/// A short console description of what's on a shelf.
pub(super) fn describe(snapshot: &Snapshot) -> String {
    const CF_UNICODETEXT: u32 = 13;
    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;

    if let Some((_, bytes)) = snapshot.iter().find(|(f, _)| *f == CF_UNICODETEXT) {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .collect();
        let text = String::from_utf16_lossy(&units).replace(['\r', '\n'], " ");
        let preview: String = text.chars().take(50).collect();
        let more = if text.chars().count() > 50 { "…" } else { "" };
        return format!("\"{preview}{more}\"");
    }
    if snapshot.iter().any(|(f, _)| *f == CF_DIB) {
        return "an image".to_string();
    }
    if snapshot.iter().any(|(f, _)| *f == CF_HDROP) {
        return "files".to_string();
    }
    format!("{} clipboard format(s)", snapshot.len())
}
