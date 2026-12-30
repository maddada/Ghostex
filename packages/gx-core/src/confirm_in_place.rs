//! A menu row that asks "Are you sure?" in its own place instead of opening a dialog.
//!
//! CDXC:ContextMenus 2026-12-07 DECISION:
//! User: "same thing on the desktop app for the menus, like right-click menus. I want to have the confirmation appear right there so I can click. If I click twice very fast, it shouldn't register it. I need to click, wait a bit, and click again, so I don't click it randomly. Let's say a 200 ms wait between clicking twice." A row that needs confirming (a menu row's `confirm`) does nothing on its first press: the same row, in the same place, reads "Are you sure?" with its icon kept, and the menu stays open. A second press counts only when it comes at least `CONFIRM_IN_PLACE_MIN_GAP` after the first; a quicker one is ignored and the row stays armed. The row stands down after `CONFIRM_IN_PLACE_TIMEOUT`, when the menu closes, and when another row is pressed. This replaces the yes/cancel dialogs those rows opened (Close Group), and a menu Close of a busy agent or a coordinator with open threads asks only in its row too, as the phone's does (coordinator, 6 Dec, for the user's request; supersedes CDXC:Sessions 2026-11-02 for menu rows only: a tab's x, Cmd+W and the sidebar row's X still ask the dialog). A confirmation that asks more than yes or no (a worktree's uncommitted changes, a GBot's folder going to the Trash, Destroy Box) keeps its dialog and its row does not arm. Every desktop menu builder (the sidebar's JSON menus and `GpuiContextMenu`) asks this one rule. Since 2026-12-07 (user, Q746 "Yes, Never skips it too"; supersedes the 2026-12-06 version, under which every Close row armed whatever the setting): with Confirm before closing a session set to Never, a menu row that only closes sessions runs on its first press (sidebar_actions/close_confirm.rs `menu_row_asks_first`).
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/menus.rs (`activate_native_sidebar_menu_item`),
//! apps/desktop/src/app/context_menu.rs (`confirm_in_place`), and the phone's own confirm-in-place
//! buttons in apps/mobile/app (the same behaviour, built there).

use std::time::Duration;

/// What an armed row reads instead of its label.
pub const CONFIRM_IN_PLACE_LABEL: &str = "Are you sure?";

/// What the armed row of a menu's JSON reads: its own question (`confirmLabel`, a Delete that also
/// stops work) or `CONFIRM_IN_PLACE_LABEL`.
pub fn question(row: &serde_json::Value) -> &str {
    row["confirmLabel"]
        .as_str()
        .unwrap_or(CONFIRM_IN_PLACE_LABEL)
}

/// The shortest wait between the first press and the one that runs the row.
pub const CONFIRM_IN_PLACE_MIN_GAP: Duration = Duration::from_millis(200);

/// How long an armed row waits for its second press.
pub const CONFIRM_IN_PLACE_TIMEOUT: Duration = Duration::from_secs(4);

/// The key a menu sets to true on a row's command once the row was confirmed in place, so the
/// command's own question (a busy close's dialog) does not ask again.
pub const CONFIRMED_IN_PLACE: &str = "confirmedInPlace";

/// What a press on a row that confirms in place does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmPress {
    /// The first press: the row arms and reads `CONFIRM_IN_PLACE_LABEL`.
    Arm,
    /// A second press too soon after the first: nothing happens and the row stays armed.
    Ignore,
    /// The second press: the row runs.
    Run,
}

/// The press on a row, given how long ago this same row was armed (`None` when it is not armed,
/// or another row is).
pub fn confirm_press(since_armed: Option<Duration>) -> ConfirmPress {
    match since_armed {
        None => ConfirmPress::Arm,
        Some(elapsed) if elapsed >= CONFIRM_IN_PLACE_TIMEOUT => ConfirmPress::Arm,
        Some(elapsed) if elapsed < CONFIRM_IN_PLACE_MIN_GAP => ConfirmPress::Ignore,
        Some(_) => ConfirmPress::Run,
    }
}
