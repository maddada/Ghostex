//! Settings › Accounts as its own page: the Overview / Rules / Privacy / Tools / Hubs tabs, the
//! Overview's account rows (both usage windows, Reconnect, Manage), and the focused pane every
//! task opens in (Add account's agent picker, a sign-in, an account's details, the receipt after a
//! sign-in), with a Back to accounts button above it.
//!
//! CDXC:Settings 2026-12-12 DECISION:
//! User, on the Accounts design review (W1: Q1 "Agent first", Q2 "Focused pane", Q3 "Install and open", Q4 "Automatically", Q7 "Both windows", Q8 "Focused details", Q9 "Highlight waiting"; "yo please take over my accounts page ... let's tackle all the main user flows that are common and make those super easy and intuitive", then "implement pls" on the final walkthrough). The page opens on an Overview of each agent's accounts, each row showing the five-hour and weekly windows with Reconnect when its login stopped and Manage; Add account (and an empty page) starts with picking the agent; every task (signing in, an account's details, the result of a sign-in) takes the whole page in a focused pane with Back to accounts; a missing Claude Swap or Codex Swap is one Install & sign in that opens the browser once it is ready; a new account starts on Automatically and its receipt can change that before leaving. Rules, Privacy, Tools and Hubs sit in tabs beside Overview so the advanced controls stay one click away. Supersedes the List and detail layout (CDXC:Settings 2026-10-14 in manager.rs) and the logos above Add account at the list's foot (CDXC:Settings 2026-12-01 Q330/Q335 in list.rs).
//! SEE-ALSO: apps/mobile/app/src/accounts/AccountsScreen.tsx (the phone's Accounts screen).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_icon, settings_section, settings_sized_button,
    tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState, UsageWindow, helper_label, provider_label};
use super::widgets::{account_badge, account_logo, account_text};
use super::{AccountsTab, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// The tab the page shows when no focused pane is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountsView {
    Overview,
    Rules,
    Privacy,
    Tools,
    Hubs,
}

impl AccountsView {
    fn label(self) -> &'static str {
        match self {
            AccountsView::Overview => "Overview",
            AccountsView::Rules => "Rules",
            AccountsView::Privacy => "Privacy",
            AccountsView::Tools => "Tools",
            AccountsView::Hubs => "Hubs",
        }
    }
}

/// The width of one usage gauge on an Overview row.
const GAUGE_WIDTH: f32 = 155.0;

impl AccountsTab {
    /// The tabs offered: Rules, Tools and Hubs only while Ghostex may read the Claude and Codex
    /// sign-ins (Don't allow leaves the usage-only meters and Privacy).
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

    pub(crate) fn render_toolbar(
        &mut self,
        p: &SettingsPalette,
        fresh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let views = self.offered_views(cx);
        let view = if views.contains(&self.view) {
            self.view
        } else {
            AccountsView::Overview
        };
        let items: Vec<ModalSegmentedItem> = views
            .iter()
            .map(|view| ModalSegmentedItem {
                icon: None,
                label: view.label(),
            })
            .collect();
        let selected = views.iter().position(|v| *v == view).unwrap_or(0);
        let tabs = modal_segmented_control(
            &p.modal,
            "accounts-tabs",
            &items,
            selected,
            move |page: &mut Self, index, _window, cx| {
                if let Some(next) = views.get(index) {
                    page.show_view(*next, cx);
                }
            },
            cx,
        );
        let connected = self.client.read(cx).connected(cx);
        let add =
            (connected && !fresh && !self.sign_ins_denied(cx) && view == AccountsView::Overview)
                .then(|| {
                    settings_sized_button(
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
                    )
                });
        let privacy = fresh.then(|| {
            settings_sized_button(
                p,
                "accounts-privacy",
                "Privacy",
                Some("modals/settings/shield.svg"),
                None,
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _, cx| page.show_view(AccountsView::Privacy, cx),
                cx,
            )
        });
        let menu = (connected && !fresh && view == AccountsView::Overview)
            .then(|| self.render_page_menu(p, cx));
        let titled = super::super::super::computer_title::draws_title(
            self.store.read(cx),
            super::super::super::model::SettingsTabId::Accounts,
        );
        if titled && view == AccountsView::Overview {
            // The window keeps "Accounts on <computer>" above the page, so the buttons stand
            // beside the tabs.
            return h_flex()
                .id("accounts-toolbar")
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .when(!fresh, |bar| {
                    bar.pb(px(10.0))
                        .border_b_1()
                        .border_color(hsla(p.hairline))
                        .child(
                            // Too narrow for both, the buttons go under the tabs.
                            div().w(px(460.0)).max_w_full().child(tabs),
                        )
                })
                .child(div().flex_1())
                .children(privacy)
                .children(add)
                .children(menu)
                .into_any_element();
        }
        let title = if view == AccountsView::Overview {
            "Accounts"
        } else {
            view.label()
        };
        let title_row = h_flex()
            .w_full()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .text_size(px(if fresh { 15.0 } else { 22.0 }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr(title)),
            )
            .children(privacy)
            .children(add)
            .children(menu);
        let strip = h_flex()
            .w_full()
            .pb(px(10.0))
            .border_b_1()
            .border_color(hsla(p.hairline))
            .child(div().w_full().max_w(px(460.0)).child(tabs));
        let mut bar = v_flex().id("accounts-toolbar").w_full().gap(px(14.0));
        if fresh {
            bar = bar.child(title_row);
        } else if view == AccountsView::Overview {
            bar = bar.child(title_row).child(strip);
        } else {
            bar = bar.child(strip).child(title_row);
            if view == AccountsView::Privacy {
                bar = bar.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child("Choose which sign-ins and chats Ghostex may read."),
                );
            }
        }
        bar.into_any_element()
    }

    /// The frame of a focused pane: Back to accounts over the pane's own card.
    pub(crate) fn render_focused(
        &mut self,
        p: &SettingsPalette,
        back: Option<(&'static str, Pane)>,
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
            None => ("Back to accounts", None),
        };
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
            .child(h_flex().child(back))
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

    /// Back to accounts: the tab the user was on, with the focused pane closed. A sign-in that is
    /// still waiting in the browser keeps going and shows on the Overview to resume.
    pub(crate) fn leave_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(Pane::Account(id)) = self.pane.clone() {
            self.commit_editor(&id, cx);
            self.editors.remove(&id);
        }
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
        let mut back: Option<(&'static str, Pane)> = None;
        let body = match &pane {
            Pane::Account(id) => match data.accounts().into_iter().find(|a| a.id() == *id) {
                Some(account) if account.usage_only() => {
                    self.render_usage_account_detail(p, &account, window, cx)
                }
                Some(account) => {
                    let accounts = data.registered(&account.provider());
                    let year = self
                        .connected
                        .as_ref()
                        .is_some_and(|(shown, _)| shown == id)
                        .then(|| self.render_year_card_after_sign_in(p, &account, data, cx))
                        .flatten();
                    let detail = self.render_account_detail(p, &account, &accounts, window, cx);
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
                    back = Some(("Back", Pane::AddWizard));
                }
                self.render_add_step(p, provider, data, window, cx)
            }
            Pane::AddWizard => self.render_add_wizard_pane(p, data, cx),
            Pane::AddUsage(provider) => {
                if self.add_wizard_step_two {
                    back = Some(("Back", Pane::AddWizard));
                }
                self.render_cli_login_step(p, provider, window, cx)
            }
            Pane::AddHub => {
                if self.hub_wizard_step_two {
                    back = Some(("Back", Pane::HubWizard));
                }
                self.render_add_hub_pane(p, window, cx)
            }
            Pane::SetUpHub => {
                if self.hub_wizard_step_two {
                    back = Some(("Back", Pane::HubWizard));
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
                    back = Some(("Back to the hub", Pane::Hub(hub.id())));
                    self.render_hub_account_pane(p, &hub, &account, window, cx)
                }
                None => div().into_any_element(),
            },
            Pane::Rules(provider) => self.render_rules_pane(p, provider, data, window, cx),
        };
        let body = if let Some((id, error)) = &self.client.read(cx).save_error
            && matches!(&pane, Pane::Account(shown) | Pane::Added(shown) if shown == id)
        {
            v_flex()
                .gap(px(8.0))
                .w_full()
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(hsla(p.destructive))
                        .child(account_text(error, self.hide_emails(cx))),
                )
                .child(body)
                .into_any_element()
        } else {
            body
        };
        self.render_focused(p, back, body, cx)
    }

    /// Don't allow is chosen: the Overview says so, with the way back to the choice.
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
            |page: &mut Self, _window, cx| {
                page.view = AccountsView::Privacy;
                page.pane = None;
                cx.notify();
            },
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
                "Saved accounts are off",
                Some(
                    div()
                        .child(
                            "Claude and Codex sign-ins are hidden. Other usage meters still work.",
                        )
                        .into_any_element(),
                ),
                Some(review),
            )],
        )
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().into_any_element())
    }

    /// The Overview: each agent's accounts with both usage windows, then the usage-only meters.
    pub(crate) fn render_overview(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(String, AnyElement)> {
        let hide = self.hide_emails(cx);
        let mut sections: Vec<(String, AnyElement)> = Vec::new();
        if let Some(waiting) = self.render_waiting_sign_ins(p, cx) {
            sections.push(("accounts-waiting".into(), waiting));
        }
        let providers = self.sign_in_providers(cx);
        let mut any_saved = false;
        for provider in providers.iter().copied() {
            let accounts = data.listed(provider);
            if accounts.is_empty() {
                continue;
            }
            any_saved = true;
            let rows: Vec<AnyElement> = accounts
                .iter()
                .map(|account| self.render_overview_row(p, account, hide, cx))
                .collect();
            let year = (provider == "claude")
                .then(|| self.render_year_card(p, data, cx))
                .flatten();
            let rules = settings_sized_button(
                p,
                SharedString::from(format!("accounts-{provider}-rules-open")),
                format!("{} rules", provider_label(provider)),
                Some("modals/settings/settings.svg"),
                None,
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.rules_provider = provider;
                    page.view = AccountsView::Rules;
                    page.pane = None;
                    cx.notify();
                },
                cx,
            );
            let starts = self.new_chats_label(data, provider, hide);
            let heading = h_flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .child(account_logo(p, provider, 18.))
                .child(
                    div()
                        .text_color(hsla(p.foreground))
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(provider_label(provider)),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .text_color(hsla(p.muted))
                        .child(format!("New chats · {starts}")),
                )
                .child(rules);
            if let Some(section) = settings_section(p, "", None, None, rows) {
                sections.push((
                    format!("accounts-{provider}"),
                    v_flex()
                        .w_full()
                        .gap(px(10.))
                        .child(heading)
                        .children(year)
                        .child(section)
                        .into_any_element(),
                ));
            }
        }
        let usage: Vec<Account> = super::data::USAGE_PROVIDERS
            .iter()
            .flat_map(|provider| data.listed(provider))
            .collect();
        if !usage.is_empty() {
            let rows: Vec<AnyElement> = usage
                .iter()
                .map(|account| self.render_overview_row(p, account, hide, cx))
                .collect();
            if let Some(section) = settings_section(
                p,
                "Usage only",
                Some("These meters never switch a chat.".into()),
                None,
                rows,
            ) {
                sections.push(("accounts-usage-only".into(), section.into_any_element()));
            }
        }
        // Nothing saved yet: the page lands on Add account's first step (Q1 "Agent first").
        if !any_saved
            && usage.is_empty()
            && !self.sign_ins_denied(cx)
            && data.hubs().is_none_or(|hubs| hubs.is_empty())
        {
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
        } else {
            if let Some(chat) = self.chat_row(p, None, cx) {
                sections.push((
                    "accounts-current-chat".into(),
                    div()
                        .w_full()
                        .rounded(px(MODAL_RADIUS_SECTION))
                        .border_1()
                        .border_color(hsla(p.hairline))
                        .bg(hsla(p.raised))
                        .child(chat)
                        .into_any_element(),
                ));
            }
            sections.push((
                "accounts-overview-foot".into(),
                self.render_overview_foot(p, cx),
            ));
        }
        let _ = window;
        sections
    }

    /// "Auto", the account new chats are pinned to, or the rule's name.
    fn new_chats_label(&self, data: &AccountsState, provider: &str, hide: bool) -> String {
        let choice = data.new_session_choice(provider);
        if choice["rule"] == "pinned" {
            let id = choice["id"].as_str().unwrap_or_default();
            if let Some(account) = data.accounts().into_iter().find(|a| a.id() == id) {
                let name = account_text(&account.shown_name(), hide);
                return if account.user_disabled() {
                    format!("Auto while {name} is paused")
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
                    .unwrap_or_else(|| "a hub".to_string());
                return format!("the hub · {hub}");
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

    /// A sign-in still open in the browser after Back to accounts: Resume or Cancel.
    fn render_waiting_sign_ins(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let waiting: Vec<&'static str> = super::data::PROVIDERS
            .into_iter()
            .filter(|provider| {
                let key = format!("setup:{provider}:new");
                self.flows.get(&key).is_some_and(|flow| {
                    flow.starting || flow.job.as_ref().is_some_and(super::connect::job_active)
                })
            })
            .collect();
        if waiting.is_empty() {
            return None;
        }
        let place = self.helper_place(cx);
        let rows: Vec<AnyElement> = waiting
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
                super::super::super::fields::settings_list_item(
                    p,
                    None,
                    Some(account_logo(p, provider, 18.0)),
                    format!("{} sign-in waiting", provider_label(provider)),
                    Some(
                        div()
                            .child(format!(
                                "Finish it in your browser. The login goes to {place}."
                            ))
                            .into_any_element(),
                    ),
                    Some(h_flex().gap(px(6.0)).child(resume).into_any_element()),
                )
            })
            .collect();
        settings_section(p, "Waiting for sign-in", None, None, rows)
            .map(IntoElement::into_any_element)
    }

    /// Refresh, with when usage was last read, under the account sections.
    fn render_overview_foot(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let (busy, refreshing) = {
            let client = self.client.read(cx);
            (client.busy, client.refreshing)
        };
        let updated = self
            .client
            .read(cx)
            .data
            .as_ref()
            .into_iter()
            .flat_map(AccountsState::accounts)
            .filter_map(|a| {
                chrono::DateTime::parse_from_rfc3339(a.raw["usageUpdatedAt"].as_str()?).ok()
            })
            .max()
            .map(
                |stamp| match (chrono::Utc::now() - stamp.to_utc()).num_minutes() {
                    n if n <= 0 => "Updated just now".to_string(),
                    n if n < 60 => format!("Updated {n} min ago"),
                    n if n < 1440 => format!("Updated {}h ago", n / 60),
                    n => format!("Updated {}d ago", n / 1440),
                },
            )
            .unwrap_or_default();
        let refresh = settings_sized_button(
            p,
            "accounts-overview-refresh",
            if refreshing {
                "Refreshing…"
            } else {
                "Refresh"
            },
            Some("modals/settings/refresh.svg"),
            None,
            SizedButtonVariant::Ghost,
            SizedButtonSize::Sm,
            busy || refreshing,
            None,
            |page: &mut Self, _window, cx| {
                page.account_request(json!({ "operation": "list", "refresh": true }), None, cx)
            },
            cx,
        );
        h_flex()
            .w_full()
            .gap(px(6.0))
            .items_center()
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(updated),
            )
            .child(refresh)
            .into_any_element()
    }

    /// One account on the Overview: its badge, name and use, both usage windows (or why it has
    /// none), Reconnect while its login stopped, and Manage.
    fn render_overview_row(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        hide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let provider = account.provider();
        let needs_sign_in = account.needs_sign_in() && !account.user_disabled();
        let mark = div()
            .size(px(28.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(div().when(needs_sign_in, |this| this.opacity(0.6)).child(
                if account.usage_only() {
                    account_logo(p, &provider, 18.0)
                } else {
                    let badge = account_badge(account);
                    if badge == "-" || badge.is_empty() {
                        account_logo(p, &provider, 18.)
                    } else {
                        div()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(hsla(p.foreground_alpha(0.07)))
                            .text_color(hsla(p.foreground))
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .child(badge)
                            .into_any_element()
                    }
                },
            ))
            // CDXC:AgentProviders 2026-12-23 DECISION: no amber dot (the calmer accounts list,
            // Q2389 A): the row already says it with its Reconnect button. Supersedes the
            // 2026-11-21 dot here.
            .into_any_element();
        let mode = if account.usage_only() {
            None
        } else if account.user_disabled() {
            Some("Paused")
        } else if account.eligible() {
            Some("Automatic")
        } else if account.rigid() {
            Some("Manual (rigid)")
        } else {
            Some("Manual (flexible)")
        };
        let email = account.email();
        let subtitle = {
            let mut parts: Vec<String> = Vec::new();
            if account.usage_only() {
                parts.push(provider_label(&provider).to_string());
            }
            if !email.is_empty() && email != account.name() {
                parts.push(account_text(&email, hide));
            }
            if let Some(caption) = self.chat_caption(account, cx) {
                parts.push(caption);
            }
            parts.join(" · ")
        };
        let on_token = account.on_token_since();
        let sign_in_ends = match &on_token {
            Some(since) => Some(format!("On its one-year sign-in since {since}")),
            None => account.sign_in_ends(),
        };
        let ends_soon = account.sign_in_ends_soon();
        let identity = v_flex()
            .flex_1()
            .min_w(px(120.0))
            .gap(px(2.0))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .min_w_0()
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(px(19.0))
                            .text_color(hsla(p.foreground))
                            .child(account_text(&account.shown_name(), hide)),
                    )
                    .children(mode.map(|mode| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .text_color(hsla(p.muted))
                            .child(mode)
                    })),
            )
            .when(!subtitle.is_empty(), |this| {
                this.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(11.5))
                        .line_height(px(15.0))
                        .text_color(hsla(p.muted))
                        .child(subtitle),
                )
            })
            .children(sign_in_ends.map(|ends| {
                div()
                    .text_size(px(11.5))
                    .line_height(px(15.0))
                    .text_color(hsla(if ends_soon { p.foreground } else { p.muted }))
                    .child(ends)
            }));
        let usage = self.render_row_usage(p, account, cx);
        let mut actions: Vec<AnyElement> = Vec::new();
        let signing_in = self
            .flows
            .get(&format!("reconnect:{id}"))
            .is_some_and(|flow| {
                flow.starting || flow.job.as_ref().is_some_and(super::connect::job_active)
            })
            || self.usage_sign_in_active_for(&id);
        if (needs_sign_in || ends_soon || on_token.is_some())
            && !signing_in
            && self.helper_setup_needed(&provider, cx).is_none()
        {
            let reconnect = account.clone();
            actions.push(settings_sized_button(
                p,
                SharedString::from(format!("account-{id}-overview-reconnect")),
                if ends_soon || on_token.is_some() {
                    "Sign in again".to_string()
                } else if account.synced_from().is_some() {
                    self.here_or_there(
                        "Sign in here",
                        |name| {
                            ghostex_i18n::tr_args("Sign in on {computer}", &[("computer", name)])
                        },
                        cx,
                    )
                } else {
                    "Reconnect".to_string()
                },
                Some("modals/settings/refresh.svg"),
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    // The sign-in shows in the account's own focused pane.
                    page.select_pane(Pane::Account(reconnect.id()), cx);
                    if reconnect.usage_only() {
                        page.start_usage_sign_in(&reconnect.provider(), Some(reconnect.id()), cx);
                    } else {
                        page.start_reconnect(&reconnect, cx);
                    }
                },
                cx,
            ));
        }
        let manage_id = id.clone();
        actions.push(settings_sized_button(
            p,
            SharedString::from(format!("account-{id}-overview-manage")),
            "Manage",
            None,
            Some("modals/settings/chevron-right.svg"),
            if needs_sign_in {
                SizedButtonVariant::Ghost
            } else {
                SizedButtonVariant::Outline
            },
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.select_pane(Pane::Account(manage_id.clone()), cx)
            },
            cx,
        ));
        h_flex()
            .id(SharedString::from(format!("account-{id}-overview")))
            .w_full()
            .min_h(px(72.0))
            .px(px(16.0))
            .py(px(13.0))
            .flex_wrap()
            .gap(px(14.0))
            .items_center()
            .child(mark)
            .child(identity)
            .child(usage)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .ml_auto()
                    .gap(px(6.0))
                    .children(actions),
            )
            .into_any_element()
    }

    /// Both usage windows on an Overview row (Q7 "Both windows"), or why the row has none.
    fn render_row_usage(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let note = |title: String, detail: Option<String>| {
            v_flex()
                .w(px(GAUGE_WIDTH * 2.0 + 12.0))
                .flex_shrink_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(p.foreground))
                        .child(title),
                )
                .children(detail.map(|detail| {
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(p.muted))
                        .child(detail)
                }))
                .into_any_element()
        };
        // CDXC:ScreenshotMode 2026-12-16 WHY: an account's usage says who it is, so the Overview
        // leaves its gauges out in Broadcast mode, as the Manage pane does (details_usage.rs).
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return note("Usage is hidden while broadcasting".into(), None);
        }
        if account.user_disabled() {
            return note(
                "Hidden from sidebar".into(),
                Some("Usage checks paused".into()),
            );
        }
        if account.needs_sign_in() {
            let provider = account.provider();
            let name = helper_label(&provider);
            let signing_in = self
                .flows
                .get(&format!("reconnect:{}", account.id()))
                .is_some_and(|flow| {
                    flow.starting || flow.job.as_ref().is_some_and(super::connect::job_active)
                });
            return match self.helper_setup_needed(&provider, cx) {
                _ if signing_in => note("Waiting for sign-in…".into(), None),
                Some((tool, _)) if tool.running_action().is_some() => {
                    note(format!("Installing {name}…"), None)
                }
                Some(_) => note(
                    "Sign-in needed".into(),
                    Some(format!("Needs {name} · Tools tab")),
                ),
                None => match account.synced_from() {
                    Some(from) => note(
                        format!("Added from {from}"),
                        Some(
                            self.here_or_there(
                                "No login on this computer",
                                |name| {
                                    ghostex_i18n::tr_args(
                                        "No login on {computer}",
                                        &[("computer", name)],
                                    )
                                },
                                cx,
                            )
                            .into(),
                        ),
                    ),
                    None => note("Sign-in needed".into(), Some("Usage checks stopped".into())),
                },
            };
        }
        if account.status() == "loading" {
            return note("Checking usage…".into(), None);
        }
        let windows = overview_windows(account);
        if windows.is_empty() {
            return note(
                "No usage yet".into(),
                account.usage_error().or_else(|| Some("Signed in".into())),
            );
        }
        v_flex()
            .flex_shrink_0()
            .gap(px(3.))
            .when(account.raw["usageStale"] == true, |this| {
                this.child(
                    div()
                        .text_size(px(11.))
                        .text_color(hsla(p.muted))
                        .child("Last known usage"),
                )
            })
            .child(
                h_flex()
                    .gap(px(16.))
                    .children(windows.iter().map(|window| gauge(p, window, false))),
            )
            .into_any_element()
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
                format!(
                    "Its usage shows here and in the sidebar. Ghostex keeps one {label} account per computer."
                ),
            )
        } else {
            (
                "Account added".to_string(),
                format!(
                    "{} Chats already open keep their accounts.",
                    if account.user_disabled() {
                        "Paused."
                    } else if account.rigid() {
                        "Only used when you pick it, and its chats stay on it."
                    } else if !account.eligible() {
                        "Only used when you pick it."
                    } else if account.show_in_titlebar() {
                        "Available automatically and shown in the sidebar."
                    } else {
                        "Available automatically."
                    }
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
            let busy = self.client.read(cx).busy;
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

    /// The account's Start work rows in its details: a chat on it once, and new chats here.
    pub(crate) fn render_start_rows(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> Option<Vec<AnyElement>> {
        if account.usage_only() || !account.registered() || account.user_disabled() {
            return None;
        }
        let hide = self.hide_emails(cx);
        let provider: &'static str = if account.provider() == "claude" {
            "claude"
        } else {
            "codex"
        };
        let label = provider_label(provider);
        let ready = account.status() == "ready";
        let choice = data.new_session_choice(provider);
        let pinned_here = choice["rule"] == "pinned" && choice["id"] == account.id().as_str();
        let starts = self.new_chats_label(data, provider, hide);
        let busy = self.client.read(cx).busy;
        let mut rows: Vec<AnyElement> = Vec::new();
        let pin = (!pinned_here && ready).then(|| {
            let id = account.id();
            settings_sized_button(
                p,
                SharedString::from(format!("account-{}-pin-new-chats", account.id())),
                "Start new chats here",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                busy,
                Some("Accounts are being updated.".into()),
                move |page: &mut Self, _window, cx| {
                    page.account_request(
                        json!({ "operation": "defaultAccount", "provider": provider, "choice": { "rule": "pinned", "id": id } }),
                        None,
                        cx,
                    );
                },
                cx,
            )
        });
        let edit = settings_sized_button(
            p,
            "accounts-edit-rules",
            "Edit rules",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _, cx| {
                page.rules_provider = provider;
                page.leave_focused(cx);
                page.show_view(AccountsView::Rules, cx)
            },
            cx,
        );
        rows.push(super::super::super::fields::settings_list_item(
            p,
            None,
            None,
            format!("New {label} chats"),
            Some(
                div()
                    .child(if pinned_here {
                        "New chats start here. Chats already open stay on their own accounts."
                            .to_string()
                    } else {
                        format!("Now: {starts}. Chats already open stay on their own accounts.")
                    })
                    .into_any_element(),
            ),
            Some(
                h_flex()
                    .gap(px(6.))
                    .children(pin)
                    // The rules are a page of Gx Max only.
                    .when(!self.store.read(cx).request().air, |row| row.child(edit))
                    .into_any_element(),
            ),
        ));
        rows.extend(self.chat_row(p, Some(account), cx));
        Some(rows)
    }
    pub(super) fn chat_start_section(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        data: &AccountsState,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let mut rows = Vec::new();
        if self.client.read(cx).machine().is_none()
            && !account.user_disabled()
            && account.status() == "ready"
        {
            let provider = if account.provider() == "claude" {
                "claude"
            } else {
                "codex"
            };
            let label = provider_label(provider);
            let name = account_text(&account.shown_name(), self.hide_emails(cx));
            let starts = self.new_chats_label(data, provider, self.hide_emails(cx));
            let id = account.id();
            rows.push(super::super::super::fields::settings_list_item(
                p,
                None,
                None,
                format!("New {label} chat"),
                Some(
                    div()
                        .child(format!(
                            "Start one chat on {name}. Your default stays {starts}."
                        ))
                        .into_any_element(),
                ),
                Some(settings_sized_button(
                    p,
                    SharedString::from(format!("account-{}-start-chat", account.id())),
                    "Start chatting",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    self.chat_launch_block(cx).is_some(),
                    self.chat_launch_block(cx),
                    move |page: &mut Self, _window, cx| {
                        page.start_chat_on(provider, &id, _window, cx)
                    },
                    cx,
                )),
            ));
        }
        settings_section(p, "Start work", None, None, rows)
    }
}

/// The five-hour and weekly windows of a saved account (Q7 "Both windows"), else its headline
/// windows; a usage-only meter's first two.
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

/// One usage window: its name and percent, the bar, and when it resets.
pub(super) fn gauge(p: &SettingsPalette, window: &UsageWindow, expand: bool) -> AnyElement {
    let used = window.used_percent.clamp(0.0, 100.0);
    let reset = window.reset_text().map(|text| {
        let mut chars = text.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            None => text,
        }
    });
    v_flex()
        .when(expand, |row| row.w_full())
        .when(!expand, |row| row.w(px(GAUGE_WIDTH)))
        .flex_shrink_0()
        .gap(px(3.0))
        .child(
            h_flex()
                .w_full()
                .text_size(px(11.0))
                .line_height(px(14.0))
                .child(
                    div()
                        .text_color(hsla(p.foreground))
                        .child(window.short_label()),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .text_color(hsla(p.foreground))
                        .child(format!("{}% used", used.round() as i64)),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .h(px(5.))
                .child(super::widgets::usage_bar(p, used, 5.0)),
        )
        .children(reset.map(|reset| {
            div()
                .text_size(px(11.0))
                .line_height(px(14.0))
                .text_color(hsla(p.muted))
                .child(reset)
        }))
        .into_any_element()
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
                                .child(title),
                        )
                        .children(note.map(|note| {
                            div()
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(hsla(p.muted))
                                .text_center()
                                .child(note)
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
