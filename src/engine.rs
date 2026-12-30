//! The hotkey logic, with no OS code so it can be unit tested anywhere.
//!
//! The platform layer passes every physical key event to [`Engine::handle`], which says whether
//! to let the key through and what work, if any, to do.
//!
//! Copy is easy: the normal copy goes through, and a digit afterwards saves it to a shelf.
//! Paste is the tricky part: apps paste the moment Ctrl+V goes down, so we hold V back until we
//! know whether a digit follows. No digit means we replay a normal paste.

use std::mem;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Ctrl(Side),
    Alt(Side),
    Shift,
    C,
    V,
    /// 0 to 9, from the top row or the number pad.
    Digit(u8),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Let the key reach the app.
    Pass,
    /// Hide the key from every app.
    Swallow,
}

/// Work for the platform layer to carry out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Ctrl+C went down. Note the clipboard's state so a save can wait for the copy to land.
    CopyStarted,
    /// Save the clipboard to this shelf (1 to 10).
    SaveShelf(u8),
    /// Paste this shelf (1 to 10).
    PasteShelf(u8),
    /// Press and release V. Ctrl is still held, so the app does a normal paste.
    ReplayPaste,
    /// Ctrl came up before V. Replay the paste, then release that Ctrl, which we held back.
    ReplayPasteThenReleaseCtrl(Side),
    /// V is auto-repeating. Press it and let the rest of the repeats through.
    PressV,
}

/// What to do with a key event: let it through or hide it, plus any work to carry out.
pub type Outcome = (Decision, Option<Command>);

use Decision::{Pass, Swallow};
const PASS: Outcome = (Pass, None);
const SWALLOW: Outcome = (Swallow, None);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum PasteState {
    #[default]
    Idle,
    /// Ctrl+V is down and hidden. Waiting for a digit or for V to come up.
    Pending,
    /// V was held into auto-repeat, so we stopped waiting and let it act normally.
    Passthrough,
    /// A shelf was pasted. Hide V until it comes up.
    ShelfPasted,
}

#[derive(Debug, Default)]
pub struct Engine {
    /// Whether the left and right Ctrl keys are held, indexed by [`Side`]. Same for Alt.
    ctrl: [bool; 2],
    alt: [bool; 2],
    /// Ctrl+C was pressed during this Ctrl hold, so a digit saves to a shelf.
    copy_armed: bool,
    paste: PasteState,
    /// Digits whose press we hid, so we hide their release too.
    swallowed_digits: [bool; 10],
}

impl Engine {
    /// Handles one physical key event. `down` is true for presses, including auto-repeat.
    pub fn handle(&mut self, key: Key, down: bool) -> Outcome {
        match key {
            Key::Ctrl(side) => self.on_ctrl(side, down),
            Key::Alt(side) => {
                self.alt[side as usize] = down;
                PASS
            }
            Key::C if down && self.hotkey_held() => {
                self.copy_armed = true;
                (Pass, Some(Command::CopyStarted))
            }
            Key::V if down => self.on_v_down(),
            Key::V => self.on_v_up(),
            Key::Digit(digit) => self.on_digit(digit, down),
            Key::Other if down => self.on_other_down(),
            Key::Shift | Key::C | Key::Other => PASS,
        }
    }

    /// Forgets any Ctrl or Alt key that `is_down` says is no longer held.
    ///
    /// Key releases can go missing: Windows hides them during Ctrl+Alt+Del, for example. If one
    /// did, whatever was in progress is stale, so drop that too.
    pub fn drop_missed_releases(&mut self, is_down: impl Fn(Key) -> bool) {
        let mut missed = false;
        for side in [Side::Left, Side::Right] {
            let i = side as usize;
            if self.ctrl[i] && !is_down(Key::Ctrl(side)) {
                self.ctrl[i] = false;
                missed = true;
            }
            if self.alt[i] && !is_down(Key::Alt(side)) {
                self.alt[i] = false;
                missed = true;
            }
        }
        if missed {
            *self = Self {
                ctrl: self.ctrl,
                alt: self.alt,
                ..Self::default()
            };
        }
    }

    /// Ctrl without Alt. Ctrl+Alt is AltGr on many keyboard layouts, so we leave it alone.
    fn hotkey_held(&self) -> bool {
        self.ctrl.contains(&true) && !self.alt.contains(&true)
    }

    fn on_ctrl(&mut self, side: Side, down: bool) -> Outcome {
        self.ctrl[side as usize] = down;
        if down || self.ctrl.contains(&true) {
            return PASS;
        }
        // Every Ctrl key is now up, which ends any copy or paste in progress.
        self.copy_armed = false;
        match mem::take(&mut self.paste) {
            // V is still down with no digit. Do the normal paste, then release Ctrl ourselves
            // so the app sees Ctrl+V in the right order.
            PasteState::Pending => (Swallow, Some(Command::ReplayPasteThenReleaseCtrl(side))),
            _ => PASS,
        }
    }

    fn on_v_down(&mut self) -> Outcome {
        if !self.hotkey_held() {
            return PASS;
        }
        // Once V is pressed, a digit is about pasting, not saving.
        self.copy_armed = false;
        match self.paste {
            PasteState::Idle => {
                self.paste = PasteState::Pending;
                SWALLOW
            }
            // A second press while pending is auto-repeat: the user is holding Ctrl+V to paste
            // over and over, so stop waiting and act normally.
            PasteState::Pending => {
                self.paste = PasteState::Passthrough;
                (Swallow, Some(Command::PressV))
            }
            PasteState::Passthrough => PASS,
            PasteState::ShelfPasted => SWALLOW,
        }
    }

    fn on_v_up(&mut self) -> Outcome {
        match mem::take(&mut self.paste) {
            // No digit came, so it was a normal paste.
            PasteState::Pending => (Swallow, Some(Command::ReplayPaste)),
            PasteState::ShelfPasted => SWALLOW,
            PasteState::Idle | PasteState::Passthrough => PASS,
        }
    }

    fn on_digit(&mut self, digit: u8, down: bool) -> Outcome {
        let i = usize::from(digit.min(9));
        if !down {
            return if mem::take(&mut self.swallowed_digits[i]) {
                SWALLOW
            } else {
                PASS
            };
        }
        if self.swallowed_digits[i] {
            return SWALLOW; // auto-repeat of a digit we already acted on
        }
        if !self.hotkey_held() {
            return PASS;
        }

        let shelf = if digit == 0 { 10 } else { digit };
        let command = match self.paste {
            PasteState::Pending | PasteState::ShelfPasted => {
                self.paste = PasteState::ShelfPasted;
                Command::PasteShelf(shelf)
            }
            _ if self.copy_armed => Command::SaveShelf(shelf),
            // Plain Ctrl+digit, like switching browser tabs, is left alone.
            _ => return PASS,
        };
        self.swallowed_digits[i] = true;
        (Swallow, Some(command))
    }

    fn on_other_down(&mut self) -> Outcome {
        // Another shortcut in between (say Ctrl+C, Ctrl+A, 1) ends the copy.
        self.copy_armed = false;
        if self.paste == PasteState::Pending {
            // Another key while Ctrl+V is held: skip the shelf and do the normal paste.
            self.paste = PasteState::Idle;
            return (Pass, Some(Command::ReplayPaste));
        }
        PASS
    }
}

#[cfg(test)]
mod tests;
