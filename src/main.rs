// For now the console window is the UI: it logs what gets shelved and pasted, and closing it
// quits the app. A tray icon will replace it later.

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
