//! The worker thread: owns the shelves and does the clipboard work the hook asks for.
//!
//! It needs a hidden message-only window to own the clipboard, and it keeps answering window
//! messages while it works, since other apps message the clipboard owner and wait for a reply.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use std::{mem, ptr, thread};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::DataExchange::{
    GetClipboardSequenceNumber, RegisterClipboardFormatW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    VK_LCONTROL, VK_RCONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, PeekMessageW, TranslateMessage, HWND_MESSAGE, MSG, PM_REMOVE,
};

use super::clipboard::{
    describe, is_ours, read_clipboard, restore_clipboard, write_clipboard, Snapshot,
};
use super::{hook, wide};
use crate::engine::{Command, Side};

/// How long to leave a shelf on the clipboard after triggering the paste, before putting the
/// user's normal clipboard back. Apps read the clipboard asynchronously, so too short a delay
/// can paste the wrong thing.
const RESTORE_DELAY: Duration = Duration::from_millis(250);

/// How long a save waits for the app's copy to land on the clipboard.
const COPY_TIMEOUT: Duration = Duration::from_millis(500);

const VK_V: u16 = 0x56;

/// Starts the worker thread and returns the channel for sending it commands.
pub(super) fn start() -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || Worker::new(rx).run());
    tx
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
        let before = hook::COPY_SEQUENCE.load(Ordering::SeqCst);
        let deadline = Instant::now() + COPY_TIMEOUT;
        // Our own writes change the sequence number too, so check who made the change.
        while unsafe { GetClipboardSequenceNumber() } == before || is_ours(self.window) {
            if Instant::now() >= deadline {
                // Most likely nothing was selected. Keep what's already on the shelf.
                println!("Shelf {shelf}: nothing was copied, so it wasn't changed");
                return;
            }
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
            restore_clipboard(self.window, &original, &self.privacy_formats);
        }
        println!("Pasted shelf {shelf}");
    }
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
