# Shelves

Ten numbered clipboard shelves. Copy something onto a shelf with `Ctrl+C+1`, take it back down with `Ctrl+V+1`.

Your normal clipboard keeps working the way it always has. Shelves sit next to it.

| Keys | What happens |
| --- | --- |
| `Ctrl+C`, then `1`–`9` or `0` (Ctrl still held) | Copies as usual, and also puts it on that shelf |
| `Ctrl+V`, then `1`–`9` or `0` (Ctrl still held) | Pastes that shelf instead of the clipboard |
| `Ctrl+C` / `Ctrl+V` on their own | Normal copy and paste |

`0` is shelf 10. Number pad digits work too. Shelves hold anything the clipboard can: text, formatted text, images and files.

Shelves lives in the system tray. Left-click its icon to turn it on or off (the icon turns gray when it's off, and every key works normally). Right-click for the menu, including Quit.

## Status

Early prototype. Windows only for now, macOS is next.

## Running it

Download `shelves.exe` from the latest [CI run](../../actions/workflows/ci.yml) (under Artifacts), or build it yourself:

```
cargo run --release
```

The release build runs quietly in the tray. `cargo run` without `--release` also opens a console window that logs what gets shelved and pasted, which is handy while working on it.

Only one copy runs at a time. Starting it again just tells you it's already in the tray.

## How it works

Shelves installs a low-level keyboard hook and watches for Ctrl+C or Ctrl+V followed by a digit.

Copy is simple: the app's normal copy goes through, and the digit tells Shelves to save the result.

Paste is the interesting part. Apps paste the instant `Ctrl+V` goes down, before Shelves can know whether a digit is coming. So Shelves holds `V` back for a moment:

- If a digit follows, it puts that shelf on the clipboard, sends the paste itself, then puts your clipboard back.
- If `V` comes up with no digit, it replays a normal paste.
- If you hold `Ctrl+V` down to paste repeatedly, it gets out of the way.

The key handling lives in [`src/engine.rs`](src/engine.rs) with no OS code in it, so it's unit tested on every platform. The Windows parts are in [`src/platform_windows/`](src/platform_windows): the keyboard hook, the clipboard worker, and the tray icon.

The tray icons are drawn by [`assets/make_icons.py`](assets/make_icons.py) and built into the .exe by `build.rs`.

## Privacy

Shelves are kept in memory only and are gone when you quit. Nothing is written to disk or sent anywhere. The temporary clipboard writes Shelves makes while pasting are marked so Windows clipboard history (Win+V) and cloud clipboard skip them.

## Known limits

- Plain `Ctrl+V` pastes when you release `V`, not when you press it. You probably won't notice.
- Windows won't let a normal app read keys typed into apps running as administrator, so shelves don't work there unless Shelves also runs as administrator.
- Some games and anti-cheat software block keyboard hooks.
- Antivirus may be suspicious of any app that watches the keyboard. The code is all here if you want to check what it does.

## Roadmap

- macOS support
- Shelf previews and "clear shelves" in the tray menu
- Option to launch at sign-in
- Signed releases

## License

MIT
