//! "Sign in to Claude once a year": the card above the Claude accounts (and after a sign-in), and the
//! wizard behind it, which gives every Claude account a one-year sign-in on all the user's computers.
//! What it all stands at comes from gxserver (`year_state.rs`).
//!
//! CDXC:AgentProviders 2026-12-28 DECISION:
//! User: "make sure to show this wizard thingy in place above where all the logged in claude accounts
//! are in settings, and to offer it when ppl log in (offer the wizard even if 1 account cuz it's easy
//! u know)". So the card stands above the accounts list, and on the screens right after a sign-in to
//! Claude, with one account too, until the user hides it.
//! SEE-ALSO: long_token.rs (one account's token), server/src/accounts/long_token/wizard.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ComputerDropdownLook, ComputerOption, ListItemStatus, ROW_PADDING_X, SizedButtonSize,
    SizedButtonVariant, computer_dropdown, settings_checkbox, settings_icon, settings_list_item,
    settings_list_item_wrapped, settings_list_item_wrapped_with_status, settings_section,
    settings_sized_button, settings_square_button, skeleton, waiting_words,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::super::cloud_boxes::CLAUDE_TOKENS_URL;
use super::computers::device_icon;
use super::data::{Account, AccountsState};
use super::hub_wizard::step_label;
use super::long_token::day;
use super::to_come::NO_CARD;
use super::widgets::{account_badge, account_text};
use super::year_state::{KEEP_NONE, Step, is_ready, year_card, year_use};
use super::{AccountsTab, Pane};
use ghostex_gx_protocol::year_sign_in::{
    YearAccount, YearAccountState, YearCheck, YearComputer, YearReach, YearSignInResult, YearUse,
    YearUseState,
};
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::HashMap;

type Press = Box<dyn Fn(&mut AccountsTab, &mut Window, &mut Context<AccountsTab>)>;

/// "Work", "Work and Personal", "Work, Personal and Agency".
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => tr_args("{a} and {b}", &[("a", &first.join(", ")), ("b", last)]),
    }
}

/// What a computer waits for that needs a newer Ghostex, in the notes of `year_computer_notes`.
const AFTER_UPDATE: &str = "Gets them after its Ghostex update";

/// The day most of the accounts end on, so only the others have to say theirs.
fn shared_day(accounts: &[&YearAccount]) -> Option<String> {
    let mut days: HashMap<String, usize> = HashMap::new();
    for account in accounts {
        if let Some(day) = day(account.ends_at.as_deref()) {
            *days.entry(day).or_default() += 1;
        }
    }
    days.into_iter()
        .max_by(|(a, times), (b, more)| times.cmp(more).then_with(|| b.cmp(a)))
        .map(|(day, _)| day)
}

/// What the card says while it offers one-year sign-ins on several computers.
const OFFER_ONE: &str =
    "Normal sign-ins end after about 30 days. Approve once for a year on all computers.";
const OFFER_SEVERAL: &str = "Normal sign-ins end after about 30 days. Approve each account once for a year on all computers.";

impl AccountsTab {
    fn year_button(
        &self,
        p: &SettingsPalette,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        primary: bool,
        press: Press,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_sized_button(
            p,
            id.into(),
            label,
            None,
            None,
            if primary {
                SizedButtonVariant::Primary
            } else {
                SizedButtonVariant::Outline
            },
            SizedButtonSize::Sm,
            self.year.held(cx),
            None,
            move |page: &mut Self, window, cx| press(page, window, cx),
            cx,
        )
    }

    fn year_step(step: Step) -> Press {
        Box::new(move |page, _window, cx| {
            page.year.show(step);
            page.select_pane(Pane::YearSignIn, cx);
            page.read_year(cx);
            cx.notify();
        })
    }

    /// How it stands, from an account's details.
    pub(super) fn open_year_overview(&mut self, cx: &mut Context<Self>) {
        self.year.show(Step::Done);
        self.select_pane(Pane::YearSignIn, cx);
        self.read_year(cx);
    }

    /// Asks gxserver for the wizard's `operation`.
    fn year_ask(params: Value) -> Press {
        Box::new(move |page, _window, cx| page.ask_year(params.clone(), cx))
    }

    /// Opens the wizard with these accounts to be approved again.
    fn year_approve_again(ids: Vec<String>) -> Press {
        Box::new(move |page, _window, cx| {
            page.year.show(Step::Choose);
            page.year.again = ids.iter().cloned().collect();
            page.select_pane(Pane::YearSignIn, cx);
            cx.notify();
        })
    }

    /// Goes on with the approvals that were left.
    fn year_go_on() -> Press {
        Box::new(move |page, _window, cx| {
            page.year.show(Step::Approve);
            page.select_pane(Pane::YearSignIn, cx);
            page.ask_year(json!({ "operation": "longTokenWizardAgain" }), cx);
        })
    }

    fn year_open_url(url: String) -> Press {
        Box::new(move |page, _window, cx| {
            post_store_message(
                &page.store,
                json!({ "type": "openExternalUrl", "url": url }),
                cx,
            )
        })
    }

    /// Whether this Claude account could get a one-year sign-in and has none.
    pub(super) fn offers_year(&self, id: &str) -> bool {
        self.year.answer.as_ref().is_some_and(|answer| {
            !answer.hidden
                && answer.current.is_none()
                && self.year.state(id) == YearAccountState::None
        })
    }

    /// The card above the Claude accounts: the offer, then how it stands.
    pub(super) fn render_year_card(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.client.read(cx).machine().is_some() {
            return None;
        }
        self.read_year(cx);
        let hide = self.hide_emails(cx);
        let answer = self.year.answer.as_ref()?;
        let accounts = self.year_accounts(data);
        let known: Vec<&YearAccount> = accounts
            .iter()
            .filter_map(|account| self.year.account(&account.id()))
            .collect();
        if known.is_empty() {
            return None;
        }
        let with = |wanted: fn(&YearAccount) -> bool| -> Vec<&YearAccount> {
            known.iter().copied().filter(|one| wanted(one)).collect()
        };
        let ready = with(|one| is_ready(&one.state));
        let soon = with(|one| is_ready(&one.state) && one.ends_soon);
        let ended = with(|one| one.state == YearAccountState::Ended);
        let names = |of: &[&YearAccount]| {
            let names: Vec<String> = accounts
                .iter()
                .filter(|account| of.iter().any(|one| one.account_id == account.id()))
                .map(|account| account_text(&account.shown_name(), hide))
                .collect();
            joined(&names)
        };
        let ids = |of: &[&YearAccount]| of.iter().map(|one| one.account_id.clone()).collect();
        let mut urgent = false;
        let mut chevron = false;
        let (title, detail, action, press): (String, String, &'static str, Press) =
            if answer.current.is_some() {
                let round = answer.round.len();
                let left = answer
                    .round
                    .iter()
                    .filter(|id| !is_ready(&self.year.state(id)))
                    .count();
                (
                    "Sign in to Claude once a year".into(),
                    tr_args(
                        "{done} of {count} approved. The rest waits for you.",
                        &[
                            ("done", &(round - left).to_string()),
                            ("count", &round.to_string()),
                        ],
                    ),
                    if answer.running { "Open" } else { "Go on…" },
                    if answer.running {
                        Self::year_step(Step::Approve)
                    } else {
                        Self::year_go_on()
                    },
                )
            } else if !ended.is_empty() {
                urgent = true;
                (
                    if ended.len() == 1 {
                        tr_args(
                            "{name}'s one-year sign-in ended",
                            &[("name", &names(&ended))],
                        )
                    } else {
                        tr_args(
                            "{count} one-year sign-ins ended",
                            &[("count", &ended.len().to_string())],
                        )
                    },
                    again_detail(ended.len()),
                    "Approve again…",
                    Self::year_approve_again(ids(&ended)),
                )
            } else if !soon.is_empty() {
                urgent = true;
                let day = shared_day(&soon).unwrap_or_default();
                (
                    if soon.len() == 1 {
                        tr_args(
                            "{name}'s one-year sign-in ends {day}",
                            &[("name", &names(&soon)), ("day", &day)],
                        )
                    } else {
                        tr_args("One-year sign-ins end {day}", &[("day", &day)])
                    },
                    again_detail(soon.len()),
                    "Approve again…",
                    Self::year_approve_again(ids(&soon)),
                )
            } else if !ready.is_empty() {
                chevron = true;
                let mut detail = vec![ready_words(ready.len(), known.len(), shared_day(&ready))];
                detail.extend(
                    self.year_computer_notes(false)
                        .into_iter()
                        .map(|(name, note)| {
                            let computer = [("computer", name.as_str())];
                            if note == AFTER_UPDATE {
                                tr_args("{computer} gets them after its Ghostex update.", &computer)
                            } else {
                                tr_args("{computer} gets them when it's on again.", &computer)
                            }
                        }),
                );
                (
                    "Signed in for a year".into(),
                    detail.join(" "),
                    "Manage",
                    Self::year_step(Step::Done),
                )
            } else if answer.hidden {
                return None;
            } else {
                (
                    "Sign in to Claude once a year".into(),
                    if known.len() == 1 && answer.computers.len() < 2 {
                        "Normal sign-ins end after about 30 days. Approve once and it lasts a year."
                    } else if known.len() == 1 {
                        OFFER_ONE
                    } else {
                        OFFER_SEVERAL
                    }
                    .into(),
                    "Set up…",
                    Self::year_step(Step::Choose),
                )
            };
        let detail = self.year.unread_reason().unwrap_or(detail);
        let offered = action == "Set up…";
        let open = settings_sized_button(
            p,
            SharedString::from("accounts-year-open"),
            action,
            None,
            chevron.then_some("modals/settings/chevron-right.svg"),
            if urgent {
                SizedButtonVariant::Primary
            } else {
                SizedButtonVariant::Outline
            },
            SizedButtonSize::Sm,
            self.year.held(cx),
            None,
            move |page: &mut Self, window, cx| press(page, window, cx),
            cx,
        );
        let hide = offered.then(|| {
            settings_square_button(
                p,
                "accounts-year-hide",
                "modals/settings/x.svg",
                None,
                SizedButtonVariant::Ghost,
                28.0,
                Some("Don't show this again".into()),
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.ask_year(json!({ "operation": "longTokenWizardHide" }), cx)
                },
                cx,
            )
        });
        let row = year_row(
            p,
            year_title(p, tr_text(title)),
            year_detail(p, tr_text(detail)),
            [Some(open), hide].into_iter().flatten().collect(),
        );
        settings_section(p, "", None, None, vec![row]).map(IntoElement::into_any_element)
    }

    /// Which card [`Self::render_year_card`] draws by the last answer.
    pub(super) fn year_card_now(&self, data: &AccountsState) -> usize {
        let Some(answer) = &self.year.answer else {
            return NO_CARD;
        };
        let accounts = self.year_accounts(data);
        let states = accounts
            .iter()
            .map(|account| self.year.state(&account.id()));
        let states: Vec<YearAccountState> = states.collect();
        year_card(answer.current.is_some(), answer.hidden, &states)
    }

    /// The card above the Claude accounts before its answer, in the size of the one it was the last
    /// time: `stands`, how the one-year sign-ins stand, else the offer of them.
    pub(super) fn year_card_to_come(
        &self,
        p: &SettingsPalette,
        stands: bool,
        accounts: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (detail, action) = match (stands, accounts) {
            (true, _) => ("", "Manage"),
            (false, 1) => (OFFER_ONE, "Set up…"),
            (false, _) => (OFFER_SEVERAL, "Set up…"),
        };
        let open = settings_sized_button(
            p,
            SharedString::from("accounts-year-to-come"),
            action,
            None,
            stands.then_some("modals/settings/chevron-right.svg"),
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            true,
            None,
            |_: &mut Self, _, _| {},
            cx,
        );
        let hide = (!stands).then(|| div().size(px(28.0)).into_any_element());
        let row = year_row(
            p,
            waiting_words(p, year_title(p, "-".into()), 208.0, 19.0),
            waiting_words(p, year_detail(p, tr_text(detail)), 320.0, 17.0),
            [skeleton(p, open).flex_shrink_0().into_any_element()]
                .into_iter()
                .chain(hide)
                .collect(),
        );
        settings_section(p, "", None, None, vec![row]).map(IntoElement::into_any_element)
    }

    /// The card on the screens right after a sign-in, while the account has no one-year sign-in.
    pub(super) fn render_year_card_after_sign_in(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if account.provider() != "claude" || account.user_disabled() {
            return None;
        }
        self.read_year(cx);
        if !self.offers_year(&account.id()) {
            return None;
        }
        self.render_year_card(p, data, cx)
    }

    /// The Claude accounts gxserver can set up, in the page's own order.
    fn year_accounts(&self, data: &AccountsState) -> Vec<Account> {
        data.listed("claude")
            .into_iter()
            .filter(|account| !account.usage_only() && !account.user_disabled())
            .filter(|account| self.year.account(&account.id()).is_some())
            .collect()
    }

    /// The computers that don't have everything yet, and what each waits for. `all` names the ones
    /// that need the user too.
    fn year_computer_notes(&self, all: bool) -> Vec<(String, String)> {
        let Some(answer) = &self.year.answer else {
            return Vec::new();
        };
        let mut notes = Vec::new();
        for computer in answer.computers.iter().filter(|computer| !computer.this) {
            let states: Vec<YearUseState> = answer
                .accounts
                .iter()
                .filter_map(|account| year_use(account, &computer.server_id))
                .map(|with| with.state.clone())
                .collect();
            let any = |state: YearUseState| states.contains(&state);
            let note = if any(YearUseState::Error) {
                all.then(|| "Something didn't work there. Open an account above to see it".into())
            } else if any(YearUseState::Older) {
                Some(AFTER_UPDATE.to_string())
            } else if any(YearUseState::Waiting) {
                match computer.reach {
                    YearReach::Older => Some(AFTER_UPDATE.to_string()),
                    YearReach::NoAccess => all.then(|| computer.detail.clone()).flatten(),
                    YearReach::On => all.then(|| "Gets them now".to_string()),
                    _ => Some("Gets them when it's on again".to_string()),
                }
            } else if any(YearUseState::Removing) {
                all.then(|| match computer.reach {
                    YearReach::On => "Gives them back now".to_string(),
                    _ => "Gives them back when it's on again".to_string(),
                })
            } else {
                None
            };
            notes.extend(note.map(|note| (computer.name.clone(), note)));
        }
        notes
    }

    pub(super) fn render_year_pane(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.read_year(cx);
        let accounts = self.year_accounts(data);
        let hide = self.hide_emails(cx);
        if self.year.answer.is_none() {
            return div()
                .px(px(4.0))
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .child(
                    self.year
                        .failed
                        .clone()
                        .unwrap_or_else(|| tr("Reading your accounts…").to_string()),
                )
                .into_any_element();
        }
        let body = match self.year.step {
            Step::Choose => self.render_year_choose(p, &accounts, hide, window, cx),
            Step::Approve => self.render_year_approve(p, &accounts, hide, cx),
            Step::Done => self.render_year_done(p, &accounts, hide, cx),
            Step::GoBack => self.render_year_go_back(p, &accounts, hide, cx),
            Step::Lost => self.render_year_lost(p, &accounts, hide, window, cx),
        };
        v_flex()
            .id("accounts-year-pane")
            .w_full()
            .gap(px(18.0))
            .children(body)
            .into_any_element()
    }

    fn year_heading(
        &self,
        p: &SettingsPalette,
        title: impl Into<SharedString>,
        step: Option<&str>,
        detail: impl Into<SharedString>,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .px(px(4.0))
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(10.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(18.0))
                            .line_height(px(24.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(tr_text(title)),
                    )
                    .children(step.map(|step| step_label(p, step))),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.5))
                    .text_color(hsla(p.muted))
                    .child(tr_text(detail)),
            )
            .into_any_element()
    }

    fn year_badge(&self, p: &SettingsPalette, account: &Account) -> AnyElement {
        div()
            .size(px(28.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0))
            .bg(hsla(p.foreground_alpha(0.07)))
            .text_color(hsla(p.foreground))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .child(account_badge(account))
            .into_any_element()
    }

    /// A row that ticks from anywhere on it.
    #[allow(clippy::too_many_arguments)]
    fn year_tick_row(
        &self,
        p: &SettingsPalette,
        id: SharedString,
        ticked: bool,
        lead: AnyElement,
        title: String,
        detail: String,
        note: Option<(String, bool)>,
        toggle: Option<Press>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let locked = toggle.is_none();
        h_flex()
            .id(id)
            .w_full()
            .min_h(px(52.0))
            .px(px(16.0))
            .py(px(9.0))
            .gap(px(12.0))
            .items_center()
            .when_some(toggle, |this, toggle| {
                this.cursor_pointer().on_click(cx.listener(
                    move |page, _: &ClickEvent, window, cx| {
                        toggle(page, window, cx);
                        cx.notify();
                    },
                ))
            })
            .child(settings_checkbox(p, ticked, locked))
            .child(lead)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.0))
                    .gap_y(px(2.0))
                    .when(!ticked, |this| this.opacity(0.6))
                    .child(
                        v_flex()
                            .flex_1()
                            .flex_basis(px(190.0))
                            .min_w_0()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .line_height(px(19.0))
                                    .text_color(hsla(p.foreground))
                                    .child(title),
                            )
                            .when(!detail.is_empty(), |this| {
                                this.child(
                                    div()
                                        .text_size(px(12.5))
                                        .line_height(px(17.0))
                                        .text_color(hsla(p.muted))
                                        // Not `tr_text`: an email's "+" is no hotkey.
                                        .child(tr(&detail).to_string()),
                                )
                            }),
                    )
                    .children(note.map(|(note, strong)| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(if strong { p.foreground } else { p.muted }))
                            .child(tr_text(note))
                    })),
            )
            .into_any_element()
    }

    fn year_device(&self, p: &SettingsPalette, name: &str) -> AnyElement {
        div()
            .size(px(28.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(settings_icon(device_icon(name), 18.0, p.muted))
            .into_any_element()
    }

    fn render_year_choose(
        &mut self,
        p: &SettingsPalette,
        accounts: &[Account],
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut to_approve: Vec<String> = Vec::new();
        let mut account_rows: Vec<AnyElement> = Vec::new();
        for account in accounts {
            let id = account.id();
            let has = is_ready(&self.year.state(&id)) && !self.year.again.contains(&id);
            let ticked = has || self.year.accounts.get(&id).copied().unwrap_or(true);
            if ticked && !has {
                to_approve.push(id.clone());
            }
            let until = self
                .year
                .account(&id)
                .and_then(|account| day(account.ends_at.as_deref()));
            let note = if has {
                Some((
                    until.map_or("Done already".into(), |day| {
                        tr_args("Until {day}", &[("day", &day)])
                    }),
                    false,
                ))
            } else if account.needs_sign_in() {
                Some(("Signed out, this fixes it".into(), true))
            } else if !account.eligible() {
                Some(("Stays by hand only".into(), false))
            } else {
                None
            };
            let row = self.year_tick_row(
                p,
                SharedString::from(format!("accounts-year-account-{id}")),
                ticked,
                self.year_badge(p, account),
                account_text(&account.shown_name(), hide),
                email_beside_name(account)
                    .map_or_else(String::new, |email| account_text(&email, hide)),
                note,
                (!has).then(|| -> Press {
                    Box::new(move |page, _window, _cx| {
                        page.year.accounts.insert(id.clone(), !ticked);
                    })
                }),
                cx,
            );
            account_rows.push(row);
        }
        let computers = self.year.known_computers();
        let computer_rows: Vec<AnyElement> = computers
            .iter()
            .map(|computer| {
                let detail = match computer.reach {
                    _ if computer.this => "This computer".to_string(),
                    YearReach::On => "On".to_string(),
                    YearReach::Older => {
                        "Needs a Ghostex update first, then gets them by itself.".to_string()
                    }
                    YearReach::NoAccess => computer.detail.clone().unwrap_or_default(),
                    _ => "Off now. Gets them by itself when it's on again.".to_string(),
                };
                let ticked = self.year.computer_ticked(computer);
                let id = computer.server_id.clone();
                self.year_tick_row(
                    p,
                    SharedString::from(format!("accounts-year-computer-{id}")),
                    ticked,
                    self.year_device(p, &computer.name),
                    computer.name.clone(),
                    detail,
                    None,
                    Some(Box::new(move |page, _window, _cx| {
                        page.year.computers.insert(id.clone(), !ticked);
                    })),
                    cx,
                )
            })
            .collect();
        let picked: Vec<&YearComputer> = computers
            .iter()
            .filter(|computer| self.year.computer_ticked(computer))
            .collect();
        let mut keep = self.year.kept();
        let kept = picked.iter().find(|computer| computer.server_id == keep);
        if kept.is_none() {
            keep = KEEP_NONE.to_string();
        }
        let mut options: Vec<ComputerOption> =
            picked.iter().map(|computer| option(computer)).collect();
        options.push(ComputerOption::choice(KEEP_NONE, tr("No computer")));
        let picker = computer_dropdown(
            p,
            "accounts-year-keep",
            options,
            &keep,
            ComputerDropdownLook::fixed(200.0),
            |page: &mut Self, picked, _window, cx| {
                page.year.keep = Some(picked);
                cx.notify();
            },
            window,
            cx,
        );
        let keep_detail = match kept {
            Some(computer) => tr_args(
                "claude.ai's connectors, Remote Control and exact usage keep working on {computer}. When a normal sign-in ends there, the one-year one takes over.",
                &[("computer", &computer.name)],
            ),
            None => tr("claude.ai's connectors and Remote Control stop everywhere. Usage shows only the 5-hour and weekly limits.").to_string(),
        };
        let stops = settings_list_item_wrapped_with_status(
            p,
            ListItemStatus::Warning,
            tr(if kept.is_some() && picked.len() > 1 {
                "What stops on the other computers"
            } else {
                "What stops with a one-year sign-in"
            }),
            div()
                .child(tr("claude.ai's own connectors (Slack, Gmail, Drive and others) and Remote Control. Connectors you set up in Ghostex keep working, and so do your chats, models and limits."))
                .into_any_element(),
            None,
        );
        let start = settings_sized_button(
            p,
            "accounts-year-start",
            match to_approve.len() {
                _ if self.year.changing => "Starting…".to_string(),
                0 => "Save".to_string(),
                1 => tr("Start with 1 approval").to_string(),
                count => tr_args(
                    "Start with {count} approvals",
                    &[("count", &count.to_string())],
                ),
            },
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            self.year.held(cx).or(picked.is_empty()),
            picked
                .is_empty()
                .then(|| "Pick at least one computer.".into()),
            {
                let params = json!({
                    "operation": "longTokenWizardStart",
                    "accounts": to_approve,
                    "computers": picked
                        .iter()
                        .map(|computer| computer.server_id.clone())
                        .collect::<Vec<_>>(),
                    "keep": keep,
                });
                move |page: &mut Self, _window, cx| page.ask_year(params.clone(), cx)
            },
            cx,
        );
        let one = accounts.len() == 1;
        let mut parts = vec![self.year_heading(
            p,
            "Sign in to Claude once a year",
            Some("Step 1 of 3"),
            if one {
                "You approve your account once in your browser. Ghostex does the rest, and chats that are running go on."
            } else {
                "You approve each account once in your browser. Ghostex does the rest on all your computers, and chats that are running go on."
            },
        )];
        parts.extend(
            settings_section(
                p,
                if one { "Account" } else { "Accounts" },
                None,
                None,
                account_rows,
            )
            .map(IntoElement::into_any_element),
        );
        if computers.len() > 1 {
            parts.extend(
                settings_section(p, "Computers", None, None, computer_rows)
                    .map(IntoElement::into_any_element),
            );
        }
        parts.extend(
            settings_section(
                p,
                "Before you start",
                None,
                None,
                vec![
                    settings_list_item_wrapped(
                        p,
                        tr("Keep the normal sign-in on"),
                        div().child(keep_detail).into_any_element(),
                        Some(picker),
                    ),
                    stops,
                ],
            )
            .map(IntoElement::into_any_element),
        );
        parts.push(self.year_footer(
            p,
            "You can go back to normal sign-ins at any time.",
            vec![start],
        ));
        parts
    }

    fn year_footer(&self, p: &SettingsPalette, text: &str, buttons: Vec<AnyElement>) -> AnyElement {
        let failed = self.year.failed.clone();
        let color = if failed.is_some() {
            p.foreground
        } else {
            p.muted
        };
        h_flex()
            .w_full()
            .px(px(4.0))
            .gap(px(12.0))
            .flex_wrap()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(220.0))
                    .text_size(px(12.5))
                    .line_height(px(17.5))
                    .text_color(hsla(color))
                    .child(failed.unwrap_or_else(|| tr(text).to_string())),
            )
            .child(
                h_flex()
                    .ml_auto()
                    .gap(px(8.0))
                    .items_center()
                    .children(buttons),
            )
            .into_any_element()
    }

    fn render_year_approve(
        &mut self,
        p: &SettingsPalette,
        accounts: &[Account],
        hide: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(answer) = self.year.answer.clone() else {
            return Vec::new();
        };
        let find = |id: &str| accounts.iter().find(|account| account.id() == id);
        let Some(account) = answer.current.as_deref().and_then(find) else {
            return Vec::new();
        };
        let id = account.id();
        let row = self.year.account(&id).cloned().unwrap_or_default();
        let name = account_text(&account.shown_name(), hide);
        let email = account_text(&account.email(), hide);
        let other = row
            .other
            .as_ref()
            .and_then(|other| find(other.account_id.as_deref()?));
        let ask = |operation: &str| Self::year_ask(json!({ "operation": operation }));
        let use_for =
            |id: String| Self::year_ask(json!({ "operation": "longTokenWizardUse", "id": id }));
        let skip = |page: &Self, cx: &mut Context<Self>| {
            page.year_button(
                p,
                "accounts-year-skip",
                "Skip",
                false,
                ask("longTokenWizardSkip"),
                cx,
            )
        };
        let again = |page: &Self, label: String, primary: bool, cx: &mut Context<Self>| {
            page.year_button(
                p,
                "accounts-year-again",
                label,
                primary,
                ask("longTokenWizardAgain"),
                cx,
            )
        };
        let mut warning = true;
        let (title, detail, buttons): (String, String, Vec<AnyElement>) = match &row.state {
            YearAccountState::Checking => {
                warning = false;
                (
                    tr_args("Checking {name}", &[("name", &name)]),
                    "Ghostex sends Claude one tiny message to see that it works and belongs to this account.".into(),
                    Vec::new(),
                )
            }
            YearAccountState::WrongAccount => match other {
                Some(other) => {
                    let other_name = account_text(&other.shown_name(), hide);
                    (
                        "That was another account".into(),
                        tr_args(
                            "You approved {other} instead of {name}. Nothing has changed yet.",
                            &[("other", &other_name), ("name", &name)],
                        ),
                        vec![
                            again(self, tr_args("Try {name} again", &[("name", &name)]), false, cx),
                            self.year_button(
                                p,
                                "accounts-year-use",
                                tr_args("Use it for {name}", &[("name", &other_name)]),
                                true,
                                use_for(other.id()),
                                cx,
                            ),
                        ],
                    )
                }
                None => (
                    "That was another account".into(),
                    tr_args(
                        "Your browser is signed in to an account that isn't in Ghostex. Nothing has changed. Switch to {email} on Claude's page, then try again.",
                        &[("email", &email)],
                    ),
                    vec![skip(self, cx), again(self, "Try again".into(), true, cx)],
                ),
            },
            YearAccountState::Confirm => (
                tr_args("Did you approve {name}?", &[("name", &name)]),
                tr_args(
                    "Ghostex can't tell which account it was. Say yes only if Claude's page showed {email}.",
                    &[("email", &email)],
                ),
                vec![
                    again(self, "No, try again".into(), false, cx),
                    self.year_button(
                        p,
                        "accounts-year-use",
                        tr_args("Yes, it was {name}", &[("name", &name)]),
                        true,
                        use_for(id.clone()),
                        cx,
                    ),
                ],
            ),
            YearAccountState::Failed => (
                match &row.detail {
                    Some(_) => tr_args("{name} isn't done", &[("name", &name)]),
                    None => "Claude didn't accept it".into(),
                },
                row.detail.clone().unwrap_or_else(|| {
                    tr_args(
                        "Nothing has changed for {name}. Try again, or skip it and come back later.",
                        &[("name", &name)],
                    )
                }),
                vec![skip(self, cx), again(self, "Try again".into(), true, cx)],
            ),
            YearAccountState::Approving => {
                warning = false;
                let mut buttons = vec![skip(self, cx)];
                let detail = match row.auth_url.clone() {
                    Some(url) => {
                        buttons.push(self.year_button(
                            p,
                            "accounts-year-open-page",
                            "Open the page again",
                            false,
                            Self::year_open_url(url),
                            cx,
                        ));
                        tr_args(
                            "Claude's page is open in your browser. Check that it shows {email}, then approve. If it shows another account, switch there first.",
                            &[("email", &email)],
                        )
                    }
                    None => "Claude's page opens in your browser in a moment.".into(),
                };
                (tr_args("Approve {name}", &[("name", &name)]), detail, buttons)
            }
            // Its turn, but nothing runs: stopped, or Ghostex was restarted.
            _ => {
                warning = false;
                (
                    tr_args("Approve {name}", &[("name", &name)]),
                    "Claude's page opens in your browser.".into(),
                    vec![
                        skip(self, cx),
                        again(self, "Open the page".into(), true, cx),
                    ],
                )
            }
        };
        let card = h_flex()
            .w_full()
            .p(px(16.0))
            .gap(px(12.0))
            .items_start()
            .child(if warning {
                div()
                    .size(px(28.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(settings_icon(
                        "modals/settings/alert-triangle.svg",
                        20.0,
                        if p.light {
                            gpui::rgb(0xb45309)
                        } else {
                            gpui::rgb(0xfcd34d)
                        },
                    ))
                    .into_any_element()
            } else {
                self.year_badge(p, account)
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .line_height(px(22.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(tr(&title).to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.5))
                            .text_color(hsla(p.muted))
                            .child(tr(&detail).to_string()),
                    )
                    .when(!buttons.is_empty(), |this| {
                        this.child(
                            h_flex()
                                .pt(px(8.0))
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(buttons),
                        )
                    }),
            )
            .into_any_element();
        let at = answer
            .round
            .iter()
            .position(|one| *one == id)
            .unwrap_or_default();
        let rows: Vec<AnyElement> = answer
            .round
            .iter()
            .filter_map(|one| Some((one, find(one)?)))
            .map(|(one, account)| {
                let turn = *one == id;
                let state = self.year.account(one).cloned().unwrap_or_default();
                let (status, said) = if turn && warning {
                    (ListItemStatus::Warning, "Not done".to_string())
                } else if turn {
                    (ListItemStatus::Neutral, "Now".to_string())
                } else if is_ready(&state.state) {
                    (
                        ListItemStatus::Success,
                        day(state.ends_at.as_deref()).map_or("Done".into(), |day| {
                            tr_args("Done, until {day}", &[("day", &day)])
                        }),
                    )
                } else {
                    (ListItemStatus::Neutral, "Up next".to_string())
                };
                settings_list_item(
                    p,
                    Some(status),
                    None,
                    account_text(&account.shown_name(), hide),
                    email_beside_name(account)
                        .map(|email| div().child(account_text(&email, hide)).into_any_element()),
                    Some(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(p.muted))
                            .child(tr_text(said))
                            .into_any_element(),
                    ),
                )
            })
            .collect();
        let many = answer.round.len() > 1;
        let stop = self.year_button(
            p,
            "accounts-year-stop",
            "Stop for now",
            false,
            Box::new(|page, _window, cx| {
                page.ask_year(json!({ "operation": "longTokenWizardStop" }), cx);
                page.leave_focused(cx);
            }),
            cx,
        );
        let mut parts = vec![self.year_heading(
            p,
            if many {
                tr_args(
                    "Account {number} of {count}",
                    &[
                        ("number", &(at + 1).to_string()),
                        ("count", &answer.round.len().to_string()),
                    ],
                )
            } else {
                "Approve in your browser".to_string()
            },
            Some("Step 2 of 3"),
            if many {
                "The next page opens by itself after each approval."
            } else {
                "One approval, and it lasts a year."
            },
        )];
        parts.extend(
            settings_section(p, "", None, None, vec![card]).map(IntoElement::into_any_element),
        );
        if many {
            parts.extend(
                settings_section(p, "All accounts", None, None, rows)
                    .map(IntoElement::into_any_element),
            );
        }
        parts.push(self.year_footer(
            p,
            if many {
                "Stop whenever you like and go on later. Accounts that are done stay done."
            } else {
                "Stop whenever you like and go on later."
            },
            vec![stop],
        ));
        parts
    }

    /// One calm line on the screen after the wizard: a mark, a name and, only when there is
    /// something to say, a note.
    fn year_line(
        &self,
        p: &SettingsPalette,
        ready: bool,
        name: impl Into<SharedString>,
        note: Option<SharedString>,
        trailing: Vec<AnyElement>,
    ) -> gpui::Div {
        let (icon, color) = if ready {
            let green = if p.light { 0x059669 } else { 0x34d399 };
            ("modals/settings/check.svg", gpui::rgb(green))
        } else {
            ("modals/settings/alarm.svg", p.muted)
        };
        h_flex()
            .w_full()
            .min_h(px(42.0))
            .px(px(16.0))
            .py(px(6.0))
            .gap(px(12.0))
            .items_center()
            .child(settings_icon(icon, 16.0, color))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_x(px(12.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .text_color(hsla(p.foreground))
                            .child(name.into()),
                    )
                    .children(note.map(|note| {
                        div()
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .text_color(hsla(p.muted))
                            .child(tr_text(note))
                    })),
            )
            .children(trailing)
    }

    /// One account after the wizard: its name, and its day only when it is not everyone's. A
    /// click opens what each computer has.
    fn render_year_done_account(
        &self,
        p: &SettingsPalette,
        account: &Account,
        everyone: Option<&str>,
        hide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let row = self.year.account(&id).cloned().unwrap_or_default();
        let open = self.year.open.as_deref() == Some(id.as_str());
        let ready = is_ready(&row.state);
        let until = day(row.ends_at.as_deref());
        let note = match &row.state {
            YearAccountState::Ready if until.is_none() => Some("End day not known".to_string()),
            YearAccountState::Ready if until.as_deref() != everyone || row.ends_soon => {
                until.map(|day| tr_args("Until {day}", &[("day", &day)]))
            }
            YearAccountState::Ready => None,
            YearAccountState::Ended => Some("No longer works".to_string()),
            _ => Some("Not approved yet".to_string()),
        };
        let approve = {
            let id = id.clone();
            move || Self::year_approve_again(vec![id.clone()])
        };
        let mut trailing = Vec::new();
        if !ready {
            trailing.push(self.year_button(
                p,
                format!("accounts-year-finish-{id}"),
                "Approve…",
                false,
                approve(),
                cx,
            ));
        }
        trailing.push(
            settings_icon(
                if open {
                    "modals/settings/chevron-down.svg"
                } else {
                    "modals/settings/chevron-right.svg"
                },
                14.0,
                p.muted,
            )
            .into_any_element(),
        );
        let hover = hsla(p.foreground_alpha(0.03));
        let press = id.clone();
        let line = self
            .year_line(
                p,
                ready,
                account_text(&account.shown_name(), hide),
                note.map(SharedString::from),
                trailing,
            )
            .id(SharedString::from(format!("accounts-year-done-{id}")))
            .cursor_pointer()
            .hover(move |this| this.bg(hover))
            .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                page.year.open =
                    (page.year.open.as_deref() != Some(press.as_str())).then(|| press.clone());
                cx.notify();
            }));
        let details = open.then(|| {
            let computers = self.year.known_computers();
            let rows = computers.iter().filter_map(|computer| {
                let with = year_use(&row, &computer.server_id)?;
                let said = match with.state {
                    YearUseState::OneYear => "One-year sign-in".to_string(),
                    YearUseState::StandsBy => {
                        "Normal sign-in, the one-year one steps in when it ends".to_string()
                    }
                    YearUseState::Changing => "Changes over when its chats are idle".to_string(),
                    YearUseState::Older => with
                        .detail
                        .clone()
                        .unwrap_or_else(|| "Waits for its Ghostex update".to_string()),
                    YearUseState::Error => with
                        .detail
                        .clone()
                        .unwrap_or_else(|| "It didn't work there".to_string()),
                    YearUseState::Waiting => match computer.reach {
                        YearReach::On => "Gets it now".to_string(),
                        YearReach::Older => "Waits for its Ghostex update".to_string(),
                        YearReach::NoAccess => computer.detail.clone().unwrap_or_default(),
                        _ => "Waits until it's on again".to_string(),
                    },
                    YearUseState::Removing => "Gives it back when it's on".to_string(),
                    _ => "Not set up".to_string(),
                };
                Some(
                    h_flex()
                        .w_full()
                        .gap(px(12.0))
                        .items_start()
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .child(
                            div()
                                .w(px(120.0))
                                .flex_shrink_0()
                                .text_color(hsla(p.foreground))
                                .child(computer.name.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(hsla(p.muted))
                                .child(tr_text(said)),
                        ),
                )
            });
            let email = email_beside_name(account).map(|email| account_text(&email, hide));
            let from = row
                .from
                .as_ref()
                .map(|from| tr_args("Approved on {computer}", &[("computer", from)]));
            let about: Vec<String> = email.into_iter().chain(from).collect();
            v_flex()
                .w_full()
                .pl(px(44.0))
                .pr(px(16.0))
                .pb(px(14.0))
                .gap(px(5.0))
                .when(!about.is_empty(), |this| {
                    this.child(
                        div()
                            .pb(px(3.0))
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .text_color(hsla(p.muted))
                            .child(about.join(" · ")),
                    )
                })
                .children(rows)
                .when(ready, |this| {
                    this.child(
                        h_flex()
                            .pt(px(7.0))
                            .gap(px(8.0))
                            .flex_wrap()
                            .child(self.year_button(
                                p,
                                "accounts-year-one-again",
                                "Approve again…",
                                false,
                                approve(),
                                cx,
                            ))
                            .child(self.year_button(
                                p,
                                "accounts-year-one-back",
                                "Back to normal sign-in…",
                                false,
                                {
                                    let id = id.clone();
                                    Box::new(move |page, _window, cx| {
                                        page.year.show(Step::GoBack);
                                        if let Some(answer) = &page.year.answer {
                                            page.year.accounts = answer
                                                .accounts
                                                .iter()
                                                .map(|one| {
                                                    (one.account_id.clone(), one.account_id == id)
                                                })
                                                .collect();
                                        }
                                        cx.notify();
                                    })
                                },
                                cx,
                            )),
                    )
                })
        });
        v_flex()
            .w_full()
            .child(line)
            .children(details)
            .into_any_element()
    }

    /// A quiet way out under the lists: words only, no box.
    fn year_quiet_link(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        label: &'static str,
        step: Step,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let press = Self::year_step(step);
        let hover = hsla(p.foreground);
        div()
            .id(id)
            .py(px(4.0))
            .text_size(px(12.5))
            .line_height(px(18.0))
            .text_color(hsla(p.muted))
            .cursor_pointer()
            .hover(move |this| this.text_color(hover))
            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| press(page, window, cx)))
            .child(tr_text(label))
            .into_any_element()
    }

    /// CDXC:AgentProviders 2026-12-28 DECISION: User, on the first drawing, where every account
    /// repeated the same computers: "improve this part, it's crowded now". So one line per
    /// account, the computers once for all of them, and a line says more only where it differs or
    /// waits; the rest opens on a click.
    fn render_year_done(
        &mut self,
        p: &SettingsPalette,
        accounts: &[Account],
        hide: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(answer) = self.year.answer.clone() else {
            return Vec::new();
        };
        let ready: Vec<&YearAccount> = accounts
            .iter()
            .filter_map(|account| {
                let id = account.id();
                answer.accounts.iter().find(|one| one.account_id == id)
            })
            .filter(|one| is_ready(&one.state))
            .collect();
        let (all, done) = (accounts.len(), ready.len());
        let everyone = shared_day(&ready);
        let count = all.to_string();
        let title = match (done == all, all) {
            (true, 1) => tr("1 account, signed in for a year").to_string(),
            (true, _) => tr_args(
                "{count} accounts, signed in for a year",
                &[("count", &count)],
            ),
            _ => tr_args(
                "{done} of {count}, signed in for a year",
                &[("done", &done.to_string()), ("count", &count)],
            ),
        };
        let account_rows: Vec<AnyElement> = accounts
            .iter()
            .map(|account| self.render_year_done_account(p, account, everyone.as_deref(), hide, cx))
            .collect();
        let notes = self.year_computer_notes(true);
        let set: Vec<String> = answer
            .computers
            .iter()
            .filter(|computer| computer.chosen)
            .map(|computer| computer.name.clone())
            .filter(|name| !notes.iter().any(|(noted, _)| noted == name))
            .collect();
        let mut computer_rows: Vec<AnyElement> = Vec::new();
        if !set.is_empty() {
            computer_rows.push(
                self.year_line(p, true, set.join(", "), None, Vec::new())
                    .into_any_element(),
            );
        }
        computer_rows.extend(notes.into_iter().map(|(name, note)| {
            let mut letters = note.chars();
            let note: String = letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(letters)
                .collect();
            self.year_line(p, false, name, Some(note.into()), Vec::new())
                .into_any_element()
        }));
        // Connected since, or left out.
        for computer in &answer.computers {
            if computer.chosen || still_has_one(&answer, &computer.server_id) {
                continue;
            }
            let add = self.year_button(
                p,
                format!("accounts-year-add-{}", computer.server_id),
                "Set up…",
                false,
                Self::year_step(Step::Choose),
                cx,
            );
            computer_rows.push(
                self.year_line(
                    p,
                    false,
                    computer.name.clone(),
                    Some("Not set up".into()),
                    vec![add],
                )
                .into_any_element(),
            );
        }
        let many = answer.computers.len() > 1;
        let mut parts = vec![self.year_heading(
            p,
            title,
            None,
            match everyone {
                Some(day) => tr_args(
                    "Until {day}. Ghostex reminds you a month before.",
                    &[("day", &day)],
                ),
                None => "Approve an account and it stays signed in for a year.".to_string(),
            },
        )];
        parts.extend(
            settings_section(p, "", None, None, account_rows).map(IntoElement::into_any_element),
        );
        if many {
            parts.extend(
                settings_section(p, "Computers", None, None, computer_rows)
                    .map(IntoElement::into_any_element),
            );
        }
        if let Some(failed) = self.year.failed.clone() {
            parts.push(
                div()
                    .px(px(4.0))
                    .text_size(px(12.5))
                    .line_height(px(17.5))
                    .text_color(hsla(p.foreground))
                    .child(failed)
                    .into_any_element(),
            );
        }
        parts.push(
            h_flex()
                .w_full()
                .px(px(4.0))
                .gap_x(px(20.0))
                .flex_wrap()
                .child(self.year_quiet_link(
                    p,
                    "accounts-year-back",
                    "Go back to normal sign-ins",
                    Step::GoBack,
                    cx,
                ))
                .when(many, |this| {
                    this.child(self.year_quiet_link(
                        p,
                        "accounts-year-lost",
                        "Lost a computer?",
                        Step::Lost,
                        cx,
                    ))
                })
                .into_any_element(),
        );
        parts
    }

    fn render_year_go_back(
        &mut self,
        p: &SettingsPalette,
        accounts: &[Account],
        hide: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut chosen: Vec<String> = Vec::new();
        let mut rows: Vec<AnyElement> = Vec::new();
        for account in accounts {
            let id = account.id();
            let Some(row) = self.year.account(&id).filter(|row| {
                matches!(row.state, YearAccountState::Ready | YearAccountState::Ended)
            }) else {
                continue;
            };
            let detail = self.year_way_back(row);
            let ticked = self.year.accounts.get(&id).copied().unwrap_or(true);
            if ticked {
                chosen.push(id.clone());
            }
            rows.push(self.year_tick_row(
                p,
                SharedString::from(format!("accounts-year-return-{id}")),
                ticked,
                self.year_badge(p, account),
                account_text(&account.shown_name(), hide),
                detail,
                None,
                Some(Box::new(move |page, _window, _cx| {
                    page.year.accounts.insert(id.clone(), !ticked);
                })),
                cx,
            ));
        }
        let cancel = self.year_button(
            p,
            "accounts-year-cancel",
            "Cancel",
            false,
            Self::year_step(Step::Done),
            cx,
        );
        let go = settings_sized_button(
            p,
            "accounts-year-go-back",
            if chosen.len() == 1 {
                tr("Go back for 1 account").to_string()
            } else {
                tr_args(
                    "Go back for {count} accounts",
                    &[("count", &chosen.len().to_string())],
                )
            },
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            self.year.held(cx).or(chosen.is_empty()),
            None,
            {
                let params = json!({ "operation": "longTokenBack", "accounts": chosen });
                move |page: &mut Self, _window, cx| page.ask_year(params.clone(), cx)
            },
            cx,
        );
        let mut parts = vec![self.year_heading(
            p,
            "Back to normal sign-ins",
            None,
            "Each computer kept its earlier sign-in, which works until about 30 days after it was made.",
        )];
        parts.extend(settings_section(p, "", None, None, rows).map(IntoElement::into_any_element));
        parts.push(self.year_footer(
            p,
            "Chats that are running go on and change over when they're idle.",
            vec![cancel, go],
        ));
        parts
    }

    /// What an account runs on after going back.
    fn year_way_back(&self, row: &YearAccount) -> String {
        let computers = self.year.known_computers();
        let kept = |with: &YearUse| {
            with.kept_until
                .as_deref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at > chrono::Utc::now())
        };
        let (mut back, mut over) = (Vec::new(), Vec::new());
        for computer in &computers {
            let Some(with) = year_use(row, &computer.server_id) else {
                continue;
            };
            match with.state {
                YearUseState::StandsBy | YearUseState::Changing => back.push(computer.name.clone()),
                YearUseState::OneYear if kept(with) => back.push(computer.name.clone()),
                YearUseState::OneYear => over.push(computer.name.clone()),
                _ => {}
            }
        }
        match (back.is_empty(), over.is_empty()) {
            (_, true) if back.len() > 1 => {
                "Its normal sign-in comes back at once on every computer".to_string()
            }
            (_, true) => "Its normal sign-in comes back at once".to_string(),
            (true, _) if over.len() > 1 => {
                "Its normal sign-in has ended, so you sign in again on each computer".to_string()
            }
            (true, _) => "Its normal sign-in has ended, so you sign in again".to_string(),
            _ => tr_args(
                "Its normal sign-in comes back at once on {computers}. You sign in again on {others}",
                &[("computers", &joined(&back)), ("others", &joined(&over))],
            ),
        }
    }

    fn render_year_lost(
        &mut self,
        p: &SettingsPalette,
        accounts: &[Account],
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let others: Vec<YearComputer> = self
            .year
            .known_computers()
            .into_iter()
            .filter(|computer| !computer.this)
            .collect();
        if others.is_empty() {
            return Vec::new();
        }
        // Nothing is picked beforehand: opening Claude's page takes the picked one out.
        let lost = others
            .iter()
            .find(|computer| Some(&computer.server_id) == self.year.lost.as_ref())
            .cloned();
        let mut options: Vec<ComputerOption> = others.iter().map(option).collect();
        if lost.is_none() {
            options.insert(0, ComputerOption::choice("", tr("Pick a computer")));
        }
        let picker = computer_dropdown(
            p,
            "accounts-year-lost-computer",
            options,
            lost.as_ref().map_or("", |lost| lost.server_id.as_str()),
            ComputerDropdownLook::fixed(180.0),
            |page: &mut Self, picked, _window, cx| {
                page.year.lost = Some(picked).filter(|id: &String| !id.is_empty());
                cx.notify();
            },
            window,
            cx,
        );
        let name = lost
            .as_ref()
            .map_or(tr("that computer"), |lost| lost.name.as_str());
        let opened = lost
            .as_ref()
            .is_some_and(|lost| self.year.taken_out.contains(&lost.server_id));
        let has: Vec<(&Account, YearAccount)> = accounts
            .iter()
            .filter_map(|account| Some((account, self.year.account(&account.id())?.clone())))
            .filter(|(_, row)| {
                matches!(row.state, YearAccountState::Ready | YearAccountState::Ended)
            })
            .collect();
        let checked = |wanted: YearCheck| -> Vec<String> {
            has.iter()
                .filter(|(_, row)| row.check.as_ref() == Some(&wanted))
                .map(|(account, _)| account_text(&account.shown_name(), hide))
                .collect()
        };
        let (stopped, works, unknown, asking) = (
            checked(YearCheck::Stopped),
            checked(YearCheck::Works),
            checked(YearCheck::Unknown),
            checked(YearCheck::Asking),
        );
        let mut said: Vec<String> = Vec::new();
        if !works.is_empty() {
            let names = joined(&works);
            let names = [("names", names.as_str())];
            said.push(if works.len() == 1 {
                tr_args(
                    "{names} still works. Delete it at Claude, then check again.",
                    &names,
                )
            } else {
                tr_args(
                    "{names} still work. Delete them at Claude, then check again.",
                    &names,
                )
            });
        }
        if !unknown.is_empty() {
            said.push(tr_args(
                "Claude couldn't be asked about {names}.",
                &[("names", &joined(&unknown))],
            ));
        }
        if !stopped.is_empty() {
            said.push(if stopped.len() == has.len() {
                tr("All of them stopped working.").to_string()
            } else {
                tr_args("{names} stopped working.", &[("names", &joined(&stopped))])
            });
        }
        let ids: Vec<String> = has.iter().map(|(account, _)| account.id()).collect();
        let count = has.len();
        let delete_detail = if !asking.is_empty() {
            tr("Asking Claude whether the old ones stopped working…").to_string()
        } else if !said.is_empty() {
            said.join(" ")
        } else {
            match (&lost, count) {
                (None, _) => tr("Delete the Claude Code sign-ins of each account on Claude's page. Ghostex then checks that the old ones really stopped working.").to_string(),
                (Some(lost), 1) => tr_args(
                    "{computer} had 1 account. Delete its Claude Code sign-ins on Claude's page. Ghostex then checks that the old ones really stopped working.",
                    &[("computer", &lost.name)],
                ),
                (Some(lost), _) => tr_args(
                    "{computer} had {count} accounts. Delete the Claude Code sign-ins of each one on Claude's page. Ghostex then checks that the old ones really stopped working.",
                    &[("computer", &lost.name), ("count", &count.to_string())],
                ),
            }
        };
        let open = {
            let id = lost.as_ref().map(|lost| lost.server_id.clone());
            settings_sized_button(
                p,
                "accounts-year-claude",
                "Open Claude's page",
                None,
                None,
                if opened {
                    SizedButtonVariant::Outline
                } else {
                    SizedButtonVariant::Primary
                },
                SizedButtonSize::Sm,
                self.year.held(cx).or(id.is_none()),
                id.is_none().then(|| "Pick the computer first.".into()),
                move |page: &mut Self, window, cx| {
                    let Some(id) = id.clone() else {
                        return;
                    };
                    if page.year.taken_out.insert(id.clone()) {
                        page.ask_year(json!({ "operation": "longTokenLost", "serverId": id }), cx);
                    }
                    Self::year_open_url(CLAUDE_TOKENS_URL.to_string())(page, window, cx);
                },
                cx,
            )
        };
        let check = opened.then(|| {
            self.year_button(
                p,
                "accounts-year-check",
                "Check now",
                true,
                Self::year_ask(json!({ "operation": "longTokenCheck" })),
                cx,
            )
        });
        let again = self.year_button(
            p,
            "accounts-year-renew",
            "Approve again…",
            false,
            Self::year_approve_again(ids),
            cx,
        );
        let step = |title: &'static str, detail: String, trailing: AnyElement| {
            settings_list_item_wrapped(
                p,
                tr(title),
                div().child(detail).into_any_element(),
                Some(trailing),
            )
        };
        let mut parts = vec![self.year_heading(
            p,
            "A computer is lost or sold",
            None,
            "Only Claude can shut a computer out for good. Ghostex takes you there and then sets up the others again.",
        )];
        parts.extend(
            settings_section(
                p,
                "",
                None,
                None,
                vec![
                    step(
                        "Which computer is gone?",
                        tr_args(
                            "Ghostex stops sending anything to {computer} and tells it to drop them if it ever comes back.",
                            &[("computer", name)],
                        ),
                        picker,
                    ),
                    step(
                        "Delete the sign-ins at Claude",
                        delete_detail,
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(open)
                            .children(check)
                            .into_any_element(),
                    ),
                    step(
                        "Approve your accounts again",
                        if count == 1 {
                            tr("Deleting stops your other computers too. After 1 approval they get new sign-ins by themselves.").to_string()
                        } else {
                            tr_args(
                                "Deleting stops your other computers too. After {count} approvals they get new sign-ins by themselves.",
                                &[("count", &count.to_string())],
                            )
                        },
                        again,
                    ),
                ],
            )
            .map(IntoElement::into_any_element),
        );
        if let Some(failed) = self.year.failed.clone() {
            parts.push(
                div()
                    .px(px(4.0))
                    .text_size(px(12.5))
                    .text_color(hsla(p.foreground))
                    .child(failed)
                    .into_any_element(),
            );
        }
        parts
    }
}

/// An account without a name of its own is shown by its email, which then isn't said twice.
fn email_beside_name(account: &Account) -> Option<String> {
    let email = account.email();
    (!email.is_empty() && email != account.shown_name()).then_some(email)
}

/// Whether something is still going on with the computer, so the last screen has a line for it.
fn still_has_one(answer: &YearSignInResult, server_id: &str) -> bool {
    answer
        .accounts
        .iter()
        .filter_map(|account| year_use(account, server_id))
        .any(|with| with.state != YearUseState::Off)
}

fn again_detail(accounts: usize) -> String {
    if accounts == 1 {
        return tr("Approve it again and all computers are set for another year.").to_string();
    }
    tr_args(
        "Approve your {count} accounts again and all computers are set for another year.",
        &[("count", &accounts.to_string())],
    )
}

fn year_title(p: &SettingsPalette, title: SharedString) -> Div {
    div()
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(px(19.0))
        .text_color(hsla(p.foreground))
        .child(title)
}

fn year_detail(p: &SettingsPalette, detail: SharedString) -> Div {
    div()
        .min_h(px(17.0))
        .text_size(px(12.5))
        .line_height(px(17.0))
        .text_color(hsla(p.muted))
        .child(detail)
}

/// The card's row: its key, a title over a quiet line, and what can be done.
fn year_row(
    p: &SettingsPalette,
    title: impl IntoElement,
    detail: impl IntoElement,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    h_flex()
        .id("accounts-year-row")
        .w_full()
        .px(px(ROW_PADDING_X))
        .py(px(13.0))
        .gap(px(14.0))
        .items_center()
        .child(
            div()
                .size(px(28.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(settings_icon("modals/settings/key.svg", 18.0, p.muted)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(title)
                .child(detail),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap(px(4.0))
                .items_center()
                .children(buttons),
        )
        .into_any_element()
}

/// "2 of 3 accounts, until 28 Dec 2027.": how many of the `known` accounts are signed in for a year,
/// and the day most of them end on.
fn ready_words(ready: usize, known: usize, until: Option<String>) -> String {
    let (done, count) = (ready.to_string(), known.to_string());
    let day = until.as_deref().unwrap_or_default();
    match (until.is_some(), ready == known, known) {
        (true, true, 1) => tr_args("1 account, until {day}.", &[("day", day)]),
        (true, true, _) => tr_args(
            "{count} accounts, until {day}.",
            &[("count", &count), ("day", day)],
        ),
        (true, false, _) => tr_args(
            "{done} of {count} accounts, until {day}.",
            &[("done", &done), ("count", &count), ("day", day)],
        ),
        (false, true, 1) => tr("1 account.").to_string(),
        (false, true, _) => tr_args("{count} accounts.", &[("count", &count)]),
        (false, false, _) => tr_args(
            "{done} of {count} accounts.",
            &[("done", &done), ("count", &count)],
        ),
    }
}

fn option(computer: &YearComputer) -> ComputerOption {
    ComputerOption {
        id: computer.server_id.clone(),
        name: computer.name.clone(),
        icon: Some(ComputerGlyph::bare(device_icon(&computer.name))),
        this_computer: computer.this,
        unavailable: None,
    }
}
