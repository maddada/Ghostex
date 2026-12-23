//! Broadcast mode (first named Screenshot mode): one switch that hides what is private on screen
//! while the user streams, records or takes screenshots: account names and emails, the account
//! tiles and other workspaces, and, through the screen mask in gx-chat-core (`screen_mask`), keys,
//! emails, IPs, hosts, pairing codes and the home folder wherever text is drawn. Web pages are
//! covered until the user allows them. A Broadcasting pill shows while it is on.
//!
//! CDXC:ScreenshotMode 2026-12-16 DECISION:
//! OrcDev, answering the Broadcast mode plan (Q24 to Q33): "Grow Screenshot mode into Broadcast mode (no second switch)". The settings key keeps its first name (`screenshotMode`) so older computers, a go-back and agents' `ghostex settings set screenshotMode` keep working; only the name changes. It turns on everything Hide emails does, so every place that masks emails reads `account_emails_hidden` here (gxserver reads the same two keys, `session_chat_notice::account_emails_hidden`). Off by default.
//! Seeing a hidden value: "Turn Broadcast mode off. No hover or click reveal."
//! The other answers sit with the code that carries them out: Sync in gx-core settings_sync/settings_keys.rs (`ALWAYS_SYNCED_KEYS`), Names in app/broadcast_known_values.rs, Agents and the switch in packages/settings-catalog/src/help/mod.rs, Telling agents in server/src/agents/broadcast_note.rs, Web views and Code tab in app/broadcast_cover.rs.
//! Auto-on: "When Ghostex shares this computer's screen, and when the phone records or mirrors its screen. Not on OBS guesses." It never turns itself off when the user turned it on; when it turned itself on, it turns off when that sharing stops (`screenshotModeAuto` below).
//! Still from 2026-11-20: off by default, in Settings and the command palette (and `ghostex settings`), and clearly shown as on so it is not left on by mistake.
//!
//! CDXC:ScreenshotMode 2026-12-23 DECISION:
//! User: "We need to move broadcast mode from being in the accounts to being somewhere else that fits it better because right now it's hidden within accounts, which doesn't make sense. Broadcast is about more than just the account details. It's about hiding different parts of the UI. I want a settings page for it under Interface in settings." Its switches (Broadcast mode, Turn on Broadcast mode automatically, Hide emails) are on Settings > Interface > Broadcast Mode (window/settings_modal/tabs/broadcast_mode.rs), which also says what is hidden and what still shows; Accounts > Privacy keeps one line that opens it. Supersedes the switch's place on Accounts (2026-11-20 and CDXC:Settings 2026-12-12). Keys, sync and who may change them are the same. When a surface starts or stops being hidden, update that page's lists.
//!
//! CDXC:ScreenshotMode 2026-12-23 DECISION:
//! User, of the agent logo in the chat box: "in broadcast mode we should still show the account being used on the claude logo here in the chat box and in other places (these few letters aren't private fam)". An account's short mark (up to two letters or digits the user picked, else its slot number) stays on the agent logo while Broadcast mode is on, wherever that mark is drawn; emails and account names stay hidden. Supersedes the 2026-12-16 rule that the chat drew no mark. gx-chat-core `is_account_mark` keeps anything longer off screen. The sidebar's account tiles stay hidden whole: they show usage.
//!
//! SEE-ALSO: packages/gx-chat-core/src/screen_mask/ (the detector and masks), packages/gx-chat-core/src/event.rs (`ChatSettings::screenshot_mode`), packages/gx-core/src/settings_sync/settings_keys.rs (`ALWAYS_SYNCED_KEYS`), server/src/ghostex_cli/broadcast.rs (`ghostex broadcast`), apps/desktop/src/app/broadcast_known_values.rs (the private values registered for the mask), the phone's contract in its own repository (src/settingsSync/).

use std::borrow::Cow;

use serde_json::{Map, Value};

/// The settings key.
pub(crate) const SCREENSHOT_MODE_KEY: &str = "screenshotMode";

/// `""` when the switch was set by hand (or is off); otherwise what turned it on by itself:
/// `remoteScreen:<serverId>` (this computer's Remote screen is shared) or `phoneCapture:<phoneId>`
/// (a phone records or mirrors its screen).
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: one boolean cannot tell "the user turned it on" from "it
/// turned itself on", and only the second may turn itself off again. The marker syncs with the
/// switch, so whichever computer or phone started it is the one that stops it, and any change by
/// hand clears it (`settle_auto_marker`).
pub(crate) const SCREENSHOT_MODE_AUTO_KEY: &str = "screenshotModeAuto";

/// Turn on Broadcast mode automatically: while it is off, nothing turns Broadcast mode on by itself
/// (a Broadcast mode already on by itself still goes off when the sharing stops).
///
/// CDXC:ScreenshotMode 2026-12-19 DECISION: User: "let's please add a toggle for automatically enabling broadcast mode. enabled by default". A missing value is on. It syncs with the switch, so stopping it once stops it on the user's other computers and phone too.
pub(crate) const BROADCAST_AUTO_ON_KEY: &str = "broadcastAutoOn";

/// The source a settings save from settings sync carries (server/src/settings_sync/engine.rs).
const SETTINGS_SYNC_SOURCE: &str = "settingsSync";

/// The source of the saves Broadcast mode makes when it turns itself on or off.
pub(crate) const AUTO_SOURCE: &str = "broadcastMode:auto";

/// Whether Broadcast mode is on.
pub(crate) fn screenshot_mode_on() -> bool {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get(SCREENSHOT_MODE_KEY)
        .and_then(Value::as_bool)
        == Some(true)
}

/// Whether account emails are masked: Hide emails, or Broadcast mode.
pub(crate) fn account_emails_hidden() -> bool {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    let object = settings.object();
    let on = |key: &str| object.get(key).and_then(Value::as_bool) == Some(true);
    on("hideAccountEmails") || on(SCREENSHOT_MODE_KEY)
}

/// What turned Broadcast mode on by itself, or `None` when it was set by hand or is off.
pub(crate) fn auto_source() -> Option<String> {
    crate::shared_settings::shared_sidebar_settings_snapshot()
        .object()
        .get(SCREENSHOT_MODE_AUTO_KEY)
        .and_then(Value::as_str)
        .filter(|source| !source.is_empty())
        .map(str::to_string)
}

/// `text` as the screen may show it: masked while Broadcast mode is on (fixed-width masks, as
/// labels and chat draw them), unchanged otherwise.
pub(crate) fn mask_for_screen(text: &str) -> Cow<'_, str> {
    if screenshot_mode_on() {
        ghostex_gx_chat_core::screen_mask::mask_text(text)
    } else {
        Cow::Borrowed(text)
    }
}

/// The app's text tooltip: gpui-component's `Tooltip::new` with its text masked while Broadcast
/// mode is on. Every text tooltip of the desktop app is built here.
///
/// CDXC:ScreenshotMode 2026-12-18 WHY: tooltips are where a session title, a project path, a link
/// or an error shows in full, so masking each call site kept missing some (eighth review: the
/// sidebar, chat pills, Files rows, link chips, computer tiles). One builder masks them all; call
/// `gpui_component::tooltip::Tooltip::new` nowhere else.
pub(crate) fn tooltip(
    text: impl Into<gpui_component::text::Text>,
) -> gpui_component::tooltip::Tooltip {
    let text = match text.into() {
        gpui_component::text::Text::String(text) => {
            gpui_component::text::Text::String(match mask_for_screen(&text) {
                Cow::Owned(masked) => masked.into(),
                Cow::Borrowed(_) => text,
            })
        }
        other => other,
    };
    gpui_component::tooltip::Tooltip::new(text)
}

/// A command as the screen may show it while Broadcast mode is on: read as code a shell runs
/// (gx-chat-core `transcript::screen_mask::mask_command_text`), so a mask never hides a `;`,
/// `&&` or redirection that Run or Copy still execute. Every command the app draws outside the
/// chat document goes through here, never through [`masked_string`].
pub(crate) fn masked_command(text: impl Into<String>) -> String {
    let text = text.into();
    if !screenshot_mode_on() {
        return text;
    }
    match ghostex_gx_chat_core::transcript::screen_mask::mask_command_text(&text) {
        Cow::Borrowed(_) => text,
        Cow::Owned(masked) => masked,
    }
}

/// [`mask_for_screen`] into an owned string, for labels built from `String`s.
pub(crate) fn masked_string(text: impl Into<String>) -> String {
    let text = text.into();
    match mask_for_screen(&text) {
        Cow::Borrowed(_) => text,
        Cow::Owned(masked) => masked,
    }
}

/// Agent-written Markdown drawn outside the chat document (a Bots feed run's output): masked with the chat's own rule (command link addresses and fence `run` values
/// stay real, gx-chat-core `transcript::screen_mask::mask_chat_text`) while Broadcast mode is on,
/// with the real text beside it when the mask changed anything, for [`real_href`].
///
/// CDXC:ScreenshotMode 2026-12-19 WHY: the feed drew run output raw (twelfth review); masking it
/// with the label rule instead would also mask a link's address with no way back to it. Automate's
/// run summaries are plain text with no links, so they use [`masked_string`] (`body_card`).
pub(crate) fn masked_markdown(text: &str) -> (String, Option<String>) {
    if !screenshot_mode_on() {
        return (text.to_string(), None);
    }
    match ghostex_gx_chat_core::transcript::screen_mask::mask_chat_text(text) {
        Cow::Borrowed(_) => (text.to_string(), None),
        Cow::Owned(shown) => (shown, Some(text.to_string())),
    }
}

/// The address to open or copy for link `href` clicked in Markdown drawn masked by
/// [`masked_markdown`]: its real address, found by the link's position
/// (`transcript::real_selection::real_link`), or `href` as drawn when there is no real text or it
/// can't be mapped.
pub(crate) fn real_href(shown: &str, real: Option<&str>, href: &str) -> String {
    real.and_then(|real| {
        ghostex_gx_chat_core::transcript::real_selection::real_link(shown, real, href)
    })
    .unwrap_or_else(|| href.to_string())
}

/// The real text behind `selected`, a selection made inside `scope` (one message or card of the
/// chat document), only while Broadcast mode is on and only when it maps exactly
/// (gx-chat-core `transcript::real_selection::real_selection_in_scope`); `selected` as drawn
/// otherwise.
pub(crate) fn real_selection_in(scope: &Value, selected: &str) -> String {
    if !screenshot_mode_on() {
        return selected.to_string();
    }
    ghostex_gx_chat_core::transcript::real_selection::real_selection_in_scope(scope, selected)
        .unwrap_or_else(|| selected.to_string())
}

/// Cmd+C (Ctrl+C off macOS) and Edit > Copy over a selection made inside `scope` (one card, the
/// Dock Ask panel's ask, a table) while Broadcast mode masks it: copies the real text when it maps
/// exactly and says so; `false` leaves the copy to the text view, which copies what is drawn.
pub(crate) fn copy_real_selection_in(
    scope: &Value,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) -> bool {
    if !screenshot_mode_on() {
        return false;
    }
    let selection = gpui_component::TextSelection::selected_text(window, cx)
        .trim()
        .to_owned();
    if selection.is_empty() {
        return false;
    }
    let real = real_selection_in(scope, &selection);
    if real == selection {
        return false;
    }
    crate::app::helpers::gpui_copy_to_clipboard(gpui::ClipboardItem::new_string(real), cx);
    true
}

/// `value` (a card, a row, the question forms) with every masked field put back to its real twin
/// while Broadcast mode is on, for an action that copies or saves a whole card built from many of
/// its fields (a work card's Copy as Markdown); `value` as it is otherwise.
pub(crate) fn with_real_twins(value: &Value) -> Value {
    fn restore(value: &mut Value) {
        match value {
            Value::Object(entries) => {
                let keys: Vec<String> = entries.keys().cloned().collect();
                for key in keys {
                    let twin = ghostex_gx_chat_core::transcript::screen_mask::real_twin_key(&key);
                    let real = entries
                        .get(&twin)
                        .filter(|real| real.is_string() || real.is_array())
                        .cloned();
                    match (real, entries.get_mut(&key)) {
                        (Some(real), Some(entry)) if entry.is_string() || entry.is_array() => {
                            *entry = real;
                        }
                        (_, Some(entry)) => restore(entry),
                        _ => {}
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(restore),
            _ => {}
        }
    }
    let mut value = value.clone();
    if screenshot_mode_on() {
        restore(&mut value);
    }
    value
}

/// The real text of a drawn piece taken from the same place in a field's real twin (a code block,
/// a table, a diagram's source, paired by the renderer): `real` while Broadcast mode is on and the
/// pairing found one, else `shown`.
pub(crate) fn real_piece(shown: &str, real: Option<&str>) -> String {
    real.filter(|_| screenshot_mode_on())
        .unwrap_or(shown)
        .to_string()
}

/// A save that changes the switch by hand clears the auto-on marker, so a switch the user touched
/// never turns itself off. Saves from settings sync and Broadcast mode's own turning on and off
/// keep what they carry.
pub(crate) fn settle_auto_marker(
    previous: &Map<String, Value>,
    next: &mut Map<String, Value>,
    source: &str,
) {
    if source == SETTINGS_SYNC_SOURCE || source == AUTO_SOURCE {
        return;
    }
    let on = |settings: &Map<String, Value>| {
        settings.get(SCREENSHOT_MODE_KEY).and_then(Value::as_bool) == Some(true)
    };
    let marked = next
        .get(SCREENSHOT_MODE_AUTO_KEY)
        .and_then(Value::as_str)
        .is_some_and(|source| !source.is_empty());
    if on(previous) != on(next) && marked {
        next.insert(
            SCREENSHOT_MODE_AUTO_KEY.to_string(),
            Value::String(String::new()),
        );
    }
}

/// A patch that sets the switch by hand clears the auto-on marker even when the value doesn't
/// change (turning it on by hand while it is on by itself keeps it on after the sharing ends):
/// the contract's rule 3, which gxserver applies to every API write the same way
/// (server/src/server/zmx_http.rs `clear_broadcast_auto_marker`).
pub(crate) fn clear_auto_marker_for_patch(
    patch: &Map<String, Value>,
    merged: &mut Map<String, Value>,
    source: &str,
) {
    if source == SETTINGS_SYNC_SOURCE || source == AUTO_SOURCE {
        return;
    }
    if patch.contains_key(SCREENSHOT_MODE_KEY) && !patch.contains_key(SCREENSHOT_MODE_AUTO_KEY) {
        merged.insert(
            SCREENSHOT_MODE_AUTO_KEY.to_string(),
            Value::String(String::new()),
        );
    }
}

/// Whether a save turns Broadcast mode on.
pub(crate) fn turned_on(previous: &Map<String, Value>, next: &Map<String, Value>) -> bool {
    let on = |settings: &Map<String, Value>| {
        settings.get(SCREENSHOT_MODE_KEY).and_then(Value::as_bool) == Some(true)
    };
    !on(previous) && on(next)
}

/// Whether Turn on Broadcast mode automatically is on.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn auto_on_enabled() -> bool {
    auto_on_enabled_in(crate::shared_settings::shared_sidebar_settings_snapshot().object())
}

fn auto_on_enabled_in(settings: &Map<String, Value>) -> bool {
    settings.get(BROADCAST_AUTO_ON_KEY).and_then(Value::as_bool) != Some(false)
}

/// Whether a sharing that just started should turn Broadcast mode on.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn auto_on_wanted() -> bool {
    auto_on_wanted_in(crate::shared_settings::shared_sidebar_settings_snapshot().object())
}

fn auto_on_wanted_in(settings: &Map<String, Value>) -> bool {
    settings.get(SCREENSHOT_MODE_KEY).and_then(Value::as_bool) != Some(true)
        && auto_on_enabled_in(settings)
}

/// What the Broadcasting pill's two menu rows save: Broadcast mode off, and with `stop_automatic`
/// the automatic turning on too, in one save so no other computer sees one without the other.
fn turn_off_settings(stop_automatic: bool) -> Value {
    let mut patch = serde_json::json!({ SCREENSHOT_MODE_KEY: false });
    if stop_automatic {
        patch[BROADCAST_AUTO_ON_KEY] = Value::Bool(false);
    }
    patch
}

/// The patch that turns Broadcast mode on because `source` started sharing the screen, or `None`
/// when it is already on (by hand or from another source), which it then leaves alone, or when the
/// user doesn't want it to turn on by itself.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn auto_on_patch(source: &str) -> Option<Value> {
    auto_on_wanted().then(|| {
        serde_json::json!({
            "patch": { SCREENSHOT_MODE_KEY: true, SCREENSHOT_MODE_AUTO_KEY: source },
            "source": AUTO_SOURCE,
            "type": "updateSettingsPatch",
        })
    })
}

/// The patch that turns Broadcast mode off because `source` stopped sharing the screen: only
/// when `source` is what turned it on and nobody has touched the switch since.
#[cfg_attr(ghostex_web, allow(dead_code))]
pub(crate) fn auto_off_patch(source: &str) -> Option<Value> {
    (screenshot_mode_on() && auto_source().as_deref() == Some(source)).then(|| {
        serde_json::json!({
            "patch": { SCREENSHOT_MODE_KEY: false, SCREENSHOT_MODE_AUTO_KEY: "" },
            "source": AUTO_SOURCE,
            "type": "updateSettingsPatch",
        })
    })
}

impl crate::GhostexGpuiApp {
    /// What Broadcast mode hides and what it can't, said once each time it turns on.
    ///
    /// CDXC:ScreenshotMode 2026-12-16 WHY: the plan's risks section: "It may not catch everything. A
    /// password that looks like a word, text inside pictures or video, and other apps on your screen
    /// all get through. The Settings row and the first-time toast say so plainly."
    pub(crate) fn show_broadcast_mode_on_toast(&mut self, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast(
            "info",
            "Broadcast mode is on",
            "Keys, emails, IPs and account names are hidden on screen. Pictures, other apps and passwords that look like words still show.",
            cx,
        );
    }

    /// The command palette's Toggle Broadcast Mode: saves the opposite of what is on now. The web
    /// build's palette does not run it (a page saves no settings).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn toggle_screenshot_mode(&mut self, cx: &mut gpui::Context<Self>) {
        self.set_screenshot_mode(!screenshot_mode_on(), "commandPalette:screenshotMode", cx);
    }

    /// A row of the Broadcasting pill's menu (titlebar/broadcast_menu.rs).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn turn_off_broadcast_mode(
        &mut self,
        stop_automatic: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.handle_gpui_app_modal_update_settings_patch_message(
            &serde_json::json!({
                "patch": turn_off_settings(stop_automatic),
                "source": "header:broadcastMenu",
                "type": "updateSettingsPatch",
            }),
            cx,
        );
    }

    /// Turns Broadcast mode on or off by hand (`settle_auto_marker` clears the auto-on marker).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn set_screenshot_mode(
        &mut self,
        on: bool,
        source: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.handle_gpui_app_modal_update_settings_patch_message(
            &serde_json::json!({
                "patch": { SCREENSHOT_MODE_KEY: on },
                "source": source,
                "type": "updateSettingsPatch",
            }),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    /// `previous` after the app saves a hand-made `patch`, marker rules included.
    fn saved(previous: &Map<String, Value>, patch: Value) -> Map<String, Value> {
        let patch = settings(patch);
        let mut next = previous.clone();
        next.extend(patch.clone());
        clear_auto_marker_for_patch(&patch, &mut next, "header:broadcastMenu");
        settle_auto_marker(previous, &mut next, "header:broadcastMenu");
        next
    }

    #[test]
    fn turns_on_by_itself_by_default() {
        assert!(auto_on_wanted_in(&settings(serde_json::json!({}))));
        assert!(matches!(
            ghostex_settings_catalog::default_value(BROADCAST_AUTO_ON_KEY),
            Some(ghostex_settings_catalog::J::Bool(true))
        ));
    }

    #[test]
    fn never_turns_on_by_itself_while_the_setting_is_off_or_it_is_already_on() {
        assert!(!auto_on_wanted_in(&settings(
            serde_json::json!({ "broadcastAutoOn": false })
        )));
        assert!(!auto_on_wanted_in(&settings(
            serde_json::json!({ "screenshotMode": true })
        )));
    }

    #[test]
    fn turning_off_for_now_keeps_the_setting_and_the_next_sharing_turns_it_on_again() {
        let sharing = settings(serde_json::json!({
            "screenshotMode": true,
            "screenshotModeAuto": "remoteScreen:S1",
            "broadcastAutoOn": true,
        }));
        let after = saved(&sharing, turn_off_settings(false));
        assert_eq!(after["screenshotMode"], false);
        assert_eq!(after["screenshotModeAuto"], "");
        assert_eq!(after["broadcastAutoOn"], true);
        assert!(auto_on_wanted_in(&after));
    }

    #[test]
    fn turning_off_and_stopping_keeps_the_next_sharing_from_turning_it_on() {
        let sharing = settings(serde_json::json!({
            "screenshotMode": true,
            "screenshotModeAuto": "remoteScreen:S1",
        }));
        let after = saved(&sharing, turn_off_settings(true));
        assert_eq!(after["screenshotMode"], false);
        assert_eq!(after["broadcastAutoOn"], false);
        assert!(!auto_on_wanted_in(&after));
    }
}
