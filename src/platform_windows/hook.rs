//! The low-level keyboard hook. Windows calls it for every key press and release on the
//! system, before any app sees them.
//!
//! It has to return fast (Windows removes hooks that stall), so it only runs the engine and
//! hands any work to the worker thread.

use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LCONTROL, VK_LMENU, VK_RCONTROL, VK_RMENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::engine::{Command, Decision, Engine, Key, Side};

const VK_C: u32 = 0x43;

struct HookState {
    engine: Engine,
    commands: Sender<Command>,
}

static HOOK_STATE: OnceLock<Mutex<HookState>> = OnceLock::new();

/// Whether Shelves is on. When off, every key passes straight through.
static ENABLED: AtomicBool = AtomicBool::new(true);

/// The clipboard's sequence number at the moment Ctrl+C was pressed. A save waits for it to
/// change, which means the app's copy has finished.
pub(super) static COPY_SEQUENCE: AtomicU32 = AtomicU32::new(0);

/// Installs the hook. Returns `None` if Windows refuses.
pub(super) fn install(commands: Sender<Command>) -> Option<HHOOK> {
    let _ = HOOK_STATE.set(Mutex::new(HookState {
        engine: Engine::default(),
        commands,
    }));
    let hook = unsafe {
        SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_hook),
            GetModuleHandleW(ptr::null()),
            0,
        )
    };
    (!hook.is_null()).then_some(hook)
}

pub(super) fn uninstall(hook: HHOOK) {
    unsafe { UnhookWindowsHookEx(hook) };
}

pub(super) fn is_enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// Turns Shelves on or off, and forgets any half-finished hotkey so nothing gets stuck.
pub(super) fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::SeqCst);
    if let Some(state) = HOOK_STATE.get() {
        if let Ok(mut state) = state.lock() {
            state.engine = Engine::default();
        }
    }
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let event = &*(lparam as *const KBDLLHOOKSTRUCT);
        let message = wparam as u32;
        let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let up = message == WM_KEYUP || message == WM_SYSKEYUP;
        // Skip injected keys, including our own replayed pastes, so we never react to them.
        let injected = event.flags & LLKHF_INJECTED != 0;

        if (down || up) && !injected && ENABLED.load(Ordering::SeqCst) {
            if let Some(state) = HOOK_STATE.get() {
                if let Ok(mut state) = state.lock() {
                    state.engine.drop_missed_releases(is_down);
                    let (decision, command) = state.engine.handle(map_key(event.vkCode), down);
                    match command {
                        Some(Command::CopyStarted) => {
                            COPY_SEQUENCE.store(GetClipboardSequenceNumber(), Ordering::SeqCst);
                        }
                        Some(command) => {
                            let _ = state.commands.send(command);
                        }
                        None => {}
                    }
                    if decision == Decision::Swallow {
                        return 1;
                    }
                }
            }
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

/// Whether Windows says this Ctrl or Alt key is held right now.
fn is_down(key: Key) -> bool {
    let vk = match key {
        Key::Ctrl(Side::Left) => VK_LCONTROL,
        Key::Ctrl(Side::Right) => VK_RCONTROL,
        Key::Alt(Side::Left) => VK_LMENU,
        Key::Alt(Side::Right) => VK_RMENU,
        _ => return false,
    };
    // The top bit, which makes the value negative, means the key is down.
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

fn map_key(vk: u32) -> Key {
    match vk {
        0xA2 => Key::Ctrl(Side::Left),
        0xA3 => Key::Ctrl(Side::Right),
        0xA4 => Key::Alt(Side::Left),
        0xA5 => Key::Alt(Side::Right),
        0x10 | 0xA0 | 0xA1 => Key::Shift,
        VK_C => Key::C,
        0x56 => Key::V,
        0x30..=0x39 => Key::Digit((vk - 0x30) as u8),
        0x60..=0x69 => Key::Digit((vk - 0x60) as u8), // number pad
        _ => Key::Other,
    }
}
