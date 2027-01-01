//! The frame of Settings › Accounts: its title row, the page's groups in order (what needs you, each
//! agent's accounts, which account gets used, More), the pages behind More, and the focused pane
//! every task opens in (Add account's agent picker, a sign-in, an account's page, the receipt after
//! a sign-in), with a Back button above it.
//!
//! CDXC:Settings 2026-12-12 DECISION:
//! User, on the Accounts design review (W1: Q1 "Agent first", Q2 "Focused pane", Q3 "Install and open", Q4 "Automatically", Q7 "Both windows", Q8 "Focused details"; "yo please take over my accounts page ... let's tackle all the main user flows that are common and make those super easy and intuitive", then "implement pls" on the final walkthrough). Add account (and an empty page) starts with picking the agent; every task (signing in, an account's page, the result of a sign-in) takes the whole page in a focused pane with a way back; a missing Claude Swap or Codex Swap is one Install & sign in that opens the browser once it is ready; a new account starts on Automatically and its receipt can change that before leaving.
//! CDXC:Settings 2026-12-28 DECISION:
//! User: "Accounts: I don't like the layout there ... Organize also by user intent, like what the user intends to do on the page, for example, and keep the information visible for him and clear". From the drawings they picked layout A, "One page" instead of the Overview / Rules / Privacy / Tools / Hubs tabs, and the new account page (editor.rs). The two rules people change stand on the page, the rare things are rows under More that open a page of their own. Supersedes the tabs of 2026-12-12 and the ⋯ menu beside Add account.
//! SEE-ALSO: apps/mobile/app/src/accounts/AccountsScreen.tsx (the phone's Accounts screen).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    RoomSide, SizedButtonSize, SizedButtonVariant, room_for, settings_icon, settings_section,
    settings_sized_button, settings_square_button, unread_line,
};
use super::super::super::page::TITLE_ROW_HEIGHT;
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState, provider_label};
use super::rows::Listed;
use super::to_come::{NO_CARD, STANDS, ToCome, YEAR_CARD};
use super::widgets::{account_logo, account_text};
use super::{AccountsTab, Pane};
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The page shown while no focused pane is open: Accounts itself, or one behind its More rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountsView {
    Overview,
    Rules,
    Privacy,
    Tools,
    Hubs,
}

impl AccountsView {
    /// The page's title, which is also the name of the row that opens it.
    pub(super) fn title(self) -> &'static str {
        match self {
            AccountsView::Overview => "Accounts",
            AccountsView::Rules => "More rules",
            AccountsView::Privacy => "What Ghostex reads",
            AccountsView::Tools => "Claude Swap and Codex Swap",
            AccountsView::Hubs => "Hubs",
        }
    }
}

impl AccountsTab {
    /// The pages offered: Rules, Tools and Hubs only while Ghostex may read the Claude and Codex
    /// sign-ins (Don't allow leaves the usage-only meters and What Ghostex reads).
    pub(crate) fn offered_views(&self, cx: &gpui::App) -> Vec<AccountsView> {
        if self.sign_ins_denied(cx) {
            vec![AccountsView::Overview, AccountsView::Privacy]
        } else {
            vec![
                AccountsView::Overview,
                AccountsView::Rules,
                AccountsView::Privacy,
                AccountsView::Tools,
                AccountsView::Hubs,
            ]
        }
    }

    pub(super) fn reset_navigation(&mut self, cx: &mut Context<Self>) {
        self.change_access = false;
        self.sign_ins_details = false;
        self.grok_login_remove = false;
        self.settled.forget();
        self.sign_in_rows.clear();
        self.open_menu = None;
        self.store.update(cx, |store, cx| {
            if store.is_searching() {
                store.set_search_query(String::new(), cx);
            }
            store
                .scroll_handle(super::SettingsTabId::Accounts)
                .set_offset(Default::default());
        });
    }

    pub(super) fn show_view(&mut self, view: AccountsView, cx: &mut Context<Self>) {
        self.reset_navigation(cx);
        self.view = view;
        self.pane = None;
        cx.notify();
    }

    /// The page's title row: its name (unless the window draws it, computer_title.rs), when usage
    /// was read, Refresh and Add account. A page behind More has Back and its own title. Why
    /// something couldn't be read stands beside the title, where it moves nothing.
    pub(crate) fn render_toolbar(
        &mut self,
        p: &SettingsPalette,
        fresh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let view = if self.offered_views(cx).contains(&self.view) {
            self.view
        } else {
            AccountsView::Overview
        };
        let title = div()
            .flex_1()
            .min_w_0()
            .text_size(px(20.0))
            .line_height(px(26.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(p.foreground))
            .child(tr_text(view.title()));
        let unread = self.unread_line(p, cx);
        if view != AccountsView::Overview {
            let back = settings_sized_button(
                p,
                "accounts-view-back",
                "Back to accounts",
                Some("modals/settings/arrow-left.svg"),
                None,
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| page.show_view(AccountsView::Overview, cx),
                cx,
            );
            return v_flex()
                .id("accounts-toolbar")
                .w_full()
                .gap(px(12.0))
                .child(h_flex().child(back))
                .child(h_flex().w_full().child(beside_title(Some(title), unread)))
                .into_any_element();
        }
        let titled = super::super::super::computer_title::draws_title(
            self.store.read(cx),
            super::super::super::model::SettingsTabId::Accounts,
        );
        let connected = self.client.read(cx).connected(cx);
        let mut buttons = Vec::new();
        if fresh {
            // With no account the page is Add account's first step, so its rows are not there yet.
            buttons.push(settings_sized_button(
                p,
                "accounts-privacy",
                AccountsView::Privacy.title(),
                Some("modals/settings/shield.svg"),
                None,
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _, cx| page.show_view(AccountsView::Privacy, cx),
                cx,
            ));
        } else if connected {
            // Its Try again reads usage again too.
            if unread.is_none() {
                buttons.push(self.render_refresh(p, "accounts-overview-refresh", None, cx));
            }
            if !self.sign_ins_denied(cx) {
                buttons.push(settings_sized_button(
                    p,
                    "accounts-add-account",
                    "Add account",
                    Some("modals/settings/plus.svg"),
                    None,
                    SizedButtonVariant::Primary,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    |page: &mut Self, _window, cx| page.open_add_wizard(cx),
                    cx,
                ));
            }
        }
        h_flex()
            .id("accounts-toolbar")
            .w_full()
            .min_h(px(TITLE_ROW_HEIGHT))
            .px(px(2.0))
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .child(beside_title((!titled).then_some(title), unread))
            .children(buttons)
            .into_any_element()
    }

    /// Why the accounts, or the one-year sign-ins above them, couldn't be read, with Try again.
    fn unread_line(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        const ID: &str = "accounts-unread";
        let client = self.client.read(cx);
        if !client.connected(cx) {
            return None;
        }
        if !client.error.is_empty() {
            let (why, again) = (why_unread(&client.error), client.refreshing);
            let read = |page: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                page.account_request(json!({ "operation": "list", "refresh": true }), None, cx)
            };
            return Some(unread_line(p, ID, why, again, read, cx));
        }
        let why = self.year_unread()?;
        let read = |page: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            page.ask_year(json!({ "operation": "longTokenWizard" }), cx)
        };
        Some(unread_line(p, ID, &why, false, read, cx))
    }

    /// The card about one-year sign-ins above the Claude accounts, or its skeleton in the size it had
    /// the last time. A card that comes without a place shows the next time.
    fn render_year_place(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        read: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.client.read(cx).machine().is_some() {
            return None;
        }
        let last = self.last_rows(YEAR_CARD, NO_CARD, cx);
        let card = self.render_year_card(p, data, cx).filter(|_| read);
        let waits = !read || self.waits_for_year();
        let expected = card.is_some() || (waits && last != NO_CARD);
        if let Some(now) = self.year_card_now(data).filter(|_| !waits) {
            let store = self.store.clone();
            store.update(cx, |store, cx| store.remember_rows(YEAR_CARD, now, cx));
        }
        if !self.settled.year_has_place(expected) {
            return None;
        }
        let accounts = data.registered("claude").len();
        if card.is_none() && waits {
            return self.year_card_to_come(p, last == STANDS, accounts, cx);
        }
        card
    }

    /// When usage was last read, `of` one account or of any, and the button that reads it again.
    pub(super) fn render_refresh(
        &self,
        p: &SettingsPalette,
        id: &'static str,
        of: Option<&Account>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (busy, refreshing, failed, updated) = {
            let client = self.client.read(cx);
            let updated = client
                .data
                .clone()
                .unwrap_or_else(|| self.sidebar_accounts(cx))
                .accounts()
                .into_iter()
                .filter(|account| of.is_none_or(|of| of.id() == account.id()))
                .filter_map(|account| {
                    let at = account.raw["usageUpdatedAt"].as_str()?;
                    chrono::DateTime::parse_from_rfc3339(at).ok()
                })
                .max();
            let failed = client.data.is_some() && !client.error.is_empty();
            // The way to try again doesn't wait for the page's first read.
            let busy = client.busy && client.answered;
            (busy, client.refreshing, failed, updated)
        };
        const REFRESHING: &str = "Refreshing…";
        // Where the reading's age stands; the reason is at the end of the page.
        const FAILED: &str = "Couldn't read them";
        let shown = if refreshing {
            Some(REFRESHING.to_string())
        } else if failed {
            Some(FAILED.to_string())
        } else {
            updated.map(updated_words)
        };
        let words = |words: String| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .whitespace_nowrap()
                .child(tr_text(words))
                .into_any_element()
        };
        let others = [
            REFRESHING.to_string(),
            FAILED.to_string(),
            tr("Updated just now").to_string(),
            tr_args("Updated {count} min ago", &[("count", "59")]),
        ];
        h_flex()
            .flex_shrink_0()
            .gap(px(8.0))
            .items_center()
            .child(room_for(
                RoomSide::End,
                shown.map(words),
                others.map(words).into(),
            ))
            .child(settings_square_button(
                p,
                id,
                "modals/settings/refresh.svg",
                None,
                SizedButtonVariant::Outline,
                28.0,
                Some("Read usage again".into()),
                busy || refreshing,
                None,
                |page: &mut Self, _window, cx| {
                    page.account_request(json!({ "operation": "list", "refresh": true }), None, cx)
                },
                cx,
            ))
            .into_any_element()
    }

    /// The frame of a focused pane: Back to accounts over the pane's own card.
    pub(crate) fn render_focused(
        &mut self,
        p: &SettingsPalette,
        back: Option<(SharedString, Pane)>,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = matches!(
            self.pane,
            Some(
                Pane::Hub(_)
                    | Pane::HubAccount(_)
                    | Pane::AddHub
                    | Pane::SetUpHub
                    | Pane::HubWizard
                    | Pane::AddWizard
                    | Pane::Add(_)
                    | Pane::AddUsage(_)
                    | Pane::Added(_)
            )
        );
        let (label, target) = match back {
            Some((label, pane)) => (label, Some(pane)),
            None => ("Back to accounts".into(), None),
        };
        // Before the first answer nothing else on the page could say it.
        let unread = (self.never_read(cx))
            .then(|| self.unread_line(p, cx))
            .flatten();
        let back = settings_sized_button(
            p,
            "accounts-focused-back",
            label,
            Some("modals/settings/arrow-left.svg"),
            None,
            SizedButtonVariant::Ghost,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| match target.clone() {
                Some(pane) => page.select_pane(pane, cx),
                None => page.leave_focused(cx),
            },
            cx,
        );
        v_flex()
            .id("accounts-focused")
            .w_full()
            .gap(px(8.0))
            .child(
                h_flex()
                    .w_full()
                    .child(beside_title(Some(div().child(back)), unread)),
            )
            .child(
                div()
                    .w_full()
                    .when(card, |outer| {
                        outer
                            .rounded(px(MODAL_RADIUS_SECTION))
                            .border_1()
                            .border_color(hsla(p.hairline))
                            .bg(hsla(p.raised))
                    })
                    .child(body),
            )
            .into_any_element()
    }

    /// Back to accounts: the page the user was on, with the focused pane closed. A sign-in that is
    /// still waiting in the browser keeps going and stands in Needs you to resume.
    pub(crate) fn leave_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(Pane::Account(id) | Pane::SignIns(id)) = self.pane.clone() {
            self.commit_editor(&id, cx);
            self.editors.remove(&id);
        }
        self.leave_token_pane();
        self.reset_navigation(cx);
        self.install_then_sign_in.clear();
        self.leave_cli_login_step(cx);
        self.pane = None;
        self.open_menu = None;
        cx.notify();
    }

    /// The focused pane: the task the user opened, the whole page wide, under Back.
    pub(crate) fn render_focused_pane(
        &mut self,
        p: &SettingsPalette,
        pane: Pane,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut back: Option<(SharedString, Pane)> = None;
        let body = match &pane {
            Pane::Account(id) => match data.accounts().into_iter().find(|a| a.id() == *id) {
                Some(account) if account.usage_only() => {
                    self.render_usage_account_detail(p, &account, window, cx)
                }
                Some(account) => {
                    let year = self
                        .connected
                        .as_ref()
                        .is_some_and(|(shown, _)| shown == id)
                        .then(|| self.render_year_card_after_sign_in(p, &account, data, cx))
                        .flatten();
                    let detail = self.render_account_detail(p, &account, window, cx);
                    match year {
                        Some(year) => v_flex()
                            .w_full()
                            .gap(px(14.0))
                            .child(year)
                            .child(detail)
                            .into_any_element(),
                        None => detail,
                    }
                }
                None => div().into_any_element(),
            },
            Pane::Added(id) => match data.accounts().into_iter().find(|a| a.id() == *id) {
                Some(account) => self.render_added(p, &account, data, window, cx),
                None => div().into_any_element(),
            },
            Pane::Add(provider) => {
                if self.add_wizard_step_two {
                    back = Some(("Back".into(), Pane::AddWizard));
                }
                self.render_add_step(p, provider, data, window, cx)
            }
            Pane::SignIns(id) => match data.accounts().into_iter().find(|a| a.id() == *id) {
                Some(account) => {
                    let name = account_text(&account.shown_name(), self.hide_emails(cx));
                    back = Some((
                        tr_args("Back to {page}", &[("page", &name)]).into(),
                        Pane::Account(id.clone()),
                    ));
                    let accounts = data.registered(&account.provider());
                    self.render_sign_ins_pane(p, &account, &accounts, window, cx)
                }
                None => div().into_any_element(),
            },
            Pane::Token(id) => match data.accounts().into_iter().find(|a| a.id() == *id) {
                Some(account) => {
                    back = Some(("Back to sign-ins".into(), Pane::SignIns(id.clone())));
                    self.render_token_pane(p, &account, window, cx)
                }
                None => div().into_any_element(),
            },
            Pane::AddWizard => self.render_add_wizard_pane(p, data, cx),
            Pane::AddUsage(provider) => {
                if self.add_wizard_step_two {
                    back = Some(("Back".into(), Pane::AddWizard));
                }
                self.render_cli_login_step(p, provider, window, cx)
            }
            Pane::AddHub => {
                if self.hub_wizard_step_two {
                    back = Some(("Back".into(), Pane::HubWizard));
                }
                self.render_add_hub_pane(p, window, cx)
            }
            Pane::SetUpHub => {
                if self.hub_wizard_step_two {
                    back = Some(("Back".into(), Pane::HubWizard));
                }
                self.render_hub_setup_pane(p, window, cx)
            }
            Pane::HubWizard => self.render_hub_wizard_pane(p, cx),
            Pane::YearSignIn => self.render_year_pane(p, data, window, cx),
            Pane::Hub(id) => match data.hub(id) {
                Some(hub) => self.render_hub_pane(p, &hub, window, cx),
                None => div().into_any_element(),
            },
            Pane::HubAccount(id) => match data.hub_account(id) {
                Some((hub, account)) => {
                    back = Some(("Back to the hub".into(), Pane::Hub(hub.id())));
                    self.render_hub_account_pane(p, &hub, &account, window, cx)
                }
                None => div().into_any_element(),
            },
            Pane::GrokLogin(id) => self.render_grok_login_pane(p, id, window, cx),
            Pane::Rules(provider) => self.render_rules_pane(p, provider, data, window, cx),
        };
        self.render_focused(p, back, body, cx)
    }

    /// Don't allow is chosen: the page says so, with the way back to the choice.
    pub(crate) fn render_access_off_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let review = settings_sized_button(
            p,
            "accounts-review-access",
            "Review access",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.show_view(AccountsView::Privacy, cx),
            cx,
        );
        settings_section(
            p,
            "",
            None,
            None,
            vec![super::super::super::fields::settings_list_item(
                p,
                None,
                Some(settings_icon("modals/settings/shield.svg", 16.0, p.muted).into_any_element()),
                tr("Saved accounts are off"),
                Some(
                    div()
                        .child(tr(
                            "Claude and Codex sign-ins are hidden. Other usage meters still work.",
                        ))
                        .into_any_element(),
                ),
                Some(review),
            )],
        )
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().into_any_element())
    }

    /// Accounts itself: what needs you, each agent's accounts, which account gets used, then More.
    /// `to_come`: the page was never read, `data` is what the sidebar knows, and that many rows are
    /// still to come.
    pub(super) fn render_overview(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        to_come: Option<ToCome>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        let mut sections: Vec<(String, AnyElement)> = Vec::new();
        let chats = self.sign_in_providers(cx);
        let usage: Vec<Account> = data
            .usage_providers()
            .iter()
            .flat_map(|provider| self.settled.in_order(data.listed(provider)))
            .collect();
        let read = to_come.is_none();
        let to_come = to_come.unwrap_or_default();
        let empty = to_come.is_empty()
            && usage.is_empty()
            && chats
                .iter()
                .all(|provider| data.listed(provider).is_empty());
        sections.extend(
            self.render_needs_you(p, data, to_come.needs_you, window, cx)
                .map(|needs| ("accounts-needs-you".to_string(), needs)),
        );
        // Nothing saved yet: the page lands on Add account's first step (Q1 "Agent first").
        if empty && !self.sign_ins_denied(cx) && data.hubs().is_none_or(|hubs| hubs.is_empty()) {
            let pick = self.render_add_wizard_pane(p, data, cx);
            sections.push((
                "accounts-choose-agent".into(),
                div()
                    .w_full()
                    .rounded(px(MODAL_RADIUS_SECTION))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.raised))
                    .child(pick)
                    .into_any_element(),
            ));
            sections.extend(
                self.render_grok_logins(p, cx)
                    .map(|logins| ("accounts-grok-page".to_string(), logins)),
            );
            return sections;
        }
        for provider in chats.iter().copied() {
            let accounts = self.settled.in_order(data.listed(provider));
            let list = Listed {
                accounts: &accounts,
                to_come: to_come.of(provider),
            };
            let year = (provider == "claude" && !(accounts.is_empty() && list.to_come == 0))
                .then(|| self.render_year_place(p, data, read, cx))
                .flatten();
            sections.extend(
                self.render_account_list(p, Some(provider), list, year, window, cx)
                    .map(|list| (format!("accounts-{provider}"), list)),
            );
            if !read {
                self.settled.drew(&accounts);
            }
        }
        let list = Listed {
            accounts: &usage,
            to_come: to_come.others,
        };
        sections.extend(
            self.render_account_list(p, None, list, None, window, cx)
                .map(|list| ("accounts-usage-only".to_string(), list)),
        );
        if !read {
            self.settled.drew(&usage);
        }
        let agents: Vec<&'static str> = chats
            .iter()
            .copied()
            .filter(|provider| !data.registered(provider).is_empty() || to_come.saved(provider))
            .collect();
        sections.extend(
            self.render_grok_logins(p, cx)
                .map(|logins| ("accounts-grok-page".to_string(), logins)),
        );
        sections.extend(
            self.render_which_account(p, data, &agents, window, cx)
                .map(|rules| ("accounts-which".to_string(), rules)),
        );
        sections.extend(
            self.render_more_section(p, read.then_some(data), cx)
                .map(|more| ("accounts-more".to_string(), more)),
        );
        sections
    }

    /// "Auto", the account new chats are pinned to, or the rule's name.
    pub(super) fn new_chats_label(
        &self,
        data: &AccountsState,
        provider: &str,
        hide: bool,
    ) -> String {
        let choice = data.new_session_choice(provider);
        if choice["rule"] == "pinned" {
            let id = choice["id"].as_str().unwrap_or_default();
            if let Some(account) = data.accounts().into_iter().find(|a| a.id() == id) {
                let name = account_text(&account.shown_name(), hide);
                return if account.user_disabled() {
                    ghostex_i18n::tr_args("Auto while {name} is paused", &[("name", &name)])
                } else {
                    name
                };
            }
            if let Some(hub_id) = id.strip_prefix("cliproxy:") {
                let hub = data
                    .hubs()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|hub| hub.id() == hub_id)
                    .map(|hub| hub.label())
                    .or_else(|| {
                        data.raw["newSessionHubLabels"][provider]
                            .as_str()
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| ghostex_i18n::tr("a hub").to_string());
                return ghostex_i18n::tr_args("the hub · {hub}", &[("hub", &hub)]);
            }
        }
        let rule = choice["rule"].as_str().unwrap_or("auto");
        if rule == "auto" {
            return "Auto".into();
        }
        super::data::new_session_rules()
            .into_iter()
            .find(|(value, _)| value == rule)
            .map(|(_, label)| label)
            .unwrap_or_else(|| "Auto".to_string())
    }

    /// The receipt after a sign-in adds an account: what was saved, Use this account (already
    /// Automatically, Q4) to change before leaving, and Add another or Done (the end of Add
    /// account's wizard, add_wizard.rs).
    pub(crate) fn render_added(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hide = self.hide_emails(cx);
        let provider = account.provider();
        let label = provider_label(&provider);
        let usage_only = account.usage_only();
        let (title, note) = if self.duplicate.as_deref() == Some(&account.id()) {
            (
                "Already saved".into(),
                "Kept one copy and your existing settings.".into(),
            )
        } else if usage_only {
            (
                "Account added".to_string(),
                ghostex_i18n::tr_args(
                    "Its usage shows here and in the sidebar. Ghostex keeps one {label} account per computer.",
                    &[("label", &label)],
                ),
            )
        } else {
            (
                "Account added".to_string(),
                format!(
                    "{} {}",
                    ghostex_i18n::tr(if account.user_disabled() {
                        "Paused."
                    } else if account.rigid() {
                        "Only used when you pick it, and its chats stay on it."
                    } else if !account.eligible() {
                        "Only used when you pick it."
                    } else if account.show_in_titlebar() {
                        "Available automatically and shown in the sidebar."
                    } else {
                        "Available automatically."
                    }),
                    ghostex_i18n::tr("Chats already open keep their accounts.")
                ),
            )
        };
        let email = account.email();
        let name = account.shown_name();
        let identity = super::super::super::fields::settings_list_item(
            p,
            None,
            Some(account_logo(p, &provider, 18.0)),
            account_text(if email.is_empty() { &name } else { &email }, hide),
            Some(div().child(self.helper_place(cx)).into_any_element()),
            None,
        );
        let mut rows = vec![identity];
        if !usage_only && account.registered() {
            let busy = self.client.read(cx).off(cx);
            rows.push(self.render_use_row(p, account, busy, window, cx));
        }
        // Start chatting opens a chat on this account; offered for an agent's first account, where
        // a new chat would start on it anyway.
        let first = !usage_only
            && data.registered(&provider).len() == 1
            && !account.user_disabled()
            && account.status() == "ready"
            && self.client.read(cx).machine().is_none();
        let mut buttons: Vec<AnyElement> = Vec::new();
        if first {
            let agent = provider.clone();
            let account_id = account.id();
            buttons.push(settings_sized_button(
                p,
                "accounts-added-start-chat",
                "Start chatting",
                None,
                None,
                SizedButtonVariant::Primary,
                SizedButtonSize::Default,
                self.chat_launch_block(cx).is_some(),
                self.chat_launch_block(cx),
                move |page: &mut Self, _window, cx| {
                    page.start_chat_on(&agent, &account_id, _window, cx);
                },
                cx,
            ));
        }
        buttons.push(settings_sized_button(
            p,
            "accounts-added-another",
            "Add another",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Default,
            false,
            None,
            |page: &mut Self, _window, cx| page.open_add_wizard(cx),
            cx,
        ));
        buttons.push(settings_sized_button(
            p,
            "accounts-added-done",
            "Done",
            None,
            None,
            if first {
                SizedButtonVariant::Outline
            } else {
                SizedButtonVariant::Primary
            },
            SizedButtonSize::Default,
            false,
            None,
            |page: &mut Self, _window, cx| page.leave_focused(cx),
            cx,
        ));
        let year = self.render_year_card_after_sign_in(p, account, data, cx);
        focused_stage(
            p,
            "accounts-added",
            settings_icon("modals/settings/circle-check.svg", 26.0, p.foreground)
                .into_any_element(),
            title,
            Some(note),
            vec![
                div()
                    .w_full()
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .children(rows.into_iter().enumerate().map(|(index, row)| {
                        div()
                            .w_full()
                            .when(index > 0, |this| {
                                this.border_t_1().border_color(hsla(p.hairline))
                            })
                            .child(row)
                    }))
                    .into_any_element(),
            ]
            .into_iter()
            .chain(year)
            .collect(),
            buttons,
        )
    }

    pub(super) fn chat_launch_block(&self, cx: &gpui::App) -> Option<SharedString> {
        (self.client.read(cx).machine().is_some()
            || self.store.read(cx).request().account_launch_group.is_none())
        .then(|| "Open a project on this computer to start a chat here.".into())
    }

    /// Always name the local destination. The sidebar's implicit target may be remote.
    pub(crate) fn start_chat_on(
        &mut self,
        agent: &str,
        account_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.client.read(cx).machine().is_some() || self.sign_ins_denied(cx) {
            return;
        }
        let Some(group) = self.store.read(cx).request().account_launch_group.clone() else {
            return;
        };
        let mut command = json!({ "type": "runSidebarAgent", "agentId": agent, "groupId": group });
        if !account_id.is_empty() {
            command["accountId"] = json!(account_id);
        }
        super::super::super::store::post_store_message(&self.store, command, cx);
        self.return_to_work(window, cx);
    }

    // SettingsModalCommand::Close releases the host handle. Like shell.rs, the page
    // must also remove its own window or it still covers the chat and its waiting card.
    pub(super) fn return_to_work(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Pane::Account(id)) = self.pane.clone() {
            self.commit_editor(&id, cx);
        }
        window.remove_window();
        self.store.update(cx, |store, cx| store.close(cx));
    }
}

/// The page's title and why something couldn't be read, in the room the title leaves.
fn beside_title(title: Option<gpui::Div>, unread: Option<AnyElement>) -> gpui::Div {
    let alone = unread.is_none();
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(px(16.0))
        .children(title.map(|title| title.when(!alone, |title| title.flex_none())))
        .children(unread.map(|unread| div().flex_1().min_w_0().child(unread)))
}

/// Why the accounts couldn't be read, in plain words; the CLI's own text ("cswap list failed: …")
/// stands only under Details (User, Q2021 on the remote tile audit page).
pub(super) fn why_unread(error: &str) -> &'static str {
    if error.to_ascii_lowercase().contains("permission denied") {
        "Ghostex wasn't allowed to read your saved accounts."
    } else {
        "Ghostex couldn't read your saved accounts."
    }
}

fn updated_words(at: chrono::DateTime<chrono::FixedOffset>) -> String {
    let minutes = (chrono::Utc::now() - at.to_utc()).num_minutes();
    let count = |per: i64| (minutes / per).to_string();
    match minutes {
        ..=0 => tr("Updated just now").to_string(),
        1..60 => tr_args("Updated {count} min ago", &[("count", &count(1))]),
        60..1440 => tr_args("Updated {count}h ago", &[("count", &count(60))]),
        _ => tr_args("Updated {count}d ago", &[("count", &count(1440))]),
    }
}

/// A focused pane's body: its mark, title and note centred over its content and buttons.
pub(crate) fn focused_stage(
    p: &SettingsPalette,
    id: &str,
    mark: AnyElement,
    title: String,
    note: Option<String>,
    body: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    v_flex()
        .id(SharedString::from(id.to_string()))
        .w_full()
        .items_center()
        .px(px(24.0))
        .py(px(28.0))
        .child(
            v_flex()
                .w_full()
                .max_w(px(548.0))
                .gap(px(14.0))
                .child(
                    v_flex()
                        .w_full()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(48.0))
                                .rounded(px(12.0))
                                .border_1()
                                .border_color(hsla(p.hairline))
                                .bg(hsla(p.foreground_alpha(0.04)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(mark),
                        )
                        .child(
                            div()
                                .text_size(px(22.0))
                                .line_height(px(29.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(p.foreground))
                                .child(crate::app::window::native_modal_kit::tr_text(title)),
                        )
                        .children(note.map(|note| {
                            div()
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(hsla(p.muted))
                                .text_center()
                                .child(crate::app::window::native_modal_kit::tr_text(note))
                        })),
                )
                .children(body)
                .when(!buttons.is_empty(), |this| {
                    this.child(
                        h_flex()
                            .w_full()
                            .pt(px(4.0))
                            .gap(px(8.0))
                            .justify_center()
                            .flex_wrap()
                            .children(buttons),
                    )
                }),
        )
        .into_any_element()
}
