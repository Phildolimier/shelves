// Release builds run as a tray app with no console window. Debug builds (`cargo run`) keep the
// console so you can see what gets shelved and pasted.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))]
mod engine;

#[cfg(windows)]
mod platform_windows;

fn main() {
    #[cfg(windows)]
    platform_windows::run();

    #[cfg(not(windows))]
    {
        eprintln!("Shelves only runs on Windows for now. macOS support is planned.");
        std::process::exit(1);
    }
}
