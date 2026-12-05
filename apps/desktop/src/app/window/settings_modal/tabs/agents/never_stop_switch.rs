//! Settings > Agents > Defaults: Never stop for approvals, below Agent approvals. Turning it on
//! opens the "Never stop for approvals?" confirmation, then the system's own prompt on this
//! computer (Touch ID or the password, Windows Hello or the Windows password, polkit), the same
//! `ghostex_owner_keys::confirm_presence` Trust project folders automatically uses; turning it off
//! never asks.
//!
//! CDXC:NativeApprovals 2026-12-05 SEE-ALSO: packages/settings-catalog/src/never_stop.rs (the user's decision: a confirm dialog plus the system prompt, only on the user's own devices), server/src/server/never_stop.rs (what "on" does), server/src/settings_agent_writable.rs (the API refusal).

use super::super::super::fields::{
    ButtonVariant, RowSpec, SettingsDialogSpec, dialog_footer, settings_button, settings_dialog,
    toggle_field_with,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::AgentsTab;
use ghostex_settings_catalog::never_stop::{
    NEVER_STOP_CONFIRMED_SETTING, NEVER_STOP_SETTING, never_stop_on,
};
use gpui::{AnyElement, Context, IntoElement, Window, div, prelude::*};
use serde_json::{Map, Value, json};

/// What the system prompt says Ghostex is trying to do ("Ghostex is trying to …" on macOS).
const PRESENCE_REASON: &str = "turn on Never stop for approvals, so Native chats in Full permissions run every command and edit without asking you";

const DESCRIPTION: &str = "Native chats in Full permissions run every command and edit right away, with no approval cards, as Terminal-based chats do. Your Claude ask rules and Claude's own safety checks are skipped. Removing a whole home, system or project folder is still refused, and the chat goes on without it. At your own risk.";

/// Where the switch stands while it is being turned on.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum NeverStopSwitch {
    #[default]
    Idle,
    /// The "Never stop for approvals?" confirmation is open.
    Confirming,
    /// The system prompt is up.
    Asking,
    /// The last try did not turn it on, and why.
    NotTurnedOn(String),
}

fn patch(on: bool) -> Map<String, Value> {
    let mut patch = Map::new();
    patch.insert(NEVER_STOP_SETTING.to_string(), json!(on));
    patch.insert(
        NEVER_STOP_CONFIRMED_SETTING.to_string(),
        json!(if on {
            chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        } else {
            String::new()
        }),
    );
    patch
}

impl AgentsTab {
    pub(super) fn never_stop_row(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on = never_stop_on(values.map());
        let description = match &self.never_stop_switch {
            NeverStopSwitch::Idle | NeverStopSwitch::Confirming => DESCRIPTION.to_string(),
            NeverStopSwitch::Asking => {
                "Confirm with Touch ID, Windows Hello or your password to turn it on.".to_string()
            }
            NeverStopSwitch::NotTurnedOn(why) => format!("{DESCRIPTION} Not turned on: {why}"),
        };
        toggle_field_with(
            p,
            NEVER_STOP_SETTING,
            RowSpec::new("Never stop for approvals").description(description),
            on || self.never_stop_switch == NeverStopSwitch::Asking,
            None,
            |page: &mut Self, next, window, cx| page.set_never_stop(next, window, cx),
            cx,
        )
    }

    /// The confirmation is open (it holds the page like the Skip permissions? one).
    pub(super) fn confirming_never_stop(&self) -> bool {
        self.never_stop_switch == NeverStopSwitch::Confirming
    }

    fn set_never_stop(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !next {
            self.never_stop_switch = NeverStopSwitch::Idle;
            self.store.update(cx, |store, cx| {
                store.apply_patch(patch(false), "settings:control", cx)
            });
            cx.notify();
            return;
        }
        if matches!(
            self.never_stop_switch,
            NeverStopSwitch::Confirming | NeverStopSwitch::Asking
        ) {
            return;
        }
        self.never_stop_switch = NeverStopSwitch::Confirming;
        self.confirm_focus.focus(window, cx);
        cx.notify();
    }

    /// Turn on, after the confirmation: the system prompt first.
    fn confirm_never_stop(&mut self, cx: &mut Context<Self>) {
        self.never_stop_switch = NeverStopSwitch::Asking;
        cx.notify();
        let background = cx.background_executor().clone();
        cx.spawn(async move |page, cx| {
            let presence = background
                .spawn(async move { ghostex_owner_keys::confirm_presence(PRESENCE_REASON) })
                .await;
            let _ = page.update(cx, |page, cx| {
                match presence {
                    Ok(_) => {
                        page.never_stop_switch = NeverStopSwitch::Idle;
                        page.store.update(cx, |store, cx| {
                            store.apply_patch(patch(true), "settings:control", cx)
                        });
                    }
                    Err(error) => {
                        page.never_stop_switch = NeverStopSwitch::NotTurnedOn(match error {
                            ghostex_owner_keys::KeyError::Cancelled => {
                                "the confirmation was cancelled.".to_string()
                            }
                            other => format!("this computer could not confirm it's you ({other})."),
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_never_stop(&mut self, cx: &mut Context<Self>) {
        self.never_stop_switch = NeverStopSwitch::Idle;
        cx.notify();
    }

    /// The "Never stop for approvals?" confirmation, in the Skip permissions? dialog's style.
    pub(super) fn render_never_stop_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.confirming_never_stop() {
            return None;
        }
        let p = &p.nested_dialog();
        let cancel = settings_button(
            p,
            "agents-never-stop-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.cancel_never_stop(cx),
            cx,
        );
        let confirm = settings_button(
            p,
            "agents-never-stop-confirm",
            "Turn on",
            None,
            ButtonVariant::DestructiveDialog,
            false,
            None,
            |page: &mut Self, _window, cx| page.confirm_never_stop(cx),
            cx,
        );
        let focus = self.confirm_focus.clone();
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new("agents-never-stop", "Never stop for approvals?")
                .width(400.0)
                .spacing(20.0, 16.0)
                .description(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child("Chats in Full permissions will run every command and edit without asking you, also ones your Claude ask rules would stop.")
                        .child("Turn it on only if you accept that risk.")
                        .into_any_element(),
                ),
            Vec::new(),
            Some(dialog_footer(vec![cancel, confirm])),
            Some(&focus),
            |page: &mut Self, _window, cx| page.cancel_never_stop(cx),
            window,
            cx,
        ))
    }
}
