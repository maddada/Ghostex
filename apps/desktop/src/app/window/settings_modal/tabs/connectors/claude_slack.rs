//! Slack's page in the Connect dialog: the workspace's Claude accounts, each signed in to that
//! workspace's Slack from here, and Composio for every other agent.
//! SEE-ALSO: server/src/connectors/claude_slack/ (the sign-in, and the user's decision).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item_wrapped_with_status,
    settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::widgets::detail;
use crate::app::window::native_modal_kit::*;
use gpui::{
    AnyElement, Context, Entity, FontWeight, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

/// Claude adds Slack and prints its page first (`PAGE_WAIT` on gxserver's side).
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(100);

impl ConnectorsTab {
    fn claude_slack_accounts(&self, workspace: &str) -> Vec<Value> {
        self.connectors_workspace(workspace)
            .and_then(|read| read.get("claudeSlack").cloned())
            .map(|slack| list(&slack, "accounts"))
            .unwrap_or_default()
    }

    /// Whether any of the workspace's Claude accounts is signed in to its Slack.
    pub(super) fn claude_slack_connected(&self, workspace: &str) -> bool {
        self.claude_slack_accounts(workspace)
            .iter()
            .any(|account| text(account, "state") == "signedIn")
    }

    fn claude_slack_sign_in(&mut self, workspace: &str, account: &str, cx: &mut Context<Self>) {
        self.act(
            workspace,
            &format!("claude-slack-{account}"),
            "/api/signInClaudeSlack",
            json!({ "accountId": account }),
            SIGN_IN_TIMEOUT,
            "Couldn't start the Slack sign-in",
            |page, _, result, cx| {
                let url = text(&result, "signInUrl");
                if !url.is_empty() {
                    page.open_url(&url, cx);
                }
            },
            cx,
        );
    }

    fn claude_slack_change(
        &mut self,
        workspace: &str,
        account: &str,
        path: &'static str,
        address: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.act(
            workspace,
            &format!("claude-slack-{account}"),
            path,
            json!({ "accountId": account, "address": address }),
            SIGN_IN_TIMEOUT,
            "Slack didn't change",
            |_, _, _, _| {},
            cx,
        );
    }

    /// The accounts' rows, with the paste field under the one that waits for Slack.
    pub(super) fn claude_slack_rows(
        &mut self,
        p: &SettingsPalette,
        workspace: &str,
        address: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let offline = !self.rpc_available(cx);
        let accounts = self.claude_slack_accounts(workspace);
        // Named only while there are workspaces to tell apart.
        let name = self
            .connectors
            .as_ref()
            .filter(|read| flag(read, "workspacesEnabled"))
            .and_then(|_| self.connectors_workspace(workspace))
            .map(|read| text(&read, "name"))
            .filter(|name| !name.is_empty());
        let mut rows: Vec<AnyElement> = Vec::new();
        for account in &accounts {
            let id = text(account, "accountId");
            let state = text(account, "state");
            let busy = self.is_busy(workspace, &format!("claude-slack-{id}"));
            let error = text(account, "error");
            let line = match state.as_str() {
                "signedIn" => "Signed in".to_string(),
                "waiting" => "Press Allow on Slack's page in your browser.".to_string(),
                _ if !error.is_empty() => error,
                _ => "Not signed in".to_string(),
            };
            let button = |name: &str, label: &str, disabled: bool| {
                (
                    SharedString::from(format!("connectors-claude-slack-{name}-{id}")),
                    label.to_string(),
                    offline || disabled,
                )
            };
            let mut controls = h_flex().items_center().gap(px(8.0));
            let (target, who) = (workspace.to_string(), id.clone());
            if state == "waiting" {
                let url = text(account, "signInUrl");
                let (key, label, off) = button("page", "Open Slack again", url.is_empty());
                controls = controls.child(settings_button(
                    p,
                    key,
                    label,
                    None,
                    ButtonVariant::Outline,
                    off,
                    None,
                    move |page: &mut Self, _window, cx| page.open_url(&url, cx),
                    cx,
                ));
                let (key, label, off) = button("cancel", "Cancel", busy);
                controls = controls.child(settings_button(
                    p,
                    key,
                    label,
                    None,
                    ButtonVariant::Outline,
                    off,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.claude_slack_change(
                            &target,
                            &who,
                            "/api/cancelClaudeSlackSignIn",
                            None,
                            cx,
                        )
                    },
                    cx,
                ));
            } else if state == "signedIn" {
                let label = if busy { "Signing out…" } else { "Sign out" };
                let (key, label, off) = button("out", label, busy);
                controls = controls.child(settings_button(
                    p,
                    key,
                    label,
                    None,
                    ButtonVariant::Outline,
                    off,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.claude_slack_change(&target, &who, "/api/signOutClaudeSlack", None, cx)
                    },
                    cx,
                ));
            } else {
                let label = if busy { "Opening…" } else { "Sign in" };
                let (key, label, off) = button("in", label, busy);
                controls = controls.child(settings_button(
                    p,
                    key,
                    label,
                    None,
                    ButtonVariant::Primary,
                    off,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.claude_slack_sign_in(&target, &who, cx)
                    },
                    cx,
                ));
            }
            rows.push(settings_list_item_wrapped_with_status(
                p,
                match state.as_str() {
                    "signedIn" => ListItemStatus::Success,
                    "waiting" => ListItemStatus::Warning,
                    _ => ListItemStatus::Neutral,
                },
                crate::app::screenshot_mode::masked_string(text(account, "label")),
                detail(line),
                Some(controls.into_any_element()),
            ));
            if state == "waiting" {
                let (target, who, field) = (workspace.to_string(), id.clone(), address.clone());
                rows.push(
                    v_flex()
                        .w_full()
                        .gap(px(6.0))
                        .child(self.slack_text(
                            p,
                            "If the page after Allow doesn't load, copy its address and paste it here.",
                        ))
                        .child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div().flex_1().min_w(px(0.0)).child(settings_text_input(
                                        p, address, None, true, window, cx,
                                    )),
                                )
                                .child(settings_button(
                                    p,
                                    "connectors-claude-slack-finish",
                                    "Finish",
                                    None,
                                    ButtonVariant::Outline,
                                    offline || busy,
                                    None,
                                    move |page: &mut Self, _window, cx| {
                                        let pasted = field.read(cx).value().trim().to_string();
                                        page.claude_slack_change(
                                            &target,
                                            &who,
                                            "/api/finishClaudeSlackSignIn",
                                            Some(pasted),
                                            cx,
                                        )
                                    },
                                    cx,
                                )),
                        )
                        .into_any_element(),
                );
            }
        }
        if rows.is_empty() {
            rows.push(self.slack_text(p, "Add a Claude account in Settings › Accounts first."));
        }
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(match &name {
                        Some(name) => ghostex_i18n::tr_args("Claude accounts in {name}", &[("name", &name)]),
                        None => "Claude accounts".to_string(),
                    }),
            )
            .child(self.slack_text(
                p,
                match &name {
                    Some(name) => ghostex_i18n::tr_args("Each account signs in once on this computer. On Slack's page, pick the Slack that belongs to {name}: only chats there get it.", &[("name", &name)]),
                    None => "Each account signs in once on this computer.".to_string(),
                },
            ))
            .child(self.slack_text(
                p,
                "If your company's Slack already allows Claude, your admin usually has nothing to approve. New chats get Slack; restart open ones.",
            ))
            .children(rows)
            .into_any_element()
    }

    fn slack_text(&self, p: &SettingsPalette, words: impl Into<SharedString>) -> AnyElement {
        div()
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(hsla(p.muted))
            .child(crate::app::window::native_modal_kit::tr_text(words))
            .into_any_element()
    }
}
