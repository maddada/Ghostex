//! Turning Hey Ghostex on and off with one click: its button on the rail, the pill's × and Undo.
//!
//! CDXC:HeyGhostex 2026-12-27 DECISION: User, with the pill's ×, which turns Hey Ghostex off: "also we need to be able to enable it easily from the rail please"; they picked "Always in the rail" (Q3114): the microphone is lit while it listens, and dim with a line through it while it is off or paused. For whoever has set Hey Ghostex up it is one of the icons that stay in view; for everyone else it is behind the rail's arrow.
//! SEE-ALSO: packages/gx-core/src/sidebar_rail.rs (`heyGhostex`), apps/desktop/src/app/sidebar_rail/.

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::Context;
use serde_json::{Value, json};

use super::setup::SETTING;
use crate::GhostexGpuiApp;
use crate::app::ghostex_capture::platform;
use crate::app::helpers::ghostex_state_root;
use crate::app::sidebar_rail::{sidebar_rail_kept, sidebar_rail_layout_now};
use crate::shared_settings;

pub(crate) const RAIL_KEY: &str = "heyGhostex";
/// The type of the commands in its menu.
pub(crate) const COMMAND: &str = "heyGhostex";

/// What Hey Ghostex does now, for the rail of every window: only the one that leads runs it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Now {
    Off,
    Listens,
    Paused,
    /// It is on, and the microphone doesn't work.
    Deaf,
}

static NOW: AtomicU8 = AtomicU8::new(Now::Off as u8);

pub(crate) fn now() -> Now {
    match NOW.load(Ordering::Relaxed) {
        1 => Now::Listens,
        2 => Now::Paused,
        3 => Now::Deaf,
        _ => Now::Off,
    }
}

impl Now {
    /// The button's name.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Off => "Hey Ghostex: off",
            Self::Listens => "Hey Ghostex: on",
            Self::Paused => "Hey Ghostex: paused",
            Self::Deaf => "Hey Ghostex: the microphone doesn't work",
        }
    }
}

pub(crate) fn supported() -> bool {
    platform::supported()
}

/// Whether the user sees the button without opening the rail's arrow.
pub(super) fn in_view() -> bool {
    let layout = sidebar_rail_layout_now();
    layout.contains(RAIL_KEY)
        && sidebar_rail_kept(&layout).contains(RAIL_KEY)
        && !crate::app::sidebar_rail::rail_item_off(RAIL_KEY)
}

fn row(label: &str, icon: &str, op: &str) -> Value {
    json!({
        "label": label,
        "icon": icon,
        "command": { "type": COMMAND, "op": op },
        "checked": false,
        "disabled": false,
    })
}

/// The first rows of the button's right-click menu.
pub(crate) fn menu_rows() -> Vec<Value> {
    let mut rows = Vec::new();
    match now() {
        Now::Off => rows.push(row("Turn on", "microphone", "toggle")),
        now => {
            rows.push(row("Turn off", "microphone-off", "toggle"));
            rows.push(if now == Now::Paused {
                row("Listen again", "player-play", "pause")
            } else {
                row("Pause", "player-pause", "pause")
            });
        }
    }
    rows.push(row("Hey Ghostex settings", "settings", "settings"));
    rows.push(json!({ "separator": true }));
    rows
}

impl GhostexGpuiApp {
    /// Tells the rails what Hey Ghostex does now.
    pub(super) fn tell_rails_about_hey_ghostex(&self, cx: &mut Context<Self>) {
        let hey = &self.hey_ghostex;
        let now = if !hey.on {
            Now::Off
        } else if hey.saved.paused {
            Now::Paused
        } else if hey.deaf {
            Now::Deaf
        } else {
            Now::Listens
        };
        if NOW.swap(now as u8, Ordering::Relaxed) != now as u8 {
            cx.defer(|cx| cx.refresh_windows());
        }
    }

    /// A click on the rail's button.
    pub(crate) fn toggle_hey_ghostex_from_rail(&mut self, cx: &mut Context<Self>) {
        if self.forward_to_lead_window(cx, |app, _window, cx| app.toggle_hey_ghostex_from_rail(cx))
        {
            return;
        }
        if !self.hey_ghostex.on {
            self.open_hey_ghostex_setup(false, cx);
        } else if self.hey_ghostex.saved.paused {
            self.toggle_hey_ghostex_pause(cx);
        } else {
            self.turn_off_hey_ghostex(cx);
        }
    }

    /// A row of the button's menu. False when `command` is another one.
    pub(crate) fn run_hey_ghostex_command(
        &mut self,
        command: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        if command["type"] != COMMAND {
            return false;
        }
        match command["op"].as_str() {
            Some("settings") => self.open_gpui_settings_tab("dictation", None, cx),
            Some(op) => {
                let pause = op == "pause";
                let act = move |app: &mut Self, cx: &mut Context<Self>| {
                    if pause {
                        app.toggle_hey_ghostex_pause(cx);
                    } else if app.hey_ghostex.on {
                        app.turn_off_hey_ghostex(cx);
                    } else {
                        app.open_hey_ghostex_setup(false, cx);
                    }
                };
                if !self.forward_to_lead_window(cx, move |app, _window, cx| act(app, cx)) {
                    act(self, cx);
                }
            }
            None => {}
        }
        true
    }

    pub(super) fn turn_off_hey_ghostex(&mut self, cx: &mut Context<Self>) {
        if !self.hey_ghostex.on {
            return;
        }
        // Before the setting: the pill stays for it.
        self.note_hey_ghostex_off(cx);
        self.set_hey_ghostex(json!({ SETTING: false }), cx);
    }

    /// Undo on the pill.
    pub(super) fn undo_hey_ghostex_off(&mut self, cx: &mut Context<Self>) {
        self.end_paused_hey_ghostex();
        self.set_hey_ghostex(json!({ SETTING: true }), cx);
    }

    /// Turned on again, it listens: a pause from before is over.
    pub(super) fn end_paused_hey_ghostex(&mut self) {
        if std::mem::replace(&mut self.hey_ghostex.saved.paused, false) {
            self.hey_ghostex.saved.save();
        }
    }

    pub(super) fn set_hey_ghostex(&mut self, patch: Value, cx: &mut Context<Self>) {
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({ "patch": patch, "source": "heyGhostex", "type": "updateSettingsPatch" }),
            cx,
        );
    }

    /// Whoever has set Hey Ghostex up sees its button without opening the rail's arrow. Once: a
    /// button that is tucked away or unpinned later stays so.
    pub(super) fn keep_hey_ghostex_in_rail_once(&mut self, cx: &mut Context<Self>) {
        let marker = ghostex_state_root().join("sidebar-rail-hey-ghostex-kept");
        if self.hey_ghostex.saved.threshold.is_none() || marker.exists() {
            return;
        }
        let layout = sidebar_rail_layout_now();
        let kept = sidebar_rail_kept(&layout);
        if layout.contains(RAIL_KEY) && !kept.contains(RAIL_KEY) {
            self.save_sidebar_rail(
                &layout.moved_beside_arrow(RAIL_KEY, &kept, true),
                &kept.with(RAIL_KEY, true),
                cx,
            );
        }
        if let Err(error) = std::fs::write(&marker, "kept\n") {
            log::warn!("Hey Ghostex: could not note that its button is in the rail: {error}");
        }
    }
}

/// The settings as the rail's button needs them on: the shortcut comes with the first time only.
pub(super) fn turned_on(first: bool, shortcut: &str) -> Value {
    let settings = shared_settings::shared_sidebar_settings_snapshot();
    let mut patch = json!({ SETTING: true });
    if first || !settings.object().contains_key(shortcut) {
        patch[shortcut] = Value::Bool(true);
    }
    patch
}
