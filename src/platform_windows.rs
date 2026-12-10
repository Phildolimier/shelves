//! Windows support: a low-level keyboard hook feeds the engine, and a worker thread does the
//! clipboard work.
//!
//! The hook callback has to return fast (Windows drops hooks that stall), so it only runs the
//! engine and hands any commands to the worker over a channel. The worker owns the shelves
//! and a hidden message-only window, which it needs to own the clipboard.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use std::{mem, ptr, thread};

use windows_sys::Win32::Foundation::{GlobalFree, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    VK_LCONTROL, VK_RCONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DispatchMessageW, GetMessageW, PeekMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HWND_MESSAGE, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, MSG, PM_REMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

use crate::engine::{Command, Decision, Engine, Key, Side};

/// How long to leave a shelf on the clipboard after triggering the paste, before putting the
/// user's normal clipboard back. Apps read the clipboard asynchronously, so too short a delay
/// can paste the wrong thing.
const RESTORE_DELAY: Duration = Duration::from_millis(250);

/// How long a save waits for the app's copy to land on the clipboard.
const COPY_TIMEOUT: Duration = Duration::from_millis(500);

const VK_C: u32 = 0x43;
const VK_V: u16 = 0x56;

/// One clipboard format and its raw bytes. A snapshot keeps every format the app offered
/// (plain text, rich text, HTML, images, files), so pasting a shelf behaves like the original.
type Snapshot = Vec<(u32, Vec<u8>)>;

struct HookState {
    engine: Engine,
    commands: Sender<Command>,
}

static HOOK_STATE: OnceLock<Mutex<HookState>> = OnceLock::new();

/// The clipboard's sequence number at the moment Ctrl+C was pressed. A save waits for it to
/// change, which means the app's copy has finished.
static COPY_SEQUENCE: AtomicU32 = AtomicU32::new(0);

pub fn run() {
    let (tx, rx) = mpsc::channel();
    let _ = HOOK_STATE.set(Mutex::new(HookState {
        engine: Engine::default(),
        commands: tx,
    }));
    thread::spawn(move || Worker::new(rx).run());

    unsafe {
        let hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_hook),
            GetModuleHandleW(ptr::null()),
            0,
        );
        if hook.is_null() {
            eprintln!("Couldn't install the keyboard hook.");
            return;
        }

        println!("Shelves is running.");
        println!("  Ctrl+C then 1-9 or 0: put what you copied on that shelf");
        println!("  Ctrl+V then 1-9 or 0: paste from that shelf");
        println!("Close this window to quit. Shelves are kept in memory only.");

        // Low-level hooks are called through this thread's message loop.
        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(hook);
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

        if (down || up) && !injected {
            if let Some(state) = HOOK_STATE.get() {
                if let Ok(mut state) = state.lock() {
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

struct Worker {
    commands: Receiver<Command>,
    window: HWND,
    shelves: [Option<Snapshot>; 10],
    /// Clipboard formats that tell Windows clipboard history (Win+V), cloud clipboard and other
    /// clipboard managers to ignore our own temporary clipboard writes.
    privacy_formats: [(u32, Vec<u8>); 3],
}

impl Worker {
    fn new(commands: Receiver<Command>) -> Self {
        let window = unsafe {
            let class = wide("STATIC");
            let title = wide("Shelves");
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                GetModuleHandleW(ptr::null()),
                ptr::null(),
            )
        };
        let zero_dword = 0u32.to_le_bytes().to_vec();
        let privacy_formats = [
            (
                register("ExcludeClipboardContentFromMonitorProcessing"),
                vec![0],
            ),
            (register("CanIncludeInClipboardHistory"), zero_dword.clone()),
            (register("CanUploadToCloudClipboard"), zero_dword),
        ];
        Self {
            commands,
            window,
            shelves: Default::default(),
            privacy_formats,
        }
    }

    fn run(mut self) {
        loop {
            // Keep pumping messages: other apps message the clipboard owner and wait for it
            // to answer, so a stalled worker would freeze them.
            pump_messages();
            match self.commands.recv_timeout(Duration::from_millis(10)) {
                Ok(command) => self.execute(command),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn execute(&mut self, command: Command) {
        match command {
            Command::SaveShelf(shelf) => self.save_shelf(shelf),
            Command::PasteShelf(shelf) => self.paste_shelf(shelf),
            Command::ReplayPaste => send_keys(&[key(VK_V, false), key(VK_V, true)]),
            Command::ReplayPasteThenReleaseCtrl(side) => {
                send_keys(&[key(VK_V, false), key(VK_V, true), ctrl_up(side)])
            }
            Command::PressV => send_keys(&[key(VK_V, false)]),
            Command::CopyStarted => {} // handled in the hook
        }
    }

    fn save_shelf(&mut self, shelf: u8) {
        let before = COPY_SEQUENCE.load(Ordering::SeqCst);
        let deadline = Instant::now() + COPY_TIMEOUT;
        while unsafe { GetClipboardSequenceNumber() } == before && Instant::now() < deadline {
            wait(Duration::from_millis(10));
        }

        match read_clipboard(self.window) {
            Some(snapshot) if !snapshot.is_empty() => {
                println!("Shelf {shelf}: {}", describe(&snapshot));
                self.shelves[usize::from(shelf - 1)] = Some(snapshot);
            }
            Some(_) => println!("Shelf {shelf}: nothing to save, the clipboard is empty"),
            None => println!("Shelf {shelf}: couldn't open the clipboard"),
        }
    }

    fn paste_shelf(&mut self, shelf: u8) {
        let Some(contents) = self.shelves[usize::from(shelf - 1)].clone() else {
            println!("Shelf {shelf} is empty");
            return;
        };

        let original = read_clipboard(self.window);
        if !write_clipboard(self.window, &contents, &self.privacy_formats) {
            println!("Shelf {shelf}: couldn't open the clipboard");
            return;
        }

        // Ctrl is still physically held, so pressing V makes the app paste.
        send_keys(&[key(VK_V, false), key(VK_V, true)]);
        wait(RESTORE_DELAY);

        if let Some(original) = original {
            write_clipboard(self.window, &original, &self.privacy_formats);
        }
        println!("Pasted shelf {shelf}");
    }
}

fn read_clipboard(window: HWND) -> Option<Snapshot> {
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

fn write_clipboard(window: HWND, snapshot: &Snapshot, extra: &[(u32, Vec<u8>)]) -> bool {
    if !open_clipboard(window) {
        return false;
    }
    unsafe {
        EmptyClipboard();
        for (format, bytes) in snapshot.iter().chain(extra) {
            set_clipboard_bytes(*format, bytes);
        }
        CloseClipboard();
    }
    true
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
fn describe(snapshot: &Snapshot) -> String {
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

fn key(vk: u16, up: bool) -> INPUT {
    key_with_flags(vk, if up { KEYEVENTF_KEYUP } else { 0 })
}

fn ctrl_up(side: Side) -> INPUT {
    match side {
        Side::Left => key_with_flags(VK_LCONTROL, KEYEVENTF_KEYUP),
        Side::Right => key_with_flags(VK_RCONTROL, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY),
    }
}

fn key_with_flags(vk: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_keys(inputs: &[INPUT]) {
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            mem::size_of::<INPUT>() as i32,
        );
    }
}

fn pump_messages() {
    unsafe {
        let mut msg: MSG = mem::zeroed();
        while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Sleeps while still answering window messages.
fn wait(duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        pump_messages();
        thread::sleep(Duration::from_millis(5));
    }
}

fn register(name: &str) -> u32 {
    let name = wide(name);
    unsafe { RegisterClipboardFormatW(name.as_ptr()) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
