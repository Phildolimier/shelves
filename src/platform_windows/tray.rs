//! The system tray icon. Left-click turns Shelves on or off; right-click opens a menu.
//!
//! Tray icons talk to the app through a window, so we create a hidden one. Everything here runs
//! on the main thread, whose message loop delivers the tray's clicks to `window_proc`.

use std::cell::RefCell;
use std::{mem, ptr};

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
    LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};

use super::{hook, wide};

/// The message Windows sends our window when the tray icon is clicked.
const WM_TRAY: u32 = WM_APP + 1;

const MENU_TOGGLE: usize = 1;
const MENU_QUIT: usize = 2;

struct Tray {
    window: HWND,
    icon_on: HICON,
    icon_off: HICON,
    /// Sent to every window when Explorer restarts. The tray is rebuilt from scratch then, so
    /// we have to add our icon again.
    taskbar_created: u32,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

/// Creates the hidden window and adds the tray icon. Returns false if Windows refuses.
pub(super) fn create() -> bool {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("ShelvesTray");
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            return false;
        }

        // A normal top-level window that's never shown. (A message-only window wouldn't get
        // the "Explorer restarted" broadcast.)
        let title = wide("Shelves");
        let window = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if window.is_null() {
            return false;
        }

        let tray = Tray {
            window,
            icon_on: load_icon(instance, 1),
            icon_off: load_icon(instance, 2),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
        };
        let added = tray.notify(NIM_ADD);
        TRAY.with(|t| *t.borrow_mut() = Some(tray));
        added
    }
}

impl Tray {
    /// Adds, updates or removes the tray icon, showing whether Shelves is on.
    unsafe fn notify(&self, action: u32) -> bool {
        let on = hook::is_enabled();
        let mut data: NOTIFYICONDATAW = mem::zeroed();
        data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = if on { self.icon_on } else { self.icon_off };
        let tip = if on { "Shelves: on" } else { "Shelves: off" };
        for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
            *slot = unit;
        }
        Shell_NotifyIconW(action, &data) != 0
    }
}

/// Loads one of our embedded icons (see shelves.rc), or the generic app icon if it's missing.
unsafe fn load_icon(instance: HINSTANCE, id: usize) -> HICON {
    let icon = LoadIconW(instance, id as *const u16);
    if icon.is_null() {
        LoadIconW(ptr::null_mut(), IDI_APPLICATION)
    } else {
        icon
    }
}

/// Runs `f` on the tray, if it exists and isn't already in use further up the call stack.
fn with_tray<R>(f: impl FnOnce(&Tray) -> R) -> Option<R> {
    TRAY.with(|t| t.try_borrow().ok()?.as_ref().map(f))
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_TRAY {
        // The low half of lparam says what the mouse did on the icon.
        match (lparam as u32) & 0xFFFF {
            WM_LBUTTONUP => toggle(),
            WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(window),
            _ => {}
        }
        return 0;
    }
    if with_tray(|t| t.taskbar_created != 0 && t.taskbar_created == message) == Some(true) {
        with_tray(|t| t.notify(NIM_ADD));
        return 0;
    }
    DefWindowProcW(window, message, wparam, lparam)
}

fn toggle() {
    let on = !hook::is_enabled();
    hook::set_enabled(on);
    with_tray(|t| unsafe { t.notify(NIM_MODIFY) });
    println!("Shelves is {}", if on { "on" } else { "off" });
}

unsafe fn show_menu(window: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let on_label = wide("On");
    let quit_label = wide("Quit Shelves");
    let check = if hook::is_enabled() {
        MF_CHECKED
    } else {
        MF_UNCHECKED
    };
    AppendMenuW(menu, MF_STRING | check, MENU_TOGGLE, on_label.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    AppendMenuW(menu, MF_STRING, MENU_QUIT, quit_label.as_ptr());

    let mut cursor = POINT { x: 0, y: 0 };
    GetCursorPos(&mut cursor);
    // Windows quirk: without these two calls the menu won't close when you click elsewhere.
    SetForegroundWindow(window);
    let choice = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
        cursor.x,
        cursor.y,
        0,
        window,
        ptr::null(),
    );
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(menu);

    match choice as usize {
        MENU_TOGGLE => toggle(),
        MENU_QUIT => quit(),
        _ => {}
    }
}

/// Removes the tray icon and ends the main message loop, which shuts the app down.
fn quit() {
    with_tray(|t| unsafe { t.notify(NIM_DELETE) });
    unsafe { PostQuitMessage(0) };
}
