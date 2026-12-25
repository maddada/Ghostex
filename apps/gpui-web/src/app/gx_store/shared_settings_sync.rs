//! The page's copy of this computer's settings: read from gxserver when the event stream opens and
//! again on each `sharedSettingsChanged` frame (server/src/server/shared_settings_watch.rs), then
//! handed to what the desktop refreshes after its own settings poll
//! (sidebar_dispatch/runtime_settings_and_host_messages.rs): the theme colours, the fonts, the HUD
//! and every window. The chats pick the change up on their host's own settings pass (gx_chat/world.rs).
use std::collections::HashSet;

use gpui::Action as _;
use serde_json::{Map, Value, json};

use crate::GhostexGpuiApp;
use crate::app::hotkeys::{
    RunConfiguredGhostexHotkey, gpui_keystroke_from_shared_hotkey, gpui_normal_hotkey_context,
    gpui_normal_hotkey_key_in, gpui_runtime_key_binding, gpui_runtime_keystroke_parses,
    gpui_terminal_hotkey_key_in,
};

/// Configured hotkey action ids the browser build binds and dispatches through
/// `RunConfiguredGhostexHotkey`. Binding only the web-supported actions avoids stealing browser
/// shortcuts for desktop-only commands.
const WEB_CONFIGURED_HOTKEY_ACTION_IDS: &[&str] = &[
    "openSearch",
    "reopenClosedSession",
    "pinFocusedSession",
    "snoozeFocusedSession",
    "parkFocusedSession",
    "copyFocusedSessionLink",
    "toggleViewPanel",
    "switchKanbanView",
    "switchChangesView",
];

pub(crate) fn web_bind_configured_hotkeys(cx: &mut gpui::App) {
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    let mut bindings = Vec::new();
    let mut push = |action_id: &str, key: &str, context: &str| {
        let Some(keystroke) = gpui_keystroke_from_shared_hotkey(key) else {
            return;
        };
        if !gpui_runtime_keystroke_parses(&keystroke, cx) {
            return;
        }
        bindings.push(gpui_runtime_key_binding(
            keystroke.as_str(),
            RunConfiguredGhostexHotkey {
                action_id: action_id.to_string(),
            },
            Some(context),
            cx,
        ));
    };
    for &action_id in WEB_CONFIGURED_HOTKEY_ACTION_IDS {
        if let Some(key) = gpui_normal_hotkey_key_in(&snapshot, action_id) {
            push(action_id, &key, gpui_normal_hotkey_context(action_id));
        }
        if let Some(key) = gpui_terminal_hotkey_key_in(&snapshot, action_id) {
            push(
                action_id,
                &key,
                crate::terminal_element::TERMINAL_KEY_CONTEXT,
            );
        }
    }
    if !bindings.is_empty() {
        cx.bind_keys(bindings);
    }
}

fn web_unbind_configured_hotkeys(
    snapshot: &crate::shared_settings::SharedSidebarSettingsSnapshot,
    cx: &mut gpui::App,
) {
    let action_name = RunConfiguredGhostexHotkey {
        action_id: String::new(),
    }
    .name();
    let mut keystrokes = HashSet::new();
    for &action_id in WEB_CONFIGURED_HOTKEY_ACTION_IDS {
        if let Some(key) = gpui_normal_hotkey_key_in(snapshot, action_id)
            && let Some(keystroke) = gpui_keystroke_from_shared_hotkey(&key)
        {
            keystrokes.insert(keystroke);
        }
        if let Some(key) = gpui_terminal_hotkey_key_in(snapshot, action_id)
            && let Some(keystroke) = gpui_keystroke_from_shared_hotkey(&key)
        {
            keystrokes.insert(keystroke);
        }
    }
    let unbinds: Vec<_> = keystrokes
        .into_iter()
        .filter(|keystroke| gpui_runtime_keystroke_parses(keystroke, cx))
        .map(|keystroke| {
            gpui_runtime_key_binding(
                keystroke.as_str(),
                gpui::Unbind(action_name.into()),
                None,
                cx,
            )
        })
        .collect();
    if !unbinds.is_empty() {
        cx.bind_keys(unbinds);
    }
}

const READ_SHARED_SETTINGS_PATH: &str = "/api/readSharedSettings";
/// A failed read waits this long before its second try, twice as long before each later one, and
/// never longer than the cap.
const SETTINGS_READ_RETRY_FIRST_MS: u64 = 500;
const SETTINGS_READ_RETRY_MAX_MS: u64 = 15_000;
pub(super) const SHARED_SETTINGS_CHANGED_FRAME: &str = "\"type\":\"sharedSettingsChanged\"";

impl GhostexGpuiApp {
    pub(super) fn gx_store_read_shared_settings(&mut self, cx: &mut gpui::Context<Self>) {
        let read = crate::shared_settings::begin_saved_read();
        cx.spawn(async move |app, cx| {
            let mut attempt: u32 = 0;
            let settings = loop {
                match super::gx_rpc(None, READ_SHARED_SETTINGS_PATH, json!({})).await {
                    Ok(result) => {
                        // The computer's home folder and user name, which Broadcast mode masks
                        // (app/broadcast_known_values.rs; gxserver's shared_settings_watch.rs).
                        if let Some(home) = result
                            .get("homeFolder")
                            .and_then(Value::as_str)
                            .map(|home| home.trim_end_matches(['/', '\\']))
                            .filter(|home| home.len() > 1)
                        {
                            use ghostex_gx_chat_core::screen_mask::KnownValue;
                            let user = home
                                .rsplit(['/', '\\'])
                                .next()
                                .filter(|user| user.chars().count() >= 3)
                                .map(KnownValue::value);
                            crate::app::broadcast_known_values::contribute(
                                "webHomeFolder",
                                std::iter::once(KnownValue::home_folder(home)).chain(user),
                            );
                        }
                        match result.get("settings") {
                            Some(Value::Object(settings)) => break settings.clone(),
                            _ => break Map::new(),
                        }
                    }
                    // An older gxserver has no settings read (`notFound`), a client it does not
                    // serve settings to is refused (`badRequest`), and so are a token or a
                    // protocol it does not take: asking again changes nothing, and the page keeps
                    // the settings it has.
                    Err(error)
                        if matches!(
                            error.code.as_deref(),
                            Some(
                                "notFound"
                                    | "badRequest"
                                    | "unauthorized"
                                    | "forbidden"
                                    | "protocolMismatch"
                                    | "methodNotAllowed"
                            )
                        ) =>
                    {
                        log::warn!("could not read the settings: {}", error.message);
                        // The page draws once settings are in (shell.rs): a page that has none yet
                        // starts on the defaults rather than stay blank; one that has some keeps them.
                        if crate::shared_settings::shared_sidebar_settings_snapshot().revision()
                            == 0
                        {
                            break Map::new();
                        }
                        return;
                    }
                    // A refused file read or a dropped request: tried again, since the change
                    // frame that started this read is not sent twice. A later read takes over.
                    Err(error) => {
                        log::warn!(
                            "could not read the settings, trying again: {}",
                            error.message
                        );
                        // 0.5s, 1s, 2s, 4s, 8s, then 15s.
                        let delay = SETTINGS_READ_RETRY_FIRST_MS
                            .saturating_mul(1 << attempt.min(5))
                            .min(SETTINGS_READ_RETRY_MAX_MS);
                        attempt += 1;
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(delay))
                            .await;
                        if !crate::shared_settings::is_latest_saved_read(read) {
                            return;
                        }
                    }
                }
            };
            let _ = app.update(cx, |app, cx| {
                let previous = crate::shared_settings::shared_sidebar_settings_snapshot();
                // The saved computers' SSH hosts, users and Easy Connect addresses, which Broadcast
                // mode masks, as the desktop registers them (app/broadcast_known_values.rs).
                crate::app::broadcast_known_values::contribute(
                    "savedComputers",
                    crate::app::broadcast_known_values::saved_computers(&settings),
                );
                if crate::shared_settings::install_saved(read, settings) {
                    app.web_shared_settings_changed(&previous, cx);
                }
            });
        })
        .detach();
    }

    fn web_shared_settings_changed(
        &mut self,
        previous: &crate::shared_settings::SharedSidebarSettingsSnapshot,
        cx: &mut gpui::Context<Self>,
    ) {
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        web_unbind_configured_hotkeys(previous, cx);
        web_bind_configured_hotkeys(cx);
        crate::app::helpers::apply_settings_theme_colours();
        crate::app::window::native_modal_kit::refresh_scrollbars_setting(settings.object());
        crate::app::helpers::apply_gpui_component_theme(cx);
        cx.global_mut::<gpui_component::Theme>().mono_font_family = "JetBrains Mono".into();
        gpui_component::Theme::sync_base(cx);
        crate::ui_fonts::apply_fonts(settings.object(), cx);
        self.sidebar_runtime_settings_snapshot = crate::cef::SidebarRuntimeSettingsSnapshot {
            debugging_mode: settings.debugging_mode(),
            saved_settings_json: serde_json::to_string(settings.object()).unwrap_or_default(),
            ..self.sidebar_runtime_settings_snapshot.clone()
        };
        self.gx_store_hud_settings_changed(cx);
        self.refresh_web_settings_window(cx);
        self.maybe_open_web_preview_modal(cx);
        cx.refresh_windows();
    }
}
