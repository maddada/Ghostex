//! The account lists of Settings › Accounts: what needs you on top, then each agent's accounts with
//! their usage in columns.
//!
//! CDXC:Settings 2026-12-28 DECISION:
//! User, on the page of drawings ("Accounts: I don't like the layout there"): layout A ("What needs you first, then one tidy list"), and for broken sign-ins "One group", adding "make it able to disable an acc to hide it from the top there bring it bottom of it's own part of the list". An account whose sign-in stopped stands in Needs you, whatever its agent, with Pause beside Reconnect; paused, it stands last in its agent's list, where Resume brings it back as it was. Supersedes the signed-out rows between the working ones (2026-11-17 in data.rs).
//! SEE-ALSO: apps/mobile/app/src/accounts/AccountsScreen.tsx (the same order on the phone).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ROW_PADDING_X, SizedButtonSize, SizedButtonVariant, settings_icon, settings_section,
    settings_sized_button, skeleton, tooltip_text, waiting_bar, waiting_name,
};
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState, CHAT_PROVIDERS, Reset, UsageWindow};
use super::data::{helper_label, provider_label};
use super::settled::Notice;
use super::widgets::{
    account_badge, account_logo, account_mark, account_text, text_width, usage_bar,
};
use super::{AccountsTab, Pane};
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The Settings window's width from which a list has room for its usage columns; below it the bars
/// stand under the name.
const COLUMNS_FROM: f32 = 960.0;
/// The least a name gets beside its row's buttons.
const NAME_ROOM: f32 = 200.0;
const MARK: f32 = 28.0;
/// The height of [`identity`] with all its lines.
const THREE_LINES: f32 = 53.0;
/// The height of [`usage_cell`].
const USAGE_HEIGHT: f32 = 25.0;
const GAP: f32 = 14.0;
const STATE_WIDTH: f32 = 112.0;
const WINDOW_WIDTH: f32 = 142.0;
/// Manage's own width in English, so the columns before it line up from row to row.
const MANAGE_WIDTH: f32 = 96.0;

/// [`MANAGE_WIDTH`] in the language shown, for the rows and for the titles over their columns.
fn manage_width(window: &Window) -> f32 {
    let longer =
        text_width(ghostex_i18n::tr("Manage"), 14.0, window) - text_width("Manage", 14.0, window);
    MANAGE_WIDTH + longer.ceil().max(0.0)
}

/// Whether the lists draw their usage in columns.
pub(super) fn columns_fit(window: &Window) -> bool {
    f32::from(window.viewport_size().width) >= COLUMNS_FROM
}

/// How an account stands, for its row's state column.
struct Standing {
    words: String,
    /// It wants a look: drawn in the text colour instead of the quiet one.
    strong: bool,
    why: Option<String>,
}

impl Standing {
    fn quiet(words: &str) -> Self {
        Self {
            words: words.into(),
            strong: false,
            why: None,
        }
    }

    fn strong(words: &str) -> Self {
        Self {
            strong: true,
            ..Self::quiet(words)
        }
    }
}

/// The state words of an account. `None` for a usage-only one that is simply there.
fn standing(account: &Account) -> Option<Standing> {
    let broadcasting = crate::app::screenshot_mode::screenshot_mode_on();
    if account.user_disabled() {
        return Some(Standing::quiet("Paused"));
    }
    if account.not_used_here() {
        return Some(Standing::quiet("Not used here"));
    }
    if account.needs_sign_in() {
        return Some(Standing::strong("Sign-in needed"));
    }
    if account.status() == "loading" {
        return Some(Standing::quiet("Checking…"));
    }
    if account.usage_only() {
        return None;
    }
    if let Some(reason) = account.disabled_reason().filter(|_| !account.eligible()) {
        return Some(Standing {
            why: Some(reason),
            ..Standing::strong("Access disabled")
        });
    }
    let at_limit = !broadcasting
        && overview_windows(account)
            .iter()
            .any(|window| window.used_percent >= 100.0);
    Some(if at_limit {
        Standing::strong("At its limit")
    } else {
        Standing::quiet("Ready")
    })
}

/// [`standing`]'s words for the account's own page.
pub(super) fn standing_words(account: &Account) -> Option<String> {
    standing(account).map(|standing| standing.words)
}

impl AccountsTab {
    /// Everything that waits for the user: a first sign-in still open in the browser, then every
    /// account whose sign-in is missing here, `to_come` of them not known yet. Gone when there is
    /// nothing.
    pub(super) fn render_needs_you(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        to_come: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows = self.waiting_sign_in_rows(p, true, cx);
        let chats = self.sign_in_providers(cx);
        let accounts: Vec<Account> = chats
            .iter()
            .chain(data.usage_providers())
            .flat_map(|provider| self.settled.in_order(data.listed(provider)))
            .filter(|account| self.settled.in_needs_you(account))
            .collect();
        let wide = columns_fit(window);
        rows.extend(
            accounts
                .iter()
                .map(|account| self.needs_you_row(p, account, wide, cx)),
        );
        rows.extend((0..to_come).map(|index| self.needs_you_to_come(p, index, wide, cx)));
        settings_section(p, "Needs you", None, None, rows).map(IntoElement::into_any_element)
    }

    /// The first sign-ins that turned out to be open once the lists stood.
    pub(super) fn render_late_sign_ins(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = self.waiting_sign_in_rows(p, false, cx);
        settings_section(p, "Needs you", None, None, rows).map(IntoElement::into_any_element)
    }

    /// A first sign-in still open in the browser after Back to accounts: Resume sign-in. `top` is
    /// those above the lists.
    fn waiting_sign_in_rows(
        &mut self,
        p: &SettingsPalette,
        top: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let place = self.helper_place(cx);
        let waiting: Vec<&'static str> = CHAT_PROVIDERS
            .into_iter()
            .filter(|provider| self.settled.on_top(Notice::Waiting(provider)) == top)
            .filter(|provider| self.flow_active(&format!("setup:{provider}:new")))
            .collect();
        waiting
            .into_iter()
            .map(|provider| {
                let resume = settings_sized_button(
                    p,
                    SharedString::from(format!("accounts-{provider}-resume-sign-in")),
                    "Resume sign-in",
                    None,
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        // Straight to the pane: `select_pane` would start the add over.
                        page.pane = Some(Pane::Add(provider));
                        page.add_wizard_step_two = true;
                        cx.notify();
                    },
                    cx,
                );
                row_frame(format!("accounts-{provider}-waiting"))
                    .child(mark_box(account_logo(p, provider, 22.0)))
                    .child(identity(
                        p,
                        ghostex_i18n::tr_args(
                            "{agent} sign-in waiting",
                            &[("agent", &provider_label(provider))],
                        ),
                        Some(ghostex_i18n::tr_args(
                            "Finish it in your browser. The login goes to {computer}.",
                            &[("computer", &place)],
                        )),
                        None,
                    ))
                    .child(actions(vec![resume]))
                    .into_any_element()
            })
            .collect()
    }

    /// Whether the sign-in under `key` is still running.
    pub(super) fn flow_active(&self, key: &str) -> bool {
        self.flows.get(key).is_some_and(|flow| {
            flow.starting || flow.job.as_ref().is_some_and(super::connect::job_active)
        })
    }

    fn needs_you_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let provider = account.provider();
        let signing_in =
            self.flow_active(&format!("reconnect:{id}")) || self.usage_sign_in_active_for(&id);
        let helper = self.helper_setup_needed(&provider, cx);
        // Signed in again or paused elsewhere meanwhile: it keeps its place and says so.
        let asks = account.asks_for_sign_in();
        let words = match (&helper, account.synced_from()) {
            _ if signing_in => tr_text("Waiting for sign-in…").to_string(),
            _ if !asks => tr_text(standing_words(account).unwrap_or_default()).to_string(),
            (Some((tool, _)), _) if tool.running_action().is_some() => {
                ghostex_i18n::tr_args("Installing {name}…", &[("name", helper_label(&provider))])
            }
            (Some(_), _) => {
                ghostex_i18n::tr_args("Needs {name}", &[("name", helper_label(&provider))])
            }
            (None, Some(_)) => self.here_or_there(
                ghostex_i18n::tr("Not signed in here"),
                |name| ghostex_i18n::tr_args("Not signed in on {computer}", &[("computer", name)]),
                cx,
            ),
            (None, None) => tr_text("Sign-in needed").to_string(),
        };
        let mut buttons = Vec::new();
        if account.user_disabled() {
            buttons.push(self.resume_button(p, account, cx));
        } else if !signing_in && asks {
            buttons.push(self.pause_button(p, account, cx));
            if helper.is_none() {
                buttons.push(self.sign_in_button(p, account, SizedButtonVariant::Primary, cx));
            }
        }
        buttons.push(self.manage_button(p, account, cx));
        let state = asks_state(p, words);
        let mark = mark_box(account_icon(p, account)).opacity(0.6);
        let who = self.account_identity_lines(p, account, cx);
        let id = format!("account-{id}-needs-you");
        needs_you_layout(id, mark, who, state, buttons, wide)
    }

    /// A row of Needs you whose account isn't known yet, in the size of a real one.
    fn needs_you_to_come(
        &self,
        p: &SettingsPalette,
        index: usize,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let likely = likely_account("claude");
        let buttons = [
            self.pause_button(p, &likely, cx),
            self.sign_in_button(p, &likely, SizedButtonVariant::Primary, cx),
            self.manage_button(p, &likely, cx),
        ];
        let buttons = buttons.map(|button| block(p, button)).into();
        let state = asks_state(p, tr_text("Sign-in needed").to_string());
        needs_you_layout(
            format!("accounts-needs-you-to-come-{index}"),
            mark_to_come(p),
            lines_to_come(p, index),
            block(p, state),
            buttons,
            wide,
        )
    }

    /// One agent's accounts under its name, or the other agents' together (`provider` `None`).
    /// `above` stands between the heading and the list.
    pub(super) fn render_account_list(
        &mut self,
        p: &SettingsPalette,
        provider: Option<&'static str>,
        Listed { accounts, to_come }: Listed,
        above: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let accounts: Vec<&Account> = accounts
            .iter()
            .filter(|account| !self.settled.in_needs_you(account))
            .collect();
        let empty = accounts.is_empty() && to_come == 0;
        if empty && above.is_none() {
            return None;
        }
        let wide = columns_fit(window);
        let manage = manage_width(window);
        // Every other agent counts its own windows, so those name themselves.
        let titles =
            (wide && provider.is_some() && !empty).then(|| column_titles(p, provider, manage));
        let mut rows: Vec<AnyElement> = accounts
            .iter()
            .map(|account| self.account_row(p, account, wide, manage, cx))
            .collect();
        let known = rows.len();
        rows.extend((known..known + to_come).map(|index| {
            let claude = provider == Some("claude");
            self.account_to_come(p, index, claude, wide, manage, cx)
        }));
        let name = provider.map_or("Other agents", provider_label);
        // The titles stand right over the bars, also with something between them and the name.
        let (beside, over) = match above {
            Some(_) => (None, titles),
            None => (titles, None),
        };
        let heading = h_flex()
            .w_full()
            .min_h(px(21.0))
            .px(px(2.0))
            .gap(px(8.0))
            .items_center()
            .children(provider.map(|provider| account_logo(p, provider, 18.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(16.0))
                    .line_height(px(20.8))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(tr_text(name)),
            )
            .children(beside);
        Some(
            v_flex()
                .w_full()
                .gap(px(12.0))
                .child(heading)
                .children(above)
                .children(
                    over.map(|titles| h_flex().w_full().px(px(2.0)).justify_end().child(titles)),
                )
                .children(settings_section(p, "", None, None, rows))
                .into_any_element(),
        )
    }

    /// One account: who it is, how it stands, both usage windows and Manage.
    fn account_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        wide: bool,
        manage_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let paused = account.user_disabled();
        let signing_in =
            self.flow_active(&format!("reconnect:{id}")) || self.usage_sign_in_active_for(&id);
        let can_sign_in =
            !signing_in && self.helper_setup_needed(&account.provider(), cx).is_none();
        let sign_in_again =
            can_sign_in && (account.sign_in_ends_soon() || account.on_token_since().is_some());
        // Its sign-in turned out to be missing while the list was there: it stands in Needs you the
        // next time the page opens.
        let asks = account.asks_for_sign_in();
        let state = if sign_in_again {
            Some(self.sign_in_button(p, account, SizedButtonVariant::Outline, cx))
        } else if signing_in {
            Some(state_words(
                p,
                &id,
                Standing::strong("Waiting for sign-in…"),
            ))
        } else {
            standing(account).map(|standing| state_words(p, &id, standing))
        };
        let mark = mark_box(account_icon(p, account)).when(paused, |mark| mark.opacity(0.5));
        let who = self.account_identity_lines(p, account, cx);
        let manage = self.manage_button(p, account, cx);
        let action = if paused {
            Some(self.resume_button(p, account, cx))
        } else {
            (asks && can_sign_in)
                .then(|| self.sign_in_button(p, account, SizedButtonVariant::Outline, cx))
        };
        let usage = if paused || account.not_used_here() || (asks && wide) {
            Vec::new()
        } else if asks {
            vec![None, None]
        } else {
            self.usage_cells(p, account, wide)
        };
        let parts = RowParts {
            id: format!("account-{id}-overview"),
            mark,
            who,
            state,
            usage,
            action,
            manage,
        };
        parts.lay_out(wide, manage_width)
    }

    /// An account that isn't known yet: a quiet block or bar in each place of its row.
    fn account_to_come(
        &self,
        p: &SettingsPalette,
        index: usize,
        claude: bool,
        wide: bool,
        manage_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let manage = self.manage_button(p, &likely_account("claude"), cx);
        let usage = || {
            v_flex()
                .w_full()
                .gap(px(5.0))
                .child(waiting_bar(p, 72.0, 15.0))
                .child(skeleton(p, div().w_full().h(px(5.0))))
                .into_any_element()
        };
        let parts = RowParts {
            id: format!("accounts-to-come-{claude}-{index}"),
            mark: mark_to_come(p),
            who: lines_to_come(p, index).when(claude, claude_lines),
            state: Some(waiting_bar(p, 56.0, 17.0).into_any_element()),
            usage: vec![Some(usage()), Some(usage())],
            action: None,
            manage: block(p, manage),
        };
        parts.lay_out(wide, manage_width)
    }

    /// The account's name, then what tells it apart, then when its sign-in ends.
    fn account_identity_lines(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> Div {
        let hide = self.hide_emails(cx);
        let mut quiet: Vec<String> = Vec::new();
        let (name, email) = (account.shown_name(), account.email());
        let title = if account.usage_only() {
            if !name.eq_ignore_ascii_case(provider_label(&account.provider())) {
                quiet.push(account_text(&name, hide));
            }
            provider_label(&account.provider()).to_string()
        } else {
            account_text(&name, hide)
        };
        if !email.is_empty() && email != account.name() {
            quiet.push(account_text(&email, hide));
        }
        if account.usage_only() {
            quiet.push(tr_text("Usage only").to_string());
        } else if !account.user_disabled() && !account.eligible() {
            quiet.push(
                tr_text(if account.provider() == "grok" {
                    "Manual"
                } else if account.rigid() {
                    "Manual (rigid)"
                } else {
                    "Manual (flexible)"
                })
                .to_string(),
            );
        }
        if let Some(from) = account.synced_from().filter(|_| account.needs_sign_in()) {
            quiet.push(ghostex_i18n::tr_args(
                "Added from {computer}",
                &[("computer", &from)],
            ));
        }
        quiet.extend(self.chat_caption(account, cx));
        if shows_old_usage(account) {
            quiet.push(tr_text("Last known usage").to_string());
        }
        let claude = account.provider() == "claude" && !account.user_disabled();
        let listed = !self.settled.in_needs_you(account);
        let ends = match account.on_token_since().filter(|_| listed) {
            Some(since) => Some((
                tr_args("On its one-year sign-in since {time}", &[("time", &since)]),
                true,
            )),
            None => account
                .sign_in_ends()
                .filter(|_| listed)
                .map(|ends| (ends, account.sign_in_ends_soon())),
        };
        identity(p, title, Some(quiet.join(" · ")), ends).when(claude && listed, claude_lines)
    }

    /// The row's two usage cells, in the order of the columns. Empty when it has nothing to say.
    fn usage_cells(
        &self,
        p: &SettingsPalette,
        account: &Account,
        wide: bool,
    ) -> Vec<Option<AnyElement>> {
        // CDXC:ScreenshotMode 2026-12-16 WHY: an account's usage says who it is, so the list leaves
        // it out in Broadcast mode, as the account's own page does (details_usage.rs).
        if crate::app::screenshot_mode::screenshot_mode_on() || account.status() == "loading" {
            return vec![None, None];
        }
        let id = account.id();
        let windows = overview_windows(account);
        if windows.is_empty() {
            let why = account.usage_error();
            let words = if why.is_some() {
                "Usage can't be read"
            } else {
                "No usage yet"
            };
            let note = div()
                .id(SharedString::from(format!("account-{id}-no-usage")))
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .when_some(why, |note, why| note.tooltip(tooltip_text(why)))
                .child(tr_text(words))
                .into_any_element();
            return vec![Some(note), None];
        }
        // Under the 5 hours and 7 days titles, unless the window is another one.
        let titled = wide && !account.usage_only();
        let mut cells: [Option<AnyElement>; 2] = [None, None];
        let mut rest: Vec<UsageWindow> = Vec::new();
        for window in windows {
            let column = match window.short_label().as_str() {
                "5h" if titled => 0,
                "7d" if titled => 1,
                _ => {
                    rest.push(window);
                    continue;
                }
            };
            cells[column] = Some(usage_cell(p, &id, &window, false));
        }
        for window in rest {
            if let Some(free) = cells.iter_mut().find(|cell| cell.is_none()) {
                *free = Some(usage_cell(p, &id, &window, true));
            }
        }
        cells.into()
    }

    fn manage_button(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        settings_sized_button(
            p,
            SharedString::from(format!("account-{id}-overview-manage")),
            "Manage",
            None,
            Some("modals/settings/chevron-right.svg"),
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| page.select_pane(Pane::Account(id.clone()), cx),
            cx,
        )
    }

    /// Reconnect, or Sign in again before a sign-in ends. The sign-in shows on the account's page.
    fn sign_in_button(
        &self,
        p: &SettingsPalette,
        account: &Account,
        variant: SizedButtonVariant,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = if !account.needs_sign_in() {
            "Sign in again".to_string()
        } else if account.synced_from().is_some() {
            self.here_or_there(
                "Sign in here",
                |name| ghostex_i18n::tr_args("Sign in on {computer}", &[("computer", name)]),
                cx,
            )
        } else {
            "Reconnect".to_string()
        };
        let account = account.clone();
        settings_sized_button(
            p,
            SharedString::from(format!("account-{}-overview-reconnect", account.id())),
            label,
            None,
            None,
            variant,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.select_pane(Pane::Account(account.id()), cx);
                if account.usage_only() {
                    page.reconnect_usage_account(&account, cx);
                } else {
                    page.start_reconnect(&account, cx);
                }
            },
            cx,
        )
    }

    fn pause_button(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let button = self.set_enabled_button(p, account, false, cx);
        div()
            .id(SharedString::from(format!("account-{id}-pause-tip")))
            .tooltip(tooltip_text(
                "Stops using it and asking for its sign-in. It moves to the end of its list.",
            ))
            .child(button)
            .into_any_element()
    }

    fn resume_button(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.set_enabled_button(p, account, true, cx)
    }

    /// Pause or Resume. gxserver keeps how the account was used, so Resume brings that back.
    fn set_enabled_button(
        &self,
        p: &SettingsPalette,
        account: &Account,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        settings_sized_button(
            p,
            SharedString::from(format!("account-{id}-set-enabled")),
            if enabled { "Resume" } else { "Pause" },
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            self.client.read(cx).off(cx),
            Some("Accounts are being updated.".into()),
            move |page: &mut Self, _window, cx| {
                page.flows.remove(&format!("reconnect:{id}"));
                let this = cx.weak_entity();
                page.account_request(
                    json!({ "operation": "setEnabled", "id": id, "enabled": enabled }),
                    // The row the user pressed goes to its new place.
                    Some(Box::new(move |_, cx| {
                        let _ = this.update(cx, |page, cx| {
                            page.settled.forget();
                            cx.notify();
                        });
                    })),
                    cx,
                )
            },
            cx,
        )
    }
}

/// The accounts of a list, and how many more its answer brings.
pub(super) struct Listed<'a> {
    pub(super) accounts: &'a [Account],
    pub(super) to_come: usize,
}

/// What stands where in an account's row.
struct RowParts {
    id: String,
    mark: Div,
    who: Div,
    state: Option<AnyElement>,
    /// In the order of the columns; empty when it has none.
    usage: Vec<Option<AnyElement>>,
    action: Option<AnyElement>,
    manage: AnyElement,
}

impl RowParts {
    fn lay_out(self, wide: bool, manage_width: f32) -> AnyElement {
        let Self {
            id,
            mark,
            who,
            state,
            usage,
            action,
            manage,
        } = self;
        if !wide {
            return v_flex()
                .id(SharedString::from(id))
                .w_full()
                .px(px(ROW_PADDING_X))
                .py(px(12.0))
                .gap(px(10.0))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(GAP))
                        .items_center()
                        .child(mark)
                        .child(who)
                        .children(state.map(|state| div().flex_shrink_0().child(state)))
                        .child(actions(action.into_iter().chain([manage]).collect())),
                )
                .when(!usage.is_empty(), |row| {
                    row.child(
                        h_flex()
                            .w_full()
                            .min_h(px(USAGE_HEIGHT))
                            .pl(px(MARK + GAP))
                            .gap(px(24.0))
                            .children(
                                usage
                                    .into_iter()
                                    .flatten()
                                    .map(|cell| div().flex_1().min_w_0().child(cell)),
                            ),
                    )
                })
                .into_any_element();
        }
        let right = h_flex()
            .flex_shrink_0()
            .gap(px(GAP))
            .items_center()
            .child(div().w(px(STATE_WIDTH)).flex_shrink_0().children(state));
        let right = if usage.is_empty() {
            right.child(
                h_flex()
                    .w(px(WINDOW_WIDTH * 2.0 + GAP))
                    .flex_shrink_0()
                    .justify_end()
                    .children(action),
            )
        } else {
            right.children(
                usage
                    .into_iter()
                    .map(|cell| div().w(px(WINDOW_WIDTH)).flex_shrink_0().children(cell)),
            )
        };
        row_frame(id)
            .child(mark)
            .child(who)
            .child(
                right.child(
                    h_flex()
                        .min_w(px(manage_width))
                        .flex_shrink_0()
                        .justify_end()
                        .child(manage),
                ),
            )
            .into_any_element()
    }
}

/// Usage from an earlier reading. An account on a one-year sign-in can't read its own, and says so
/// on its page.
fn shows_old_usage(account: &Account) -> bool {
    account.raw["usageStale"] == true
        && !account.needs_sign_in()
        && !account.user_disabled()
        && !crate::app::screenshot_mode::screenshot_mode_on()
}

/// The five-hour and weekly windows of a saved account, else its headline windows; a usage-only
/// meter's first two.
pub(super) fn overview_windows(account: &Account) -> Vec<UsageWindow> {
    if account.usage_only() {
        return account.usage_bars().into_iter().take(2).collect();
    }
    let main: Vec<UsageWindow> = account
        .usage()
        .into_iter()
        .filter(|window| window.model.is_none())
        .collect();
    let five = main.iter().find(|w| w.short_label() == "5h").cloned();
    let week = main.iter().find(|w| w.short_label() == "7d").cloned();
    let both: Vec<UsageWindow> = [five, week].into_iter().flatten().collect();
    if both.is_empty() {
        account.headline_windows().into_iter().take(2).collect()
    } else {
        both
    }
}

pub(super) fn row_frame(id: String) -> gpui::Stateful<Div> {
    h_flex()
        .id(SharedString::from(id))
        .w_full()
        .min_h(px(60.0))
        .px(px(ROW_PADDING_X))
        .py(px(11.0))
        .gap_x(px(GAP))
        .gap_y(px(8.0))
        .items_center()
}

fn asks_state(p: &SettingsPalette, words: String) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_size(px(13.0))
        .text_color(hsla(p.foreground))
        .whitespace_nowrap()
        .child(crate::app::window::native_modal_kit::tr_text(words))
        .into_any_element()
}

/// A row of Needs you. Too narrow for both, the buttons go under the name.
fn needs_you_layout(
    id: String,
    mark: Div,
    who: Div,
    state: AnyElement,
    buttons: Vec<AnyElement>,
    wide: bool,
) -> AnyElement {
    let who = h_flex()
        .flex_1()
        .flex_basis(px(NAME_ROOM))
        .min_w_0()
        .gap(px(GAP))
        .child(mark)
        .child(who);
    let end = h_flex()
        .flex_wrap()
        .justify_end()
        .ml_auto()
        .gap_x(px(if wide { 24.0 } else { GAP }))
        .gap_y(px(8.0))
        .child(state)
        .child(actions(buttons));
    row_frame(id)
        .flex_wrap()
        .child(who)
        .child(end)
        .into_any_element()
}

/// A Claude account's row has its third line's room also while that line isn't known.
fn claude_lines(lines: Div) -> Div {
    lines.min_h(px(THREE_LINES)).justify_center()
}

/// An account for the real buttons a skeleton takes its sizes from.
fn likely_account(provider: &str) -> Account {
    Account {
        raw: json!({ "id": "to-come", "provider": provider }),
    }
}

/// The skeleton of a button or a word that keeps its width.
fn block(p: &SettingsPalette, real: AnyElement) -> AnyElement {
    skeleton(p, real).flex_shrink_0().into_any_element()
}

fn mark_to_come(p: &SettingsPalette) -> Div {
    mark_box(block(p, div().size(px(22.0)).into_any_element()))
}

/// [`identity`]'s name and quiet line while they are to come.
fn lines_to_come(p: &SettingsPalette, index: usize) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(1.0))
        .child(waiting_name(p, index, 19.0))
        .child(waiting_bar(p, 176.0, 16.0))
}

pub(super) fn mark_box(mark: AnyElement) -> Div {
    div()
        .size(px(MARK))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
}

/// The account's badge over its agent's logo, or the logo alone.
fn account_icon(p: &SettingsPalette, account: &Account) -> AnyElement {
    let badge = account_badge(account);
    if account.usage_only() || badge.is_empty() || badge == "-" {
        account_logo(p, &account.provider(), 22.0)
    } else {
        account_mark(p, &account.provider(), &badge, 1.35)
    }
}

pub(super) fn actions(buttons: Vec<AnyElement>) -> Div {
    h_flex().flex_shrink_0().gap(px(8.0)).children(buttons)
}

/// A name over its quiet lines, each cut where the room ends. `ends` is the sign-in's end, drawn
/// in the text colour when it is near.
pub(super) fn identity(
    p: &SettingsPalette,
    title: String,
    quiet: Option<String>,
    ends: Option<(String, bool)>,
) -> Div {
    let line = |text: String, strong: bool| {
        div()
            .min_w_0()
            .truncate()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(if strong { p.foreground } else { p.muted }))
            .child(crate::app::window::native_modal_kit::tr_text(text))
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(1.0))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(14.0))
                .line_height(px(19.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(p.foreground))
                .child(title),
        )
        .children(
            quiet
                .filter(|quiet| !quiet.is_empty())
                .map(|quiet| line(quiet, false)),
        )
        .children(ends.map(|(ends, soon)| line(ends, soon)))
}

fn state_words(p: &SettingsPalette, id: &str, standing: Standing) -> AnyElement {
    div()
        .id(SharedString::from(format!("account-{id}-state")))
        .text_size(px(13.0))
        .line_height(px(17.0))
        .text_color(hsla(if standing.strong {
            p.foreground
        } else {
            p.muted
        }))
        .when_some(standing.why, |state, why| state.tooltip(tooltip_text(why)))
        .child(tr_text(standing.words))
        .into_any_element()
}

/// "5 hours" and "7 days" over the lists' usage columns.
fn column_titles(p: &SettingsPalette, provider: Option<&str>, manage_width: f32) -> Div {
    let title = |text: &'static str| {
        div()
            .w(px(WINDOW_WIDTH))
            .flex_shrink_0()
            .text_size(px(12.0))
            .text_color(hsla(p.muted))
            .child(tr_text(text))
    };
    h_flex()
        .flex_shrink_0()
        .gap(px(GAP))
        // As far from the edge as the row's Manage button and the card's own side.
        .pr(px(manage_width + GAP + ROW_PADDING_X - 1.0))
        // Grok Build has one limit, a week long.
        .child(match provider {
            Some("grok") => div().w(px(WINDOW_WIDTH)).flex_shrink_0(),
            _ => title("5 hours"),
        })
        .child(title("7 days"))
}

/// One window: what is used, when it starts over, and the bar.
fn usage_cell(p: &SettingsPalette, id: &str, window: &UsageWindow, named: bool) -> AnyElement {
    let used = window.used_percent.clamp(0.0, 100.0);
    let full = used >= 100.0;
    let percent = format!("{}%", used.round() as i64);
    let label = window.short_label();
    let tip = usage_tip(tr(&label), used, window.reset());
    v_flex()
        .id(SharedString::from(format!(
            "account-{id}-window-{}",
            window.id
        )))
        .w_full()
        .gap(px(5.0))
        .tooltip(tooltip_text(tip))
        .child(
            h_flex()
                .w_full()
                .gap(px(4.0))
                .items_center()
                .text_size(px(12.0))
                .line_height(px(15.0))
                .whitespace_nowrap()
                .when(named, |line| {
                    line.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(p.muted))
                            .child(label),
                    )
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(hsla(p.foreground))
                        .child(percent),
                )
                .child(div().flex_1())
                .children(reset_mark(p, window, full)),
        )
        .child(h_flex().w_full().child(usage_bar(p, used, 5.0)))
        .into_any_element()
}

/// "5h: 41% used, resets in 2h 14m", what one reads over a bar.
fn usage_tip(window: &str, used: f64, reset: Option<Reset>) -> String {
    let percent = (used.round() as i64).to_string();
    let (window, percent) = (("window", window), ("percent", percent.as_str()));
    match reset {
        None => tr_args("{window}: {percent}% used", &[window, percent]),
        Some(Reset::Now) => tr_args("{window}: {percent}% used, resets now", &[window, percent]),
        Some(Reset::In(time)) => tr_args(
            "{window}: {percent}% used, resets in {time}",
            &[window, percent, ("time", &time)],
        ),
        Some(Reset::At(day)) => tr_args(
            "{window}: {percent}% used, resets {day}",
            &[window, percent, ("day", &day)],
        ),
    }
}

/// The round arrow and when the window starts over, brighter while it is what one waits for.
pub(super) fn reset_mark(p: &SettingsPalette, window: &UsageWindow, bright: bool) -> Option<Div> {
    let ink = if bright { p.foreground } else { p.muted };
    window.reset_time().map(|time| {
        h_flex()
            .flex_shrink_0()
            .gap(px(4.0))
            .items_center()
            .text_color(hsla(ink))
            .child(settings_icon("modals/settings/refresh.svg", 11.0, ink))
            .child(time)
    })
}
