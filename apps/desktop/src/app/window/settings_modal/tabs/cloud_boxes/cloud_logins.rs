//! "Accounts your boxes may use" (plan §2.5): one row per saved Claude and Codex account with Allow.
//! A Claude account makes its one-year box token through `claude setup-token`, which
//! gxserver runs and which opens the approval page in the browser (D5); a Codex account is allowed
//! at once and its login is copied at boot (D6).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, MenuRow, MoreMenu, settings_button, settings_more_menu,
    settings_section, skeleton_row,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::super::accounts::token_paste::{TOKEN_PASTE_TIMEOUT, TokenPaste};
use super::last_answers::ACCOUNTS;
use super::rows::{Line, Row, RowIcon, plain_title, row_info, stale_note, try_again_words};
use super::{CloudBoxesTab, info_row};
use ghostex_gx_protocol::cloud_box::{AgentLoginsResult, CloudAgentLogin, CloudAgentLoginState};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;
use std::time::Duration;

const ICON_KEY: &str = "modals/settings/key.svg";
const ICON_EXTERNAL: &str = "modals/settings/external-link.svg";
/// Where Claude lists the tokens made with `claude setup-token`, each with a trash icon.
pub(crate) const CLAUDE_TOKENS_URL: &str = "https://claude.ai/settings/claude-code";
const SET_TIMEOUT: Duration = Duration::from_secs(30);

impl CloudBoxesTab {
    fn set_agent_login(&mut self, account_id: String, allowed: bool, cx: &mut Context<Self>) {
        self.cloud.busy.insert(account_id.clone());
        self.cloud.removing_login = None;
        self.cloud.failed = None;
        cx.notify();
        self.cloud_rpc(
            "setAgentLogin",
            json!({ "accountId": account_id, "allowed": allowed }),
            SET_TIMEOUT,
            move |page, result, cx| {
                page.cloud.busy.remove(&account_id);
                match result.and_then(|value| {
                    serde_json::from_value::<AgentLoginsResult>(value).map_err(|error| {
                        ghostex_i18n::tr_args(
                            "Unexpected answer: {error}",
                            &[("error", &error.to_string())],
                        )
                    })
                }) {
                    Ok(answer) => {
                        page.cloud.logins = Some(answer.logins);
                        page.cloud.overtake("agentLogins");
                    }
                    Err(error) => {
                        let title = if allowed {
                            ghostex_i18n::tr("Couldn't allow the account on boxes")
                        } else {
                            ghostex_i18n::tr("Couldn't remove the account from boxes")
                        };
                        page.fail(&account_id, title, &error, cx);
                    }
                }
            },
            cx,
        );
    }

    fn open_token_paste(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud.removing_login = None;
        self.cloud.token_paste = Some(TokenPaste::new(id, Self::save_token_paste, window, cx));
        cx.notify();
    }

    fn close_token_paste(&mut self, cx: &mut Context<Self>) {
        self.cloud.token_paste = None;
        cx.notify();
    }

    fn save_token_paste(&mut self, cx: &mut Context<Self>) {
        let Some(paste) = self.cloud.token_paste.as_mut() else {
            return;
        };
        let account_id = paste.account_id.clone();
        let Some(request) = paste.submit(true, cx) else {
            return;
        };
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentAccounts",
            request,
            TOKEN_PASTE_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let open = page
                        .cloud
                        .token_paste
                        .as_mut()
                        .filter(|paste| paste.account_id == account_id);
                    match (result, open) {
                        (Err(error), Some(paste)) => paste.failed(error),
                        (Ok(_), Some(_)) => page.cloud.token_paste = None,
                        _ => {}
                    }
                    page.read_after_change("agentLogins", cx);
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    pub(super) fn cloud_logins_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let claude = show("cloudBoxesClaudeLogins");
        let codex = show("cloudBoxesCodexLogins");
        if !claude && !codex {
            return None;
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut stale = None;
        // Without an account to show, the line under the page's title says it.
        let known = self.cloud.logins.is_some();
        let failed = (self.cloud.logins_error.as_ref())
            .filter(|_| known)
            .map(|error| {
                ghostex_i18n::tr_args(
                    "Ghostex could not read your accounts: {error}",
                    &[("error", error)],
                )
            });
        match (self.cloud.logins.clone(), failed) {
            (None, _) if self.to_come("agentLogins", cx) => {
                let count = self.rows_to_come(ACCOUNTS, 1, cx);
                for index in 0..count {
                    let row = self.likely_login_row(p, cx);
                    rows.push(skeleton_row(p, index, row).into_any_element());
                }
                if count == 0 {
                    rows.push(skeleton_row(p, 0, no_accounts_row(p)).into_any_element());
                }
            }
            (None, _) => rows.push(info_row(
                p,
                "cloud-logins-loading",
                None,
                ICON_KEY,
                "Accounts",
                "",
                Some(ghostex_i18n::tr("Server not reachable").to_string()),
                Vec::new(),
            )),
            (Some(logins), failed) => {
                stale = failed.map(|why| {
                    h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(stale_note(p, "cloud-logins-stale", why))
                        .child(try_again_words(p, "cloud-logins-again", cx))
                        .into_any_element()
                });
                let logins: Vec<CloudAgentLogin> = logins
                    .into_iter()
                    .filter(|login| match login.agent.as_str() {
                        "claude" => claude,
                        "codex" => codex,
                        _ => false,
                    })
                    .collect();
                if logins.is_empty() {
                    rows.push(no_accounts_row(p));
                }
                for login in logins {
                    rows.push(self.cloud_login_row(p, &login, window, cx));
                }
            }
        }
        settings_section(p, "Accounts your boxes may use", None, stale, rows)
            .map(IntoElement::into_any_element)
    }

    /// A row with its likely content, which gives its skeleton the right size.
    fn likely_login_row(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let id = "cloud-login-to-come";
        let allow = settings_button(
            p,
            id,
            "Allow…",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |_: &mut Self, _, _| {},
            cx,
        );
        Row {
            id,
            icon: RowIcon::Agent(Some("claude")),
            title: plain_title("name"),
            info: Some(row_info(p, id, "name")),
            line: Line::new(ListItemStatus::Neutral, ghostex_i18n::tr("Not allowed")),
            controls: vec![allow, div().size(px(32.0)).into_any_element()],
        }
        .render(p)
    }

    pub(super) fn cloud_login_row(
        &mut self,
        p: &SettingsPalette,
        login: &CloudAgentLogin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let held = self.cloud.held("agentLogins");
        let busy = self.cloud.busy.contains(&login.account_id);
        let off = self.cloud.off("agentLogins", cx).or(busy);
        let agent = if login.agent == "codex" {
            "Codex"
        } else {
            "Claude"
        };
        // CDXC:CloudBoxes 2026-12-25 DECISION: User picked option A on the page "Claude setup token:
        // what it can do for your accounts" (Q2916): "Cloud Boxes shows the token's end date, and
        // Remove tells you how to end it at Claude too." Removing here only forgets Ghostex's copy;
        // Claude Code has no command that ends a token.
        let removing = login.state == CloudAgentLoginState::Ready
            && self.cloud.removing_login.as_deref() == Some(login.account_id.as_str());
        let ends = login
            .ends_at
            .as_deref()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| {
                crate::app::window::settings_modal::fields::dates::date(
                    at.with_timezone(&chrono::Local),
                    "%-d %b %Y",
                )
            });
        let (dot, state) = match &login.state {
            CloudAgentLoginState::Ready if removing => (
                ListItemStatus::Warning,
                "The token still works at Claude until you delete it there.".to_string(),
            ),
            CloudAgentLoginState::Ready => (
                ListItemStatus::Success,
                match ends {
                    Some(ends) => {
                        ghostex_i18n::tr_args("Allowed · token ends {day}", &[("day", &ends)])
                    }
                    None => ghostex_i18n::tr("Allowed").to_string(),
                },
            ),
            CloudAgentLoginState::Waiting => (
                ListItemStatus::Neutral,
                "Approve in your browser to make the box token…".to_string(),
            ),
            CloudAgentLoginState::Error => (
                ListItemStatus::Warning,
                login
                    .detail
                    .clone()
                    .unwrap_or_else(|| "The box token wasn't made.".to_string()),
            ),
            _ => (
                ListItemStatus::Neutral,
                ghostex_i18n::tr("Not allowed").to_string(),
            ),
        };
        let (dot, state) = match self.failure_of(&login.account_id) {
            Some(failed) => (ListItemStatus::Warning, failed.to_string()),
            None => (dot, state),
        };
        let mut controls: Vec<AnyElement> = Vec::new();
        let account_id = login.account_id.clone();
        let paste = self
            .cloud
            .token_paste
            .as_ref()
            .filter(|paste| paste.account_id == account_id);
        let may_paste = login.agent == "claude"
            && login.state != CloudAgentLoginState::Ready
            && paste.is_none();
        let form = paste.map(|paste| {
            paste.render(
                p,
                Self::save_token_paste,
                Self::close_token_paste,
                window,
                cx,
            )
        });
        match &login.state {
            CloudAgentLoginState::Ready | CloudAgentLoginState::Waiting => {
                if let Some(url) = login
                    .auth_url
                    .clone()
                    .filter(|_| login.state == CloudAgentLoginState::Waiting)
                {
                    controls.push(settings_button(
                        p,
                        SharedString::from(format!("cloud-login-open-{account_id}")),
                        "Open the Page Again",
                        Some(ICON_EXTERNAL),
                        ButtonVariant::Ghost,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| page.open_url(&url, cx),
                        cx,
                    ));
                }
                if removing {
                    controls.push(settings_button(
                        p,
                        SharedString::from(format!("cloud-login-end-{account_id}")),
                        "Open Claude",
                        Some(ICON_EXTERNAL),
                        ButtonVariant::Ghost,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| page.open_url(CLAUDE_TOKENS_URL, cx),
                        cx,
                    ));
                }
                // A Claude token outlives Remove, so it asks once more and says so.
                let ask = login.state == CloudAgentLoginState::Ready
                    && login.agent == "claude"
                    && !removing;
                let id = account_id.clone();
                controls.push(settings_button(
                    p,
                    SharedString::from(format!("cloud-login-remove-{account_id}")),
                    if login.state == CloudAgentLoginState::Waiting {
                        "Cancel"
                    } else {
                        "Remove"
                    },
                    None,
                    if removing {
                        ButtonVariant::Outline
                    } else {
                        ButtonVariant::Ghost
                    },
                    off,
                    held.map(Into::into),
                    move |page: &mut Self, _window, cx| {
                        if ask {
                            page.cloud.removing_login = Some(id.clone());
                            cx.notify();
                        } else {
                            page.set_agent_login(id.clone(), false, cx);
                        }
                    },
                    cx,
                ));
                // Last, where the first Remove was: a second click there must not remove it.
                if removing {
                    controls.push(settings_button(
                        p,
                        SharedString::from(format!("cloud-login-keep-{account_id}")),
                        "Cancel",
                        None,
                        ButtonVariant::Ghost,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.cloud.removing_login = None;
                            cx.notify();
                        },
                        cx,
                    ));
                }
            }
            _ => {
                let id = account_id.clone();
                controls.push(settings_button(
                    p,
                    SharedString::from(format!("cloud-login-allow-{account_id}")),
                    if login.state == CloudAgentLoginState::Error {
                        "Try Again"
                    } else if login.agent == "claude" {
                        // Its approval page opens in the browser first.
                        "Allow…"
                    } else {
                        "Allow"
                    },
                    None,
                    ButtonVariant::Outline,
                    off.or(!self.rpc_available(cx)),
                    Some(held.unwrap_or("Working…").into()),
                    move |page: &mut Self, _window, cx| page.set_agent_login(id.clone(), true, cx),
                    cx,
                ));
            }
        }
        if may_paste {
            let id = account_id.clone();
            let off = off.or(!self.rpc_available(cx));
            controls.push(settings_more_menu(
                self,
                p,
                MoreMenu {
                    page: "cloud-boxes",
                    key: &format!("login-{account_id}"),
                    tooltip: "More".into(),
                    size: 32.0,
                },
                vec![
                    MenuRow::action_in("Paste a Token", move |page: &mut Self, window, cx| {
                        page.open_token_paste(id.clone(), window, cx)
                    })
                    .off(off),
                ],
                cx,
            ));
        }
        let removing_tip = removing.then(|| {
            "Remove makes boxes stop using this account. The token itself stays valid: Open Claude lists it under Claude Code, with a trash icon that ends it.".to_string()
        });
        let tooltip = removing_tip.or_else(|| login.detail.clone()).unwrap_or_else(|| {
            if login.agent == "codex" {
                "Each box gets a fresh copy of this login at boot and sends refreshed sign-ins back to this computer.".to_string()
            } else {
                "Allow makes a one-year box token after one approval in your browser, or uses one you paste, so Claude on this computer stays signed in. claude.ai connectors and Remote Control don't work on a box.".to_string()
            }
        });
        let title = if login.name.trim().is_empty() {
            agent.to_string()
        } else {
            // The account by name, masked in Broadcast mode (CDXC:ScreenshotMode 2026-12-16 in
            // app/screenshot_mode.rs).
            format!(
                "{agent} · {}",
                crate::app::screenshot_mode::masked_string(login.name.clone())
            )
        };
        let id = format!("cloud-login-{account_id}");
        let row = Row {
            id: &id,
            icon: RowIcon::Agent(Some(login.agent.as_str())),
            title: plain_title(title),
            info: Some(row_info(p, &id, tooltip)),
            line: Line::new(dot, state),
            controls,
        }
        .render(p);
        v_flex()
            .w_full()
            .child(row)
            .children(form)
            .into_any_element()
    }
}

fn no_accounts_row(p: &SettingsPalette) -> AnyElement {
    info_row(
        p,
        "cloud-logins-empty",
        None,
        ICON_KEY,
        "No Claude or Codex accounts",
        "Add an account in Settings › Accounts first; boxes use the accounts you allow here.",
        Some("Add one in Settings › Accounts".to_string()),
        Vec::new(),
    )
}
