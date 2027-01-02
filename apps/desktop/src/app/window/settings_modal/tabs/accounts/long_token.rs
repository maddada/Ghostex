//! A Claude account's one-year sign-in: one token a year for the user's computers without a screen,
//! with a switch per computer. gxserver makes, keeps and sends it. It is one row in the account's
//! Sign-ins (sign_ins.rs) that opens its own page, or the wizard (`year_sign_in.rs`) for an account
//! the wizard set up.
//!
//! CDXC:AgentProviders 2026-12-27 DECISION:
//! User picked option B on the page "Claude setup token: what it can do for your accounts" (Q2916,
//! and "everyone off by default" in Q2918): "In an account's Manage page you make one token and tick
//! which computers may use it. Boxes use the same one." Nothing is made or sent until the user does it.
//! They also picked option C, "night cover" ("If a sign-in ends and no other account has room, the chat
//! carries on with the token and says so."): a switch under the token, off until the user turns it on.
//! SEE-ALSO: server/src/accounts/long_token/mod.rs, packages/gx-protocol/src/long_token.rs,
//! tabs/cloud_boxes/cloud_logins.rs (the same token for boxes).
use super::super::super::super::native_modal_kit::{hsla, modal_rgba, tr_text};
use super::super::super::fields::{
    InfoIcon, ListItemStatus, OpenRow, RowSpec, SizedButtonSize, SizedButtonVariant, explained,
    keep_answer, last_answer, setting_row, settings_icon, settings_list_item, settings_open_row,
    settings_section, settings_sized_button, settings_small_icon_item, switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_machine_gxserver_rpc};
use super::super::cloud_boxes::CLAUDE_TOKENS_URL;
use super::client::PAGE;
use super::data::{Account, date};
use super::token_paste::{TOKEN_PASTE_TIMEOUT, TokenPaste};
use super::widgets::account_text;
use super::{AccountsTab, Pane};
use ghostex_gx_protocol::long_token::{
    LongToken, LongTokenComputer, LongTokenComputerState, LongTokenState, LongTokensResult,
};
use gpui::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;
use web_time::Instant;

const DESCRIPTION: &str = "One approval a year. It can stand in when the sign-in here ends, and run this account on your computers without a screen. claude.ai connectors and Remote Control don't work with it.";
const NIGHT_COVER_ABOUT: &str =
    "When no other account can take its chats, they carry on with it until you sign in again.";
const TITLE: &str = "One-year sign-in";
/// What it is for, on the account's Manage page.
const SPARE: &str = "A spare. It takes over when a computer's own sign-in ends, so chats go on.";
const FOR_NO_SCREEN: &str = "For your computers without a screen.";
const TOKENS: &str = "tokens";
const READ_AGAIN_AFTER: Duration = Duration::from_secs(30);
/// While an approval or a computer's answer is awaited.
const WATCH_EVERY: Duration = Duration::from_secs(2);
/// A tick waits up to 12 seconds for the other computer (server/src/accounts/long_token/send.rs).
const TIMEOUT: Duration = Duration::from_secs(40);
/// CDXC:AgentProviders 2026-12-27 WHY:
/// The next step's button takes the place of the one just pressed ("End token…" becomes "End token",
/// "Make a new one" becomes "Cancel"), so without this a double-click ended a token unasked.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(crate) struct LongTokens {
    /// The computer whose accounts these are; `None` is this one.
    machine: Option<String>,
    tokens: Vec<LongToken>,
    /// The tokens are gxserver's, now or the last time.
    known: bool,
    /// It answered since the page opened, or said why it can't.
    answered: bool,
    read_at: Option<Instant>,
    /// Newest request; an older one's answer is dropped.
    asked: u64,
    changing: bool,
    watching: bool,
    /// The account whose End token waits for its second click.
    ending: Option<String>,
    /// The last press on a token's buttons.
    pressed_at: Option<Instant>,
    /// Why the last change didn't work, and on which account.
    failed: Option<(String, String)>,
    /// The open form for a token the user already has.
    paste: Option<TokenPaste>,
}

impl LongTokens {
    pub(super) fn holds_unsaved_input(&self, cx: &gpui::App) -> bool {
        self.paste.as_ref().is_some_and(|paste| !paste.is_empty(cx))
    }
}

type Press = Box<dyn Fn(&mut AccountsTab, &mut Window, &mut Context<AccountsTab>)>;

pub(super) fn day(at: Option<&str>) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(at?).ok()?;
    Some(date(at.with_timezone(&chrono::Local), "%-d %b %Y"))
}

impl AccountsTab {
    fn ask_long_tokens(&mut self, params: Value, cx: &mut Context<Self>) {
        let change = params["operation"] != "longTokens";
        let pasting = params["operation"] == "longTokenPaste";
        let account = params["id"].as_str().unwrap_or_default().to_string();
        let state = &mut self.long_tokens;
        state.asked += 1;
        state.read_at = Some(Instant::now());
        state.changing |= change;
        if change {
            state.failed = None;
            state.ending = None;
        }
        let asked = state.asked;
        let machine = state.machine.clone();
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            machine.clone().as_deref(),
            "/api/agentAccounts",
            params,
            if pasting {
                TOKEN_PASTE_TIMEOUT
            } else {
                TIMEOUT
            },
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.long_tokens.machine != machine {
                        return;
                    }
                    if pasting
                        && let Some(paste) = page.long_tokens.paste.as_mut()
                        && paste.account_id == account
                    {
                        match &result {
                            Ok(_) => page.long_tokens.paste = None,
                            Err(error) => paste.failed(error.clone()),
                        }
                    }
                    if change {
                        page.long_tokens.changing = false;
                    }
                    if page.long_tokens.asked != asked {
                        cx.notify();
                        return;
                    }
                    page.long_tokens.answered = true;
                    match result {
                        Ok(value) => {
                            if let Ok(answer) = serde_json::from_value::<LongTokensResult>(value) {
                                let mut kept = answer.long_tokens.clone();
                                for token in &mut kept {
                                    token.auth_url = None;
                                }
                                keep_answer(PAGE, machine.as_deref(), TOKENS, kept);
                                page.long_tokens.tokens = answer.long_tokens;
                                page.long_tokens.known = true;
                            }
                        }
                        // The form says it.
                        Err(_) if pasting => {}
                        Err(error) if change => {
                            page.long_tokens.failed = Some((account, error));
                        }
                        // The next read says it; an older gxserver has no tokens to show.
                        Err(_) => {}
                    }
                    page.watch_long_tokens(cx);
                    cx.notify();
                });
            },
            cx,
        );
        cx.notify();
    }

    /// This press is the second half of a double-click on a button that has changed since.
    fn token_double_click(&mut self) -> bool {
        let last = self.long_tokens.pressed_at.replace(Instant::now());
        last.is_some_and(|at| at.elapsed() < DOUBLE_CLICK)
    }

    fn open_token_paste(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.long_tokens.ending = None;
        self.long_tokens.paste = Some(TokenPaste::new(id, Self::save_token_paste, window, cx));
        cx.notify();
    }

    fn save_token_paste(&mut self, cx: &mut Context<Self>) {
        let request = self
            .long_tokens
            .paste
            .as_mut()
            .and_then(|paste| paste.submit(false, cx));
        if let Some(request) = request {
            self.ask_long_tokens(request, cx);
        }
    }

    fn close_token_paste(&mut self, cx: &mut Context<Self>) {
        self.long_tokens.paste = None;
        cx.notify();
    }

    /// The preview binary's `accounts-token-paste`, and with `error` a try that wasn't saved.
    pub(super) fn preview_token_paste(
        &mut self,
        id: &str,
        error: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_token_paste(id.to_string(), window, cx);
        if let (Some(paste), Some(error)) = (self.long_tokens.paste.as_mut(), error) {
            paste.failed(error.to_string());
        }
    }

    /// The preview binary's `accounts-token-ending`.
    pub(super) fn preview_token_ending(&mut self, id: &str) {
        self.long_tokens.ending = Some(id.to_string());
    }

    /// Reads again soon while something is still under way.
    fn watch_long_tokens(&mut self, cx: &mut Context<Self>) {
        let pending = self.long_tokens.tokens.iter().any(|token| {
            token.state == LongTokenState::Waiting
                || token.computers.iter().any(|computer| {
                    computer.connected
                        && matches!(
                            computer.state,
                            LongTokenComputerState::Waiting | LongTokenComputerState::Removing
                        )
                })
        });
        if !pending || self.long_tokens.watching {
            return;
        }
        self.long_tokens.watching = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WATCH_EVERY).await;
            let _ = this.update(cx, |page, cx| {
                page.long_tokens.watching = false;
                // A closed page stops; opening it reads again.
                if !page.client.read(cx).is_active() {
                    return;
                }
                if page.long_tokens.changing {
                    page.watch_long_tokens(cx);
                } else {
                    page.ask_long_tokens(json!({ "operation": "longTokens" }), cx);
                }
            });
        })
        .detach();
    }

    /// The one-year sign-in as this page last read it, reading it when that is a while ago.
    pub(super) fn long_token(
        &mut self,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Option<LongToken> {
        let id = account.id();
        let machine = self.client.read(cx).machine().map(str::to_string);
        if self.long_tokens.machine != machine {
            self.long_tokens = LongTokens {
                machine,
                ..LongTokens::default()
            };
        }
        if !self.long_tokens.known
            && let Some(tokens) = last_answer(PAGE, self.long_tokens.machine.as_deref(), TOKENS)
        {
            self.long_tokens.tokens = tokens;
            self.long_tokens.known = true;
        }
        if self
            .long_tokens
            .paste
            .as_ref()
            .is_some_and(|paste| paste.account_id != id)
        {
            self.long_tokens.paste = None;
        }
        let fresh = self
            .long_tokens
            .read_at
            .is_some_and(|at| at.elapsed() < READ_AGAIN_AFTER);
        if !fresh && !self.long_tokens.changing {
            self.ask_long_tokens(json!({ "operation": "longTokens" }), cx);
        }
        let token = self
            .long_tokens
            .tokens
            .iter()
            .find(|token| token.account_id == id)?;
        (!account.user_disabled() || token.state != LongTokenState::None).then(|| token.clone())
    }

    /// The account's row in Sign-ins: how it stands, and the way to change it.
    pub(super) fn year_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if account.provider() != "claude" {
            return None;
        }
        let id = account.id();
        let key = || settings_icon("modals/settings/key.svg", 16.0, p.muted).into_any_element();
        // What it is for stands behind the (i), what it does now under the title.
        let row = |detail: &str, value: Option<String>| OpenRow {
            icon: Some(key()),
            title: TITLE.into(),
            about: Some(
                if FOR_NO_SCREEN == detail {
                    FOR_NO_SCREEN
                } else {
                    SPARE
                }
                .into(),
            ),
            detail: (![SPARE, FOR_NO_SCREEN].contains(&detail)).then(|| detail.into()),
            value,
            ..OpenRow::default()
        };
        // The wizard set the account up, so the wizard changes it.
        let year = &account.raw["oneYear"];
        if year.is_object() && self.client.read(cx).machine().is_none() {
            let detail = if year["inUse"] == true {
                "This computer uses it now."
            } else {
                SPARE
            };
            return Some(settings_open_row(
                p,
                SharedString::from(format!("account-{id}-year")),
                row(
                    detail,
                    day(year["endsAt"].as_str())
                        .map(|ends| ghostex_i18n::tr_args("Until {ends}", &[("ends", &ends)])),
                ),
                |page: &mut Self, _window, cx| page.open_year_overview(cx),
                cx,
            ));
        }
        // This computer runs the account on another computer's: nothing to change here.
        if account.raw["longToken"]["nightCover"].is_null()
            && let Some(held) = account.raw.get("longToken").filter(|held| held.is_object())
        {
            return Some(held_token_row(p, held));
        }
        let token = self.long_token(account, cx);
        let (known, drawn) = (self.long_tokens.known, format!("{id}:year"));
        let reading = !known && !self.long_tokens.answered;
        if reading {
            self.sign_in_rows.insert(drawn.clone());
        }
        let Some(token) = token else {
            // Its place while it is read, and for as long as the page is open.
            let words = if reading {
                "Reading…"
            } else if !self.sign_in_rows.contains(&drawn) {
                return None;
            } else if known {
                "Not set up"
            } else {
                "Couldn't read it"
            };
            let detail = div().child(tr_text(words)).into_any_element();
            return Some(settings_small_icon_item(
                p,
                key(),
                TITLE,
                Some(detail),
                None,
            ));
        };
        let ends = day(token.ends_at.as_deref())
            .map(|ends| ghostex_i18n::tr_args("Until {ends}", &[("ends", &ends)]));
        let (detail, value) = match &token.state {
            LongTokenState::Ready if token.night_cover => (SPARE, ends),
            LongTokenState::Ready => (FOR_NO_SCREEN, ends),
            LongTokenState::Waiting => ("Approve it in your browser.", None),
            LongTokenState::Ended => ("It ended.", None),
            LongTokenState::Error => ("It didn't work.", None),
            _ => (SPARE, Some("Not set up".to_string())),
        };
        let open = Pane::Token(id.clone());
        Some(settings_open_row(
            p,
            SharedString::from(format!("account-{id}-token")),
            row(detail, value),
            move |page: &mut Self, _window, cx| page.select_pane(open.clone(), cx),
            cx,
        ))
    }

    /// The one-year sign-in's own page. On another computer's accounts everything works but making
    /// a token: its approval page would open in that computer's browser, so the row offers pasting
    /// one.
    pub(super) fn render_token_pane(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let name = account_text(&account.shown_name(), self.hide_emails(cx));
        let title = v_flex()
            .px(px(2.0))
            .gap(px(4.0))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(20.0))
                            .line_height(px(26.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(tr_text(TITLE)),
                    )
                    .child(
                        InfoIcon::new(p, "account-token-about", DESCRIPTION).label(tr_text(TITLE)),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.muted))
                    .child(name),
            );
        let mut rows = Vec::new();
        if let Some(token) = self.long_token(account, cx) {
            rows.push(self.render_token_row(p, &token, cx));
            if let Some(paste) = &self.long_tokens.paste {
                rows.push(paste.render(
                    p,
                    Self::save_token_paste,
                    Self::close_token_paste,
                    window,
                    cx,
                ));
            }
            if token.state == LongTokenState::Ready {
                rows.push(self.render_night_cover_row(p, &id, token.night_cover, cx));
            }
            for computer in &token.computers {
                if token.state == LongTokenState::Ready
                    || computer.state == LongTokenComputerState::Removing
                {
                    rows.push(self.render_token_computer(p, &id, computer, cx));
                }
            }
        }
        v_flex()
            .w_full()
            .pt(px(4.0))
            .gap(px(16.0))
            .child(title)
            .children(settings_section(p, "", None, None, rows))
            .into_any_element()
    }

    /// Leaving the page puts a half-pasted token away with it.
    pub(super) fn leave_token_pane(&mut self) {
        if matches!(self.pane, Some(Pane::Token(_))) {
            self.long_tokens.paste = None;
            self.long_tokens.ending = None;
        }
    }

    fn render_token_row(
        &mut self,
        p: &SettingsPalette,
        token: &LongToken,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = token.account_id.clone();
        let busy = self.long_tokens.changing;
        let ending = self.long_tokens.ending.as_deref() == Some(id.as_str());
        let elsewhere = self.long_tokens.machine.is_some();
        let pasting = self.long_tokens.paste.is_some();
        let failed = self
            .long_tokens
            .failed
            .as_ref()
            .filter(|(account, _)| *account == id)
            .map(|(_, why)| why.clone());
        let ends = day(token.ends_at.as_deref());
        let (status, title, detail) = match &token.state {
            _ if ending => (
                ListItemStatus::Warning,
                "End this token?",
                "Your computers and boxes stop using it. Delete it at Claude too, or it keeps working."
                    .to_string(),
            ),
            LongTokenState::Waiting => (
                ListItemStatus::Neutral,
                "Approve in your browser",
                if elsewhere {
                    "Claude's page is open on that computer.".to_string()
                } else {
                    "Pick this same account on Claude's page.".to_string()
                },
            ),
            LongTokenState::Ready => (
                if token.ends_soon {
                    ListItemStatus::Warning
                } else {
                    ListItemStatus::Success
                },
                "Token",
                match (day(token.made_at.as_deref()), ends) {
                    (Some(made), Some(ends)) if token.boxes => {
                        ghostex_i18n::tr_args("Made {made}, ends {ends}. Cloud boxes use it too.", &[("made", &made), ("ends", &ends)])
                    }
                    (Some(made), Some(ends)) => ghostex_i18n::tr_args("Made {made}, ends {ends}.", &[("made", &made), ("ends", &ends)]),
                    _ => {
                        let added = day(token.added_at.as_deref())
                            .map(|day| format!("{} ", ghostex_i18n::tr_args("Added {day}.", &[("day", &day)])))
                            .unwrap_or_default();
                        let boxes = if token.boxes {
                            format!(" {}", ghostex_i18n::tr("Cloud boxes use it too."))
                        } else {
                            String::new()
                        };
                        format!("{added}{}{boxes}", ghostex_i18n::tr("Ghostex doesn't know its end day, so it can't remind you."))
                    }
                },
            ),
            LongTokenState::Ended => (
                ListItemStatus::Warning,
                "It ended",
                "Approve or paste a new one to go on using it.".to_string(),
            ),
            LongTokenState::Error => (
                ListItemStatus::Warning,
                "It didn't work",
                token
                    .detail
                    .clone()
                    .unwrap_or_else(|| "It didn't work. Try again.".to_string()),
            ),
            _ => (
                ListItemStatus::Neutral,
                "Not set up",
                if elsewhere {
                    "Paste one you have, then choose what may use it. To make a new one, open Ghostex on that computer."
                        .to_string()
                } else {
                    "Paste one you have or make a new one, then choose what may use it.".to_string()
                },
            ),
        };
        let detail = failed.unwrap_or(detail);
        let mut buttons: Vec<AnyElement> = Vec::new();
        let mut button = |name: &str, label: &'static str, press: Press, cx: &mut Context<Self>| {
            buttons.push(settings_sized_button(
                p,
                SharedString::from(format!("account-{id}-token-{name}")),
                label,
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                busy,
                None,
                move |page: &mut Self, window, cx| {
                    if !page.token_double_click() {
                        press(page, window, cx)
                    }
                },
                cx,
            ));
        };
        let operation = |operation: &'static str| -> Press {
            let id = token.account_id.clone();
            Box::new(move |page, _window, cx| {
                page.ask_long_tokens(json!({ "operation": operation, "id": id }), cx)
            })
        };
        let open = |url: String| -> Press {
            Box::new(move |page, _window, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "openExternalUrl", "url": url }),
                    cx,
                )
            })
        };
        let ask_end = |ending: Option<String>| -> Press {
            Box::new(move |page, _window, cx| {
                page.long_tokens.ending = ending.clone();
                cx.notify();
            })
        };
        if !ending && !pasting {
            let id = id.clone();
            let label = if token.state == LongTokenState::Ready {
                "Paste another"
            } else {
                "Paste a token"
            };
            let open: Press =
                Box::new(move |page, window, cx| page.open_token_paste(id.clone(), window, cx));
            button("paste", label, open, cx);
        }
        match &token.state {
            _ if ending => {
                button("claude", "Open Claude", open(CLAUDE_TOKENS_URL.into()), cx);
                button("end", "End token", operation("longTokenEnd"), cx);
                // Last, where "End token…" was: a second click there must not end it.
                button("keep", "Cancel", ask_end(None), cx);
            }
            LongTokenState::Waiting => {
                if let Some(url) = token.auth_url.clone().filter(|_| !elsewhere) {
                    button("open", "Open the page again", open(url), cx);
                }
                button("cancel", "Cancel", operation("longTokenCancel"), cx);
            }
            LongTokenState::Ready => {
                if token.ends_soon && !elsewhere {
                    button("renew", "Make a new one", operation("longTokenMake"), cx);
                }
                button("ask-end", "End token…", ask_end(Some(id.clone())), cx);
            }
            // Making one opens Claude's page on the computer the account is on.
            _ if elsewhere => {}
            LongTokenState::Ended => {
                button("renew", "Make a new one", operation("longTokenMake"), cx)
            }
            LongTokenState::Error => button("again", "Try again", operation("longTokenMake"), cx),
            _ => button("make", "Make a new one", operation("longTokenMake"), cx),
        }
        settings_list_item(
            p,
            Some(status),
            None,
            div().child(title),
            Some(div().child(detail).into_any_element()),
            Some(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .children(buttons)
                    .into_any_element(),
            ),
        )
    }

    fn render_night_cover_row(
        &mut self,
        p: &SettingsPalette,
        account: &str,
        allowed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const LABEL: &str = "Take over when the sign-in ends";
        let row = SharedString::from(format!("account-{account}-token-night-cover"));
        let account = account.to_string();
        setting_row(
            p,
            row.clone(),
            RowSpec::new(LABEL).description(NIGHT_COVER_ABOUT),
            None,
            switch_control(
                p,
                SharedString::from(format!("{row}-switch")),
                LABEL,
                allowed,
                self.long_tokens.changing,
                None,
                move |page: &mut Self, allowed, _window, cx| {
                    page.ask_long_tokens(
                        json!({
                            "operation": "longTokenNightCover",
                            "id": account,
                            "allowed": allowed,
                        }),
                        cx,
                    )
                },
                cx,
            ),
            cx,
        )
    }

    fn render_token_computer(
        &mut self,
        p: &SettingsPalette,
        account: &str,
        computer: &LongTokenComputer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (account, server) = (account.to_string(), computer.server_id.clone());
        let mut spec = RowSpec::named(computer.name.clone());
        if let Some(detail) = &computer.detail {
            spec = spec.hint(detail.clone());
        }
        setting_row(
            p,
            SharedString::from(format!("account-{account}-token-on-{server}")),
            spec,
            None,
            switch_control(
                p,
                SharedString::from(format!("account-{account}-token-on-{server}-switch")),
                computer.name.clone(),
                computer.allowed,
                self.long_tokens.changing,
                Some("Telling the other computer…".into()),
                move |page: &mut Self, allowed, _window, cx| {
                    page.ask_long_tokens(
                        json!({
                            "operation": "longTokenComputer",
                            "id": account,
                            "serverId": server,
                            "allowed": allowed,
                        }),
                        cx,
                    )
                },
                cx,
            ),
            cx,
        )
    }
}

/// This computer runs the account on a token itself.
fn held_token_row(p: &SettingsPalette, held: &Value) -> AnyElement {
    let from = held["from"].as_str();
    let detail = match (day(held["endsAt"].as_str()), from) {
        (Some(ends), Some(from)) => ghostex_i18n::tr_args(
            "This computer uses the one from {from} until {ends}. Change it there.",
            &[("from", &from), ("ends", &ends)],
        ),
        (None, Some(from)) => ghostex_i18n::tr_args(
            "This computer uses the one from {from}. Change it there.",
            &[("from", &from)],
        ),
        (Some(ends), None) => {
            ghostex_i18n::tr_args("This computer uses it until {ends}.", &[("ends", &ends)])
        }
        (None, None) => "This computer uses it.".to_string(),
    };
    let color = if held["endsSoon"] == true {
        modal_rgba(0xfbbf24, 0.95)
    } else {
        p.muted
    };
    settings_small_icon_item(
        p,
        settings_icon("modals/settings/key.svg", 16.0, color).into_any_element(),
        explained(
            p,
            "account-held-year-sign-in",
            TITLE,
            ghostex_i18n::tr("claude.ai connectors and Remote Control don't work with it."),
        ),
        Some(
            div()
                .child(ghostex_i18n::tr(&detail).to_string())
                .into_any_element(),
        ),
        None,
    )
}
