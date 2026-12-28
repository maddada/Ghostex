//! Keyboard zoom for the chat: Cmd+= / Cmd+- / Cmd+0 (Ctrl on Windows and Linux).
//!
//! GPUI chat paints everything at `ChatAppearance::scale`, the size Interface scale gives the chat
//! (Settings > Appearance > Interface scale): Scale, or with Scale areas separately on, the saved
//! `sessionChatZoomPercent`. The chords step whichever of the two applies, so every open chat on
//! the computer, and every window drawn from one (the maximized composer, the pickers, the image
//! viewer), changes size together.

use super::state::NativeChatView;
use gpui::{App, Context, Task, Window};
use std::cell::Cell;
use std::time::Duration;

/// CDXC:SessionChat 2026-10-15 DECISION:
/// User: "let's please make the size of the chats all the same (so when i zoom in 1 chat it zoomes all of them not individual one)". The zoom chords step the saved `sessionChatZoomPercent` instead of a per-pane override, so every open chat follows at once and Settings > Chat shows the new value. Cmd+0 sets 100%. Supersedes the 2026-09-19 per-pane temporary override (the `keyboardZoomPercent` snapshot key).
///
/// CDXC:SessionChat 2026-09-19 WHY:
/// The rungs are Chromium's preset zoom factors kept inside the 70% to 200% range Settings offers,
/// so the same number of presses lands on the same percentage as the React chat did on web and mobile, and
/// every rung of the old ladder is still one.
/// SEE-ALSO: packages/settings-catalog/src/data/limits.rs owns the range and step; packages/settings-catalog/src/data/defaults.rs the default. The Files text zoom (native_docs/text_zoom.rs) steps the same rungs.
///
/// CDXC:Zoom 2026-11-10 DECISION:
/// User (desktop app): "when we scale we're scaling too big of step (with cmd + = or - i mean). please half the steps". Every gap of the ladder is halved by one extra rung in the middle, so a press around 100% moves 5% (it moved 10%) and the larger gaps above and below move 12.5% or 7.5% instead of 25% or 15%. The rungs are table values, not a running sum, so any number of presses lands on exactly 100% and on the same rung as before; 70%, 200% and Cmd+0 are unchanged, and a saved value off the ladder (an older scale, a Settings slider) still steps to the next rung that way.
const ZOOM_PERCENT_RUNGS: [f32; 19] = [
    70.0, 72.5, 75.0, 77.5, 80.0, 85.0, 90.0, 95.0, 100.0, 105.0, 110.0, 117.5, 125.0, 137.5,
    150.0, 162.5, 175.0, 187.5, 200.0,
];

/// Matches the Settings sliders' debounce (`NUMERIC_SETTINGS_DEBOUNCE`): a held chord shows
/// every rung at once and saves once, after the keys go quiet.
const ZOOM_SAVE_DEBOUNCE: Duration = Duration::from_millis(180);

const RESET_ZOOM_PERCENT: f32 = 100.0;

thread_local! {
    /// The zoom the chords asked for that the debounced save has not written yet; every chat
    /// paints at it meanwhile, so the next press steps from what is on screen.
    static PENDING_ZOOM_PERCENT: Cell<Option<f32>> = const { Cell::new(None) };
}

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(super) struct ChatZoomIn;

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(super) struct ChatZoomOut;

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = ghostex_gpui, no_json)]
pub(super) struct ChatZoomReset;

#[derive(Clone, Copy)]
pub(crate) enum ZoomStep {
    In,
    Out,
    Reset,
}

impl ZoomStep {
    /// The step's name in the chat host's `stepInterfaceScale` message.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
            Self::Reset => "reset",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "in" => Some(Self::In),
            "out" => Some(Self::Out),
            "reset" => Some(Self::Reset),
            _ => None,
        }
    }
}

/// Paints every chat at `percent` until the Interface scale chords' debounced save lands
/// (`app/interface_scale_zoom.rs`), the way a chat's own chord does.
#[allow(dead_code)] // The GPUI web build compiles this file without the desktop's chord host.
pub(crate) fn set_pending_chat_zoom_percent(percent: Option<f32>) {
    PENDING_ZOOM_PERCENT.with(|pending| pending.set(percent));
}

/// The zoom one chord lands on from `current`: the next rung up or down, or 100% for a reset.
/// With no rung left in that direction the zoom stays where it is, clamped by the range.
pub(crate) fn step_zoom_percent(current: f32, step: ZoomStep) -> f32 {
    match step {
        ZoomStep::Reset => RESET_ZOOM_PERCENT,
        ZoomStep::In => ZOOM_PERCENT_RUNGS
            .iter()
            .copied()
            .find(|rung| *rung > current + 0.01)
            .unwrap_or(current),
        ZoomStep::Out => ZOOM_PERCENT_RUNGS
            .iter()
            .rev()
            .copied()
            .find(|rung| *rung < current - 0.01)
            .unwrap_or(current),
    }
}

/// The one debounced save, whichever chat's chord started it; a later press replaces it.
struct ChatZoomSave(#[allow(dead_code)] Task<()>);
impl gpui::Global for ChatZoomSave {}

struct ChatZoomRegistered;
impl gpui::Global for ChatZoomRegistered {}

/// The chords are bound in the pane's context and in the focused field's, the way transcript
/// search claims Cmd+F: a binding on `NativeChat` alone loses by depth to the input while the
/// composer has focus. The shell's own zoom chords for the focused terminal or CEF pane stay bound
/// at the window root, where this deeper binding wins while the chat pane holds the keyboard and
/// every other surface keeps its own zoom.
pub(super) fn register(cx: &mut App) {
    if cx.has_global::<ChatZoomRegistered>() {
        return;
    }
    cx.set_global(ChatZoomRegistered);
    let mut bindings = Vec::new();
    for context in ["NativeChat", "NativeChat > Input"] {
        let chord = super::keyboard::primary_chord;
        bindings.push(crate::app::hotkeys::gpui_runtime_key_binding(
            &chord("="),
            ChatZoomIn,
            Some(context),
            cx,
        ));
        bindings.push(crate::app::hotkeys::gpui_runtime_key_binding(
            &chord("+"),
            ChatZoomIn,
            Some(context),
            cx,
        ));
        bindings.push(crate::app::hotkeys::gpui_runtime_key_binding(
            &chord("-"),
            ChatZoomOut,
            Some(context),
            cx,
        ));
        bindings.push(crate::app::hotkeys::gpui_runtime_key_binding(
            &chord("0"),
            ChatZoomReset,
            Some(context),
            cx,
        ));
    }
    cx.bind_keys(bindings);
}

/// The chat zoom every chat paints at: a chord's value still waiting to be saved, else the one
/// Interface scale gives the chat (the saved `sessionChatZoomPercent` when areas scale
/// separately, else Scale).
pub(super) fn chat_zoom_percent(settings: &serde_json::Map<String, serde_json::Value>) -> f32 {
    PENDING_ZOOM_PERCENT.with(Cell::get).unwrap_or_else(|| {
        ghostex_settings_catalog::interface_scale::scaled_area_value(
            settings,
            "sessionChatZoomPercent",
        )
        .unwrap_or(100.0) as f32
    })
}

/// The scale every chat paints at (`ChatAppearance::scale`), for what is drawn outside one at the
/// chat's text size: the full page Inbox (native_inbox/parts.rs).
pub(crate) fn chat_scale() -> f32 {
    super::chat_text_look::zoom_scale(current_chat_zoom_percent())
}

fn current_chat_zoom_percent() -> f32 {
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    chat_zoom_percent(snapshot.object())
}

impl NativeChatView {
    pub(super) fn chat_zoom_in_action(
        &mut self,
        _: &ChatZoomIn,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_chat_zoom(ZoomStep::In, cx);
    }

    pub(super) fn chat_zoom_out_action(
        &mut self,
        _: &ChatZoomOut,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_chat_zoom(ZoomStep::Out, cx);
    }

    pub(super) fn chat_zoom_reset_action(
        &mut self,
        _: &ChatZoomReset,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_chat_zoom(ZoomStep::Reset, cx);
    }

    /// Drops the transcript's cached row heights when the chat zoom changed since this view last
    /// drew, from a chord in any chat or from Settings: `ListState` keeps a measured height per
    /// row and only re-measures them when the list's width changes, which a zoom does not. A
    /// parked view catches up the next time it draws.
    pub(super) fn sync_chat_zoom(&mut self) {
        let app_zoom = crate::app::app_zoom::app_zoom();
        if self.drawn_app_zoom != app_zoom {
            self.drawn_app_zoom = app_zoom;
            self.frosted_overlays.forget_places();
        }
        let percent = current_chat_zoom_percent();
        if self.drawn_zoom_percent == Some(percent) {
            return;
        }
        let first_draw = self.drawn_zoom_percent.is_none();
        self.drawn_zoom_percent = Some(percent);
        if !first_draw {
            let rows = self.list.item_count();
            self.splice_transcript(0, rows, rows);
        }
    }

    fn step_chat_zoom(&mut self, step: ZoomStep, cx: &mut Context<Self>) {
        cx.stop_propagation();
        // Interface scale with areas together (CDXC:Settings 2026-11-05 in the settings catalog):
        // the chord steps Scale, so the sidebar, Files and the terminal follow the chat.
        let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
        if !ghostex_settings_catalog::interface_scale::scale_areas_separately(snapshot.object()) {
            self.host(
                "stepInterfaceScale",
                serde_json::json!({ "step": step.as_str() }),
                cx,
            );
            return;
        }
        let current = current_chat_zoom_percent();
        let next = step_zoom_percent(current, step);
        if next == current {
            return;
        }
        PENDING_ZOOM_PERCENT.with(|pending| pending.set(Some(next)));
        // Every chat window redraws at the new size now; each view re-measures its rows in
        // `sync_chat_zoom` as it draws.
        cx.refresh_windows();
        let save = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ZOOM_SAVE_DEBOUNCE).await;
            cx.update(|cx| {
                // Saved through the host's Settings patch, which updates the shared settings
                // snapshot in the same effect cycle, so no frame paints the old value between.
                if let Some(percent) = PENDING_ZOOM_PERCENT.with(Cell::take) {
                    let _ = this.update(cx, |this, cx| {
                        this.host(
                            "setChatZoomPercent",
                            serde_json::json!({ "percent": percent }),
                            cx,
                        );
                    });
                }
                cx.refresh_windows();
            });
        });
        cx.set_global(ChatZoomSave(save));
    }
}

#[cfg(test)]
mod tests {
    use super::{ZoomStep, step_zoom_percent};

    #[test]
    fn zoom_steps_through_the_rungs_and_resets_to_100() {
        assert_eq!(step_zoom_percent(100.0, ZoomStep::In), 105.0);
        assert_eq!(step_zoom_percent(110.0, ZoomStep::In), 117.5);
        assert_eq!(step_zoom_percent(100.0, ZoomStep::Out), 95.0);
        assert_eq!(step_zoom_percent(90.0, ZoomStep::Out), 85.0);
        assert_eq!(step_zoom_percent(175.0, ZoomStep::Reset), 100.0);
        assert_eq!(step_zoom_percent(70.0, ZoomStep::Reset), 100.0);
    }

    #[test]
    fn zoom_between_rungs_lands_on_the_next_one() {
        // A Settings slider value off the ladder steps to the nearest rung that way.
        assert_eq!(step_zoom_percent(107.0, ZoomStep::In), 110.0);
        assert_eq!(step_zoom_percent(107.0, ZoomStep::Out), 105.0);
        assert_eq!(step_zoom_percent(135.0, ZoomStep::In), 137.5);
        assert_eq!(step_zoom_percent(135.0, ZoomStep::Out), 125.0);
    }

    #[test]
    fn zoom_stays_inside_70_to_200() {
        assert_eq!(step_zoom_percent(200.0, ZoomStep::In), 200.0);
        assert_eq!(step_zoom_percent(70.0, ZoomStep::Out), 70.0);
        let mut percent = 100.0;
        for _ in 0..20 {
            percent = step_zoom_percent(percent, ZoomStep::In);
        }
        assert_eq!(percent, 200.0);
        for _ in 0..20 {
            percent = step_zoom_percent(percent, ZoomStep::Out);
        }
        assert_eq!(percent, 70.0);
    }
}
