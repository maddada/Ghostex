//! **Always keep this computer awake** and **Keep the screen from locking** (Settings > Power &
//! Sleep): two switches that hold for as long as Ghostex runs, on every desktop platform, beside
//! the Keep Awake periods of `keep_awake_core.rs`, which come and go and are macOS only.
//!
//! CDXC:KeepAwake 2026-12-19 DECISION:
//! User: "add an option that's enabled by default that the app always stays awake (even if no running session) and also one where we keep lock screen unlocked on macos/windows/linux". Always is on for everyone. While it is on, the holds that start by themselves (Keep awake for working sessions, a waiting Delayed Send) have nothing left to add and stay away, except for somebody who turned on Prevent lid-close sleep: those holds are what keeps a closed laptop awake, and Always never does. Don't Keep Awake in the sidebar's menu lets go of both switches until Ghostex starts again or one of them is changed, and Turn off automatically (low battery, Low Power Mode) pauses both until the battery is fine again.
//! SEE-ALSO: packages/power-hold (how each operating system is asked).

use std::sync::{Mutex, OnceLock, PoisonError};

use ghostex_power_hold::{Hold, PowerHold};

use crate::shared_settings::SharedKeepAwakeTitlebarSettings;
use crate::support_logs::{GpuiSupportLog, append_always};

/// One per process: the windows share it, and it ends with the app.
static STATE: Mutex<State> = Mutex::new(State {
    always: false,
    screen: false,
    let_go: false,
    power_rule: false,
    held: Hold::Nothing,
});

struct State {
    always: bool,
    screen: bool,
    /// Don't Keep Awake was picked.
    let_go: bool,
    /// The battery is below the chosen level, or Low Power Mode is on with its rule.
    power_rule: bool,
    held: Hold,
}

impl State {
    fn hold(&self) -> Hold {
        match (self.always, self.screen) {
            _ if self.let_go || self.power_rule => Hold::Nothing,
            (_, true) => Hold::AwakeAndScreen,
            (true, false) => Hold::Awake,
            (false, false) => Hold::Nothing,
        }
    }
}

/// Changes the state and asks for what it now says. Called often, so it only speaks up on a change.
fn update(change: impl FnOnce(&mut State)) {
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    change(&mut state);
    let hold = state.hold();
    if hold != state.held
        && let Some(power) = power_hold()
    {
        power.set(hold);
        state.held = hold;
    }
}

pub(crate) fn apply_settings(settings: SharedKeepAwakeTitlebarSettings) {
    update(|state| {
        if (state.always, state.screen) != (settings.always, settings.screen_unlocked) {
            state.always = settings.always;
            state.screen = settings.screen_unlocked;
            state.let_go = false;
        }
        if !settings.follows_power_rules() {
            state.power_rule = false;
        }
    });
}

/// Don't Keep Awake (`true`), or a period started from the same menu (`false`).
pub(crate) fn let_go(let_go: bool) {
    update(|state| state.let_go = let_go);
}

pub(crate) fn set_power_rule(applies: bool) {
    update(|state| state.power_rule = applies);
}

/// Whether the computer is kept awake by one of the two switches right now.
pub(crate) fn holding() -> bool {
    STATE.lock().unwrap_or_else(PoisonError::into_inner).held != Hold::Nothing
}

/// Whether the holds that start by themselves have nothing to add: a switch holds already, or
/// Turn off automatically paused it, and then no other hold may take its place.
pub(crate) fn stands_in_for_automatic_holds() -> bool {
    let state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    state.held != Hold::Nothing || (state.power_rule && (state.always || state.screen))
}

fn power_hold() -> Option<&'static PowerHold> {
    static POWER: OnceLock<Option<PowerHold>> = OnceLock::new();
    POWER
        .get_or_init(|| {
            // A test copy never keeps the computer of whoever runs it awake.
            if ghostex_owner_keys::opted_in_to_file_store() {
                return None;
            }
            #[cfg(target_os = "linux")]
            let wayland_display = crate::linux_inherited_wayland_display().map(str::to_string);
            #[cfg(not(target_os = "linux"))]
            let wayland_display = None;
            PowerHold::new(wayland_display, |problem| {
                append_always(
                    GpuiSupportLog::HostLifecycle,
                    "gpui.keepAwake.refused",
                    serde_json::json!({ "problem": problem }),
                );
            })
            .ok()
        })
        .as_ref()
}
