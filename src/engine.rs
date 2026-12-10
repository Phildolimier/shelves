//! The hotkey logic, kept free of any OS code so it can be unit tested anywhere.
//!
//! The platform layer feeds every physical key event into [`Engine::handle`] and gets back
//! whether to let the key through or swallow it, plus an optional [`Command`] to carry out.
//!
//! The tricky part is paste. Apps paste the moment `Ctrl+V` goes down, before we can know
//! whether a digit is coming. So we hold `V` back: if a digit arrives while `Ctrl+V` is held we
//! paste that shelf instead, and if `V` is released with no digit we replay a normal paste.
//! Copy is easier: the normal copy is allowed to happen, and a digit afterwards just saves the
//! result onto a shelf.

/// Left or right modifier key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// The keys the engine cares about. Everything else is [`Key::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Ctrl(Side),
    Alt(Side),
    Shift,
    C,
    V,
    /// A digit key, `0..=9`, from the top row or the number pad.
    Digit(u8),
    Other,
}

/// What to do with the key event that was just handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Let the key reach the focused app as normal.
    Pass,
    /// Hide the key from every app.
    Swallow,
}

/// Work for the platform layer to carry out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// `Ctrl+C` was pressed. Note the clipboard's state now, so a later save can wait
    /// for the copy to actually land.
    CopyStarted,
    /// Save whatever is on the clipboard onto this shelf (1 to 10).
    SaveShelf(u8),
    /// Paste the contents of this shelf (1 to 10) into the focused app.
    PasteShelf(u8),
    /// Press and release `V`. Ctrl is still held, so the app does a normal paste.
    ReplayPaste,
    /// Ctrl was released before `V`. Press and release `V`, then release that Ctrl key,
    /// which we held back so the replayed paste still sees Ctrl.
    ReplayPasteThenReleaseCtrl(Side),
    /// `V` is being held down long enough to auto-repeat. Press `V` and let the
    /// rest of the repeats through, like a normal held paste.
    PressV,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PasteState {
    /// No paste in progress.
    Idle,
    /// `Ctrl+V` is down and we swallowed it. Waiting for a digit or for `V` to come up.
    Pending,
    /// `V` was held into auto-repeat, so we gave up waiting and let it act normally.
    Passthrough,
    /// A shelf was pasted. `V` is still down; swallow it until it comes up.
    ShelfPasted,
}

/// Maps a digit key to its shelf: `1..=9` are shelves 1 to 9, and `0` is shelf 10.
pub fn shelf_for_digit(digit: u8) -> u8 {
    if digit == 0 {
        10
    } else {
        digit
    }
}

#[derive(Debug)]
pub struct Engine {
    left_ctrl: bool,
    right_ctrl: bool,
    left_alt: bool,
    right_alt: bool,
    /// `Ctrl+C` was pressed during the current Ctrl hold, so a digit saves to a shelf.
    copy_armed: bool,
    paste: PasteState,
    /// Digits whose key-down we swallowed, so we swallow the matching key-up too.
    swallowed_digits: [bool; 10],
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            left_ctrl: false,
            right_ctrl: false,
            left_alt: false,
            right_alt: false,
            copy_armed: false,
            paste: PasteState::Idle,
            swallowed_digits: [false; 10],
        }
    }

    fn ctrl(&self) -> bool {
        self.left_ctrl || self.right_ctrl
    }

    /// Ctrl without Alt. Ctrl+Alt is AltGr on many keyboard layouts, so we leave it alone.
    fn hotkey_modifier(&self) -> bool {
        self.ctrl() && !(self.left_alt || self.right_alt)
    }

    /// Handles one physical key event. `down` is true for key-down (including auto-repeat)
    /// and false for key-up.
    pub fn handle(&mut self, key: Key, down: bool) -> (Decision, Option<Command>) {
        match key {
            Key::Ctrl(side) => self.on_ctrl(side, down),
            Key::Alt(side) => {
                match side {
                    Side::Left => self.left_alt = down,
                    Side::Right => self.right_alt = down,
                }
                (Decision::Pass, None)
            }
            Key::Shift => (Decision::Pass, None),
            Key::C => self.on_c(down),
            Key::V => self.on_v(down),
            Key::Digit(d) => self.on_digit(d, down),
            Key::Other => self.on_other(down),
        }
    }

    fn on_ctrl(&mut self, side: Side, down: bool) -> (Decision, Option<Command>) {
        match side {
            Side::Left => self.left_ctrl = down,
            Side::Right => self.right_ctrl = down,
        }
        if down || self.ctrl() {
            return (Decision::Pass, None);
        }

        // Every Ctrl key is now up.
        self.copy_armed = false;
        match self.paste {
            PasteState::Pending => {
                // Ctrl came up while V was still held with no digit. Do the normal paste,
                // then release Ctrl ourselves so the app sees Ctrl+V in the right order.
                self.paste = PasteState::Idle;
                (Decision::Swallow, Some(Command::ReplayPasteThenReleaseCtrl(side)))
            }
            PasteState::ShelfPasted => {
                // V is still down but it no longer matters.
                self.paste = PasteState::Idle;
                (Decision::Pass, None)
            }
            PasteState::Passthrough | PasteState::Idle => (Decision::Pass, None),
        }
    }

    fn on_c(&mut self, down: bool) -> (Decision, Option<Command>) {
        if down && self.hotkey_modifier() {
            self.copy_armed = true;
            return (Decision::Pass, Some(Command::CopyStarted));
        }
        (Decision::Pass, None)
    }

    fn on_v(&mut self, down: bool) -> (Decision, Option<Command>) {
        if down {
            if !self.hotkey_modifier() {
                return (Decision::Pass, None);
            }
            // A paste in this Ctrl hold means a following digit is about pasting, not saving.
            self.copy_armed = false;
            match self.paste {
                PasteState::Idle => {
                    self.paste = PasteState::Pending;
                    (Decision::Swallow, None)
                }
                // A second key-down while pending is auto-repeat: the user is holding V
                // to paste over and over, so stop waiting and behave normally.
                PasteState::Pending => {
                    self.paste = PasteState::Passthrough;
                    (Decision::Swallow, Some(Command::PressV))
                }
                PasteState::Passthrough => (Decision::Pass, None),
                PasteState::ShelfPasted => (Decision::Swallow, None),
            }
        } else {
            match self.paste {
                PasteState::Pending => {
                    self.paste = PasteState::Idle;
                    (Decision::Swallow, Some(Command::ReplayPaste))
                }
                PasteState::ShelfPasted => {
                    self.paste = PasteState::Idle;
                    (Decision::Swallow, None)
                }
                PasteState::Passthrough => {
                    self.paste = PasteState::Idle;
                    (Decision::Pass, None)
                }
                PasteState::Idle => (Decision::Pass, None),
            }
        }
    }

    fn on_digit(&mut self, digit: u8, down: bool) -> (Decision, Option<Command>) {
        let index = usize::from(digit.min(9));
        if !down {
            if self.swallowed_digits[index] {
                self.swallowed_digits[index] = false;
                return (Decision::Swallow, None);
            }
            return (Decision::Pass, None);
        }

        // Auto-repeat of a digit we already acted on.
        if self.swallowed_digits[index] {
            return (Decision::Swallow, None);
        }
        if !self.hotkey_modifier() {
            return (Decision::Pass, None);
        }

        let shelf = shelf_for_digit(digit);
        match self.paste {
            PasteState::Pending | PasteState::ShelfPasted => {
                self.paste = PasteState::ShelfPasted;
                self.swallowed_digits[index] = true;
                (Decision::Swallow, Some(Command::PasteShelf(shelf)))
            }
            _ if self.copy_armed => {
                self.swallowed_digits[index] = true;
                (Decision::Swallow, Some(Command::SaveShelf(shelf)))
            }
            // Plain Ctrl+digit (like switching browser tabs) is left alone.
            _ => (Decision::Pass, None),
        }
    }

    fn on_other(&mut self, down: bool) -> (Decision, Option<Command>) {
        if !down {
            return (Decision::Pass, None);
        }
        // Any other shortcut in between (say Ctrl+C, Ctrl+A, 1) means the digit is no
        // longer about the copy.
        self.copy_armed = false;
        if self.paste == PasteState::Pending {
            // Another key while Ctrl+V is held: give up on a shelf and do the normal paste.
            self.paste = PasteState::Idle;
            return (Decision::Pass, Some(Command::ReplayPaste));
        }
        (Decision::Pass, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;
    use Decision::*;

    const LCTRL: Key = Key::Ctrl(Side::Left);

    fn press(e: &mut Engine, key: Key) -> (Decision, Option<Command>) {
        e.handle(key, true)
    }

    fn release(e: &mut Engine, key: Key) -> (Decision, Option<Command>) {
        e.handle(key, false)
    }

    #[test]
    fn copy_to_shelf() {
        let mut e = Engine::new();
        assert_eq!(press(&mut e, LCTRL), (Pass, None));
        assert_eq!(press(&mut e, Key::C), (Pass, Some(CopyStarted)));
        assert_eq!(release(&mut e, Key::C), (Pass, None));
        assert_eq!(press(&mut e, Key::Digit(1)), (Swallow, Some(SaveShelf(1))));
        assert_eq!(release(&mut e, Key::Digit(1)), (Swallow, None));
        assert_eq!(release(&mut e, LCTRL), (Pass, None));
    }

    #[test]
    fn copy_with_c_still_held() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::C);
        assert_eq!(press(&mut e, Key::Digit(4)), (Swallow, Some(SaveShelf(4))));
    }

    #[test]
    fn paste_from_shelf() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        assert_eq!(press(&mut e, Key::V), (Swallow, None));
        assert_eq!(press(&mut e, Key::Digit(2)), (Swallow, Some(PasteShelf(2))));
        assert_eq!(release(&mut e, Key::Digit(2)), (Swallow, None));
        assert_eq!(release(&mut e, Key::V), (Swallow, None));
        assert_eq!(release(&mut e, LCTRL), (Pass, None));
    }

    #[test]
    fn plain_paste_is_replayed_when_v_comes_up() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        assert_eq!(press(&mut e, Key::V), (Swallow, None));
        assert_eq!(release(&mut e, Key::V), (Swallow, Some(ReplayPaste)));
        assert_eq!(release(&mut e, LCTRL), (Pass, None));
    }

    #[test]
    fn plain_paste_when_ctrl_comes_up_first() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::V);
        assert_eq!(
            release(&mut e, LCTRL),
            (Swallow, Some(ReplayPasteThenReleaseCtrl(Side::Left)))
        );
        // V's own key-up afterwards is harmless and passes through.
        assert_eq!(release(&mut e, Key::V), (Pass, None));
    }

    #[test]
    fn holding_v_auto_repeats_like_a_normal_paste() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        assert_eq!(press(&mut e, Key::V), (Swallow, None));
        assert_eq!(press(&mut e, Key::V), (Swallow, Some(PressV)));
        assert_eq!(press(&mut e, Key::V), (Pass, None));
        assert_eq!(press(&mut e, Key::V), (Pass, None));
        assert_eq!(release(&mut e, Key::V), (Pass, None));
    }

    #[test]
    fn zero_is_shelf_ten() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::V);
        assert_eq!(press(&mut e, Key::Digit(0)), (Swallow, Some(PasteShelf(10))));
    }

    #[test]
    fn several_shelves_in_one_hold() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::V);
        assert_eq!(press(&mut e, Key::Digit(1)), (Swallow, Some(PasteShelf(1))));
        release(&mut e, Key::Digit(1));
        assert_eq!(press(&mut e, Key::Digit(2)), (Swallow, Some(PasteShelf(2))));
    }

    #[test]
    fn held_digit_does_not_repeat_the_action() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::V);
        assert_eq!(press(&mut e, Key::Digit(3)), (Swallow, Some(PasteShelf(3))));
        assert_eq!(press(&mut e, Key::Digit(3)), (Swallow, None));
    }

    #[test]
    fn ctrl_digit_alone_passes_through() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
        assert_eq!(release(&mut e, Key::Digit(1)), (Pass, None));
    }

    #[test]
    fn copy_does_not_carry_into_the_next_ctrl_hold() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::C);
        release(&mut e, Key::C);
        release(&mut e, LCTRL);
        press(&mut e, LCTRL);
        assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
    }

    #[test]
    fn another_shortcut_cancels_the_copy() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::C);
        release(&mut e, Key::C);
        press(&mut e, Key::Other); // e.g. Ctrl+A
        assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
    }

    #[test]
    fn another_key_during_pending_paste_does_a_normal_paste() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::V);
        assert_eq!(press(&mut e, Key::Other), (Pass, Some(ReplayPaste)));
        assert_eq!(release(&mut e, Key::V), (Pass, None));
    }

    #[test]
    fn ctrl_alt_is_left_alone() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::Alt(Side::Right));
        assert_eq!(press(&mut e, Key::V), (Pass, None));
        assert_eq!(press(&mut e, Key::C), (Pass, None));
        assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
    }

    #[test]
    fn without_ctrl_nothing_happens() {
        let mut e = Engine::new();
        assert_eq!(press(&mut e, Key::V), (Pass, None));
        assert_eq!(press(&mut e, Key::C), (Pass, None));
        assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
    }

    #[test]
    fn right_ctrl_works_and_is_released_on_replay() {
        let mut e = Engine::new();
        let rctrl = Key::Ctrl(Side::Right);
        press(&mut e, rctrl);
        press(&mut e, Key::V);
        assert_eq!(
            release(&mut e, rctrl),
            (Swallow, Some(ReplayPasteThenReleaseCtrl(Side::Right)))
        );
    }

    #[test]
    fn ctrl_shift_c_also_shelves() {
        // Terminals copy with Ctrl+Shift+C.
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::Shift);
        assert_eq!(press(&mut e, Key::C), (Pass, Some(CopyStarted)));
        assert_eq!(press(&mut e, Key::Digit(5)), (Swallow, Some(SaveShelf(5))));
    }

    #[test]
    fn paste_after_copy_in_same_hold_pastes() {
        let mut e = Engine::new();
        press(&mut e, LCTRL);
        press(&mut e, Key::C);
        release(&mut e, Key::C);
        press(&mut e, Key::V);
        assert_eq!(press(&mut e, Key::Digit(1)), (Swallow, Some(PasteShelf(1))));
    }
}
