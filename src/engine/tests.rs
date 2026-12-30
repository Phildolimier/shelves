//! Unit tests for the engine. Each one replays a sequence of key presses and checks what the
//! engine decides.

use super::*;
use Command::*;

const LCTRL: Key = Key::Ctrl(Side::Left);

fn press(e: &mut Engine, key: Key) -> Outcome {
    e.handle(key, true)
}

fn release(e: &mut Engine, key: Key) -> Outcome {
    e.handle(key, false)
}

#[test]
fn copy_to_shelf() {
    let mut e = Engine::default();
    assert_eq!(press(&mut e, LCTRL), (Pass, None));
    assert_eq!(press(&mut e, Key::C), (Pass, Some(CopyStarted)));
    assert_eq!(release(&mut e, Key::C), (Pass, None));
    assert_eq!(press(&mut e, Key::Digit(1)), (Swallow, Some(SaveShelf(1))));
    assert_eq!(release(&mut e, Key::Digit(1)), (Swallow, None));
    assert_eq!(release(&mut e, LCTRL), (Pass, None));
}

#[test]
fn copy_with_c_still_held() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::C);
    assert_eq!(press(&mut e, Key::Digit(4)), (Swallow, Some(SaveShelf(4))));
}

#[test]
fn paste_from_shelf() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    assert_eq!(press(&mut e, Key::V), (Swallow, None));
    assert_eq!(press(&mut e, Key::Digit(2)), (Swallow, Some(PasteShelf(2))));
    assert_eq!(release(&mut e, Key::Digit(2)), (Swallow, None));
    assert_eq!(release(&mut e, Key::V), (Swallow, None));
    assert_eq!(release(&mut e, LCTRL), (Pass, None));
}

#[test]
fn plain_paste_is_replayed_when_v_comes_up() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    assert_eq!(press(&mut e, Key::V), (Swallow, None));
    assert_eq!(release(&mut e, Key::V), (Swallow, Some(ReplayPaste)));
    assert_eq!(release(&mut e, LCTRL), (Pass, None));
}

#[test]
fn plain_paste_when_ctrl_comes_up_first() {
    let mut e = Engine::default();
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
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    assert_eq!(press(&mut e, Key::V), (Swallow, None));
    assert_eq!(press(&mut e, Key::V), (Swallow, Some(PressV)));
    assert_eq!(press(&mut e, Key::V), (Pass, None));
    assert_eq!(press(&mut e, Key::V), (Pass, None));
    assert_eq!(release(&mut e, Key::V), (Pass, None));
}

#[test]
fn zero_is_shelf_ten() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::V);
    assert_eq!(
        press(&mut e, Key::Digit(0)),
        (Swallow, Some(PasteShelf(10)))
    );
}

#[test]
fn several_shelves_in_one_hold() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::V);
    assert_eq!(press(&mut e, Key::Digit(1)), (Swallow, Some(PasteShelf(1))));
    release(&mut e, Key::Digit(1));
    assert_eq!(press(&mut e, Key::Digit(2)), (Swallow, Some(PasteShelf(2))));
}

#[test]
fn held_digit_does_not_repeat_the_action() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::V);
    assert_eq!(press(&mut e, Key::Digit(3)), (Swallow, Some(PasteShelf(3))));
    assert_eq!(press(&mut e, Key::Digit(3)), (Swallow, None));
}

#[test]
fn ctrl_digit_alone_passes_through() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
    assert_eq!(release(&mut e, Key::Digit(1)), (Pass, None));
}

#[test]
fn copy_does_not_carry_into_the_next_ctrl_hold() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::C);
    release(&mut e, Key::C);
    release(&mut e, LCTRL);
    press(&mut e, LCTRL);
    assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
}

#[test]
fn another_shortcut_cancels_the_copy() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::C);
    release(&mut e, Key::C);
    press(&mut e, Key::Other); // e.g. Ctrl+A
    assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
}

#[test]
fn another_key_during_pending_paste_does_a_normal_paste() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::V);
    assert_eq!(press(&mut e, Key::Other), (Pass, Some(ReplayPaste)));
    assert_eq!(release(&mut e, Key::V), (Pass, None));
}

#[test]
fn ctrl_alt_is_left_alone() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::Alt(Side::Right));
    assert_eq!(press(&mut e, Key::V), (Pass, None));
    assert_eq!(press(&mut e, Key::C), (Pass, None));
    assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
}

#[test]
fn without_ctrl_nothing_happens() {
    let mut e = Engine::default();
    assert_eq!(press(&mut e, Key::V), (Pass, None));
    assert_eq!(press(&mut e, Key::C), (Pass, None));
    assert_eq!(press(&mut e, Key::Digit(1)), (Pass, None));
}

#[test]
fn right_ctrl_works_and_is_released_on_replay() {
    let mut e = Engine::default();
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
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::Shift);
    assert_eq!(press(&mut e, Key::C), (Pass, Some(CopyStarted)));
    assert_eq!(press(&mut e, Key::Digit(5)), (Swallow, Some(SaveShelf(5))));
}

#[test]
fn paste_after_copy_in_same_hold_pastes() {
    let mut e = Engine::default();
    press(&mut e, LCTRL);
    press(&mut e, Key::C);
    release(&mut e, Key::C);
    press(&mut e, Key::V);
    assert_eq!(press(&mut e, Key::Digit(1)), (Swallow, Some(PasteShelf(1))));
}

#[test]
fn missed_alt_release_does_not_disable_the_hotkeys() {
    let mut e = Engine::default();
    // Ctrl+Alt+Del: we see the presses, but Windows hides the releases.
    press(&mut e, Key::Ctrl(Side::Left));
    press(&mut e, Key::Alt(Side::Left));
    e.drop_missed_releases(|_| false);

    press(&mut e, Key::Ctrl(Side::Left));
    assert_eq!(
        press(&mut e, Key::C),
        (Decision::Pass, Some(Command::CopyStarted))
    );
    assert_eq!(
        press(&mut e, Key::Digit(1)),
        (Decision::Swallow, Some(Command::SaveShelf(1)))
    );
}

#[test]
fn missed_ctrl_release_drops_the_pending_paste() {
    let mut e = Engine::default();
    press(&mut e, Key::Ctrl(Side::Left));
    press(&mut e, Key::V);
    e.drop_missed_releases(|_| false);

    assert_eq!(press(&mut e, Key::Digit(1)), (Decision::Pass, None));
    assert_eq!(press(&mut e, Key::V), (Decision::Pass, None));
}

#[test]
fn keys_still_held_are_kept() {
    let mut e = Engine::default();
    press(&mut e, Key::Ctrl(Side::Left));
    press(&mut e, Key::V);
    e.drop_missed_releases(|key| key == Key::Ctrl(Side::Left));

    assert_eq!(
        press(&mut e, Key::Digit(1)),
        (Decision::Swallow, Some(Command::PasteShelf(1)))
    );
}
