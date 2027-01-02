//! The zoom chords (Cmd+= / Cmd+- / Cmd+0, Ctrl on Windows and Linux) while Interface scale keeps
//! the areas together: they step Scale (`interfaceScalePercent`), so the sidebar, every chat, Files
//! and the terminal font change size at once (CDXC:Settings 2026-11-05 in the settings catalog's
//! `interface_scale.rs`). With Scale areas separately on, each area's own chord handler runs
//! instead, as before.

use gpui::{App, Context, Task};
use std::cell::Cell;

use crate::GhostexGpuiApp;
use crate::app::actions::{ResetFocusedSurfaceZoom, ZoomInFocusedSurface, ZoomOutFocusedSurface};
use crate::app::native_chat::zoom::{ZoomStep, step_zoom_percent};
use ghostex_settings_catalog::interface_scale::{
    INTERFACE_SCALE_SETTING, app_zoom_percent, interface_scale_percent, scale_areas_separately,
};

/// Matches the chat's and Files' zoom saves: a held chord shows every rung at once and saves
/// once, after the keys go quiet.
const ZOOM_SAVE_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(180);

thread_local! {
    /// The Scale the chords asked for that the debounced save has not written yet, so the next
    /// press steps from what is on screen.
    static PENDING_INTERFACE_SCALE_PERCENT: Cell<Option<f32>> = const { Cell::new(None) };
}

/// The one debounced save; a later press replaces it.
struct InterfaceScaleSave(#[allow(dead_code)] Task<()>);
impl gpui::Global for InterfaceScaleSave {}

/// Draws the whole app at Scale: a chord's value still waiting to be saved, else the saved one.
/// Call it wherever the settings were read anew.
pub(crate) fn sync_app_zoom(cx: &mut App) {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let percent = PENDING_INTERFACE_SCALE_PERCENT
        .with(Cell::get)
        .unwrap_or(app_zoom_percent(settings.object()) as f32);
    let zoom = percent / 100.0;
    let by = zoom / cx.zoom();
    crate::app::app_zoom::set(zoom);
    cx.set_zoom(zoom);
    if by != 1.0 {
        // The app may be the one asking.
        cx.defer(move |cx| {
            for app in crate::app::workspace_windows::workspace_window_apps() {
                app.update(cx, |app, cx| {
                    app.zoom_ghostex_capture(by, cx);
                    app.zoom_hey_ghostex(by, cx);
                    app.native_docs_forget_window_places();
                });
            }
        });
    }
}

/// The chords in a window with no zoom of its own (Settings, a dialog, Search): what has the focus
/// is asked first, and only what it lets through comes here.
pub(crate) fn answer_zoom_keys_everywhere(cx: &mut App) {
    fn step(step: ZoomStep, cx: &mut App) {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        if scale_areas_separately(settings.object()) {
            // The key's next binding is the focused area's own zoom, such as a chat's.
            cx.propagate();
            return;
        }
        // The press is still being handled, perhaps by the app itself.
        cx.defer(move |cx| {
            if let Some(app) = crate::app::pending_actions::first_app(cx) {
                app.update(cx, |app, cx| app.step_interface_scale(step, cx));
            }
        });
    }
    cx.on_action(|_: &ZoomInFocusedSurface, cx| step(ZoomStep::In, cx));
    cx.on_action(|_: &ZoomOutFocusedSurface, cx| step(ZoomStep::Out, cx));
    cx.on_action(|_: &ResetFocusedSurfaceZoom, cx| step(ZoomStep::Reset, cx));
}

impl GhostexGpuiApp {
    /// Steps Scale by one rung (the chat zoom's), or sets 100% for a reset; false when the areas
    /// scale separately, so the chord goes on to the focused area's own zoom.
    pub(crate) fn step_interface_scale(&mut self, step: ZoomStep, cx: &mut Context<Self>) -> bool {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        if scale_areas_separately(settings.object()) {
            return false;
        }
        if self.ghostex_capture.capturing || self.hey_ghostex_covers_screens() {
            // What is on the screen is a picture of it, which has to stay the size it has.
            return true;
        }
        let current = PENDING_INTERFACE_SCALE_PERCENT
            .with(Cell::get)
            .unwrap_or(interface_scale_percent(settings.object()) as f32);
        let next = step_zoom_percent(current, step);
        if next == current {
            // At the end of the range the chord is still Scale's.
            return true;
        }
        PENDING_INTERFACE_SCALE_PERCENT.with(|pending| pending.set(Some(next)));
        sync_app_zoom(cx);
        let save = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ZOOM_SAVE_DEBOUNCE).await;
            cx.update(|cx| {
                // Saved through the Settings patch, which updates the shared settings snapshot in
                // the same effect cycle, so no frame paints the old value between.
                if let Some(percent) = PENDING_INTERFACE_SCALE_PERCENT.with(Cell::take) {
                    if let Err(error) = this.update(cx, |this, cx| {
                        this.handle_gpui_app_modal_update_settings_patch_message(
                            &serde_json::json!({
                                "patch": { INTERFACE_SCALE_SETTING: percent },
                                "source": "interfaceScale:zoom",
                            }),
                            cx,
                        );
                    }) {
                        log::warn!("Could not save the interface scale: {error}");
                    }
                }
                sync_app_zoom(cx);
            });
        });
        cx.set_global(InterfaceScaleSave(save));
        true
    }
}
