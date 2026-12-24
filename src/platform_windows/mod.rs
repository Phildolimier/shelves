//! Windows support.
//!
//! - `hook`: the keyboard hook that feeds every key press to the engine.
//! - `worker`: a background thread that owns the shelves and does the clipboard work.
//! - `clipboard`: reading and writing the clipboard, every format at once.
//! - `tray`: the system tray icon for turning Shelves on and off, or quitting.

mod clipboard;
mod hook;
mod tray;
mod worker;

use std::{mem, ptr};

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MessageBoxW, TranslateMessage, MB_ICONERROR, MB_ICONINFORMATION,
    MB_OK, MSG,
};

pub fn run() {
    if already_running() {
        message_box(
            "Shelves is already running. Look for its icon in the system tray.",
            MB_ICONINFORMATION,
        );
        return;
    }

    let commands = worker::start();
    let Some(hook) = hook::install(commands) else {
        message_box(
            "Shelves couldn't start: Windows refused the keyboard hook.",
            MB_ICONERROR,
        );
        return;
    };
    if !tray::create() {
        message_box(
            "Shelves couldn't add its icon to the system tray.",
            MB_ICONERROR,
        );
        hook::uninstall(hook);
        return;
    }

    // Only visible in debug builds; release builds have no console window.
    println!("Shelves is running. Its icon is in the system tray.");
    println!("  Ctrl+C then 1-9 or 0: put what you copied on that shelf");
    println!("  Ctrl+V then 1-9 or 0: paste from that shelf");
    println!("Left-click the tray icon to turn Shelves on or off. Right-click it to quit.");

    // The keyboard hook and the tray icon are both called through this message loop. It ends
    // when "Quit Shelves" is chosen from the tray menu.
    unsafe {
        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    hook::uninstall(hook);
}

/// True if another copy of Shelves is already running. Two copies would both react to every
/// hotkey, so only one is allowed.
fn already_running() -> bool {
    let name = wide("Local\\Shelves-single-instance");
    unsafe {
        // The mutex stays open until the app exits, which is what marks it as running.
        let mutex = CreateMutexW(ptr::null(), 0, name.as_ptr());
        !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS
    }
}

fn message_box(text: &str, icon: u32) {
    let text = wide(text);
    let caption = wide("Shelves");
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | icon,
        )
    };
}

/// Converts a Rust string to the null-terminated UTF-16 that Windows functions expect.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
