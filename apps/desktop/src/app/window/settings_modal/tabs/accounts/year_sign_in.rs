//! "Sign in once a year": the row under the Claude accounts and the wizard behind it, which moves
//! every Claude account to a one-year sign-in on all the user's computers.
//!
//! A drawing for the design page (W1298): it asks gxserver for nothing yet. Every state comes from
//! the preview binary's `accounts-year…` states (preview.rs).
//! SEE-ALSO: long_token.rs (one account's token), server/src/accounts/long_token/mod.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ComputerDropdownLook, ComputerOption, ListItemStatus, SizedButtonSize, SizedButtonVariant,
    computer_dropdown, settings_checkbox, settings_icon, settings_list_item,
    settings_list_item_wrapped, settings_list_item_wrapped_with_status, settings_section,
    settings_sized_button, settings_square_button,
};
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState};
use super::hub_wizard::step_label;
use super::widgets::{account_badge, account_text};
use super::{AccountsTab, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};
use std::collections::HashSet;

const DESKTOP: &str = "titlebar/computers/device-desktop.svg";
const LAPTOP: &str = "titlebar/computers/device-laptop.svg";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Step {
    #[default]
    Choose,
    Approve,
    Done,
    GoBack,
    Lost,
}

/// What the account being approved waits for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Now {
    #[default]
    Browser,
    Checking,
    /// The browser approved another account of the user's.
    WrongKnown,
    /// It approved an account Ghostex doesn't know.
    WrongUnknown,
    Refused,
}

/// The row under the Claude accounts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Offer {
    #[default]
    Hidden,
    /// Nobody uses it yet.
    Offered,
    On,
    /// A month or less is left.
    Ends,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    On,
    Off,
    Older,
}

struct Computer {
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    this: bool,
    reach: Reach,
}

const COMPUTERS: [Computer; 4] = [
    Computer {
        id: "studio-pc",
        name: "studio-pc",
        icon: DESKTOP,
        this: true,
        reach: Reach::On,
    },
    Computer {
        id: "macbook",
        name: "MacBook",
        icon: LAPTOP,
        this: false,
        reach: Reach::On,
    },
    Computer {
        id: "mac-mini",
        name: "Mac mini",
        icon: DESKTOP,
        this: false,
        reach: Reach::Older,
    },
    Computer {
        id: "windows-pc",
        name: "Windows PC",
        icon: DESKTOP,
        this: false,
        reach: Reach::Off,
    },
];

#[derive(Default)]
pub(crate) struct YearSignIn {
    pub(super) offer: Offer,
    pub(super) step: Step,
    pub(super) now: Now,
    /// How many accounts are approved, on [`Step::Approve`].
    pub(super) approved: usize,
    pub(super) skipped_accounts: HashSet<String>,
    skipped_computers: HashSet<&'static str>,
    /// The computer that keeps the normal sign-in; "none" for no computer.
    keep: Option<String>,
    lost: Option<String>,
    /// The account whose computers are open on [`Step::Done`].
    pub(super) open: Option<String>,
}

type Press = Box<dyn Fn(&mut AccountsTab, &mut Window, &mut Context<AccountsTab>)>;

fn claude_accounts(data: &AccountsState) -> Vec<Account> {
    data.listed("claude")
        .into_iter()
        .filter(|account| !account.usage_only() && !account.user_disabled())
        .collect()
}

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
            false,
            None,
            move |page: &mut Self, window, cx| press(page, window, cx),
            cx,
        )
    }

    fn year_step(step: Step) -> Press {
        Box::new(move |page, _window, cx| {
            page.year.step = step;
            page.year.now = Now::Browser;
            page.select_pane(Pane::YearSignIn, cx);
            cx.notify();
        })
    }

    /// The last row of the Claude accounts: the offer, then how it stands. Drawn with the account
    /// rows' own measures, so its icon and text stand under theirs.
    pub(super) fn render_year_row(
        &mut self,
        p: &SettingsPalette,
        accounts: &[Account],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ends = accounts
            .iter()
            .find_map(Account::sign_in_ends)
            .map(|said| said.replace("Sign-in ends ", ""))
            .unwrap_or_default();
        let (title, detail, action, step) = match self.year.offer {
            Offer::Hidden => return None,
            Offer::Offered => (
                "Sign in to Claude once a year".to_string(),
                "Normal sign-ins end after about 30 days. Approve each account once for a year on all computers.".to_string(),
                "Set up…",
                Step::Choose,
            ),
            Offer::On => (
                "Signed in for a year".to_string(),
                format!("4 accounts, until {ends}. Windows PC gets them when it's on again."),
                "Manage",
                Step::Done,
            ),
            Offer::Ends => (
                format!("One-year sign-ins end {ends}"),
                "Approve your 4 accounts again and all computers are set for another year.".to_string(),
                "Approve again…",
                Step::Choose,
            ),
        };
        let press = Self::year_step(step);
        let open = settings_sized_button(
            p,
            SharedString::from("accounts-year-open"),
            action,
            None,
            (self.year.offer == Offer::On).then_some("modals/settings/chevron-right.svg"),
            if self.year.offer == Offer::Ends {
                SizedButtonVariant::Primary
            } else {
                SizedButtonVariant::Outline
            },
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, window, cx| press(page, window, cx),
            cx,
        );
        let hide = (self.year.offer == Offer::Offered).then(|| {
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
                    page.year.offer = Offer::Hidden;
                    cx.notify();
                },
                cx,
            )
        });
        Some(
            h_flex()
                .id("accounts-year-row")
                .w_full()
                .px(px(16.0))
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
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .line_height(px(19.0))
                                .text_color(hsla(p.foreground))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(17.0))
                                .text_color(hsla(p.muted))
                                .child(detail),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(px(4.0))
                        .items_center()
                        .child(open)
                        .children(hide),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_year_pane(
        &mut self,
        p: &SettingsPalette,
        data: &AccountsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accounts = claude_accounts(data);
        let hide = self.hide_emails(cx);
        let body = match self.year.step {
            Step::Choose => self.render_year_choose(p, &accounts, hide, window, cx),
            Step::Approve => self.render_year_approve(p, &accounts, hide, cx),
            Step::Done => self.render_year_done(p, &accounts, hide, cx),
            Step::GoBack => self.render_year_go_back(p, &accounts, hide, cx),
            Step::Lost => self.render_year_lost(p, accounts.len(), window, cx),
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
                            .child(title.into()),
                    )
                    .children(step.map(|step| step_label(p, step))),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.5))
                    .text_color(hsla(p.muted))
                    .child(detail.into()),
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
        note: Option<(&'static str, bool)>,
        toggle: Press,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .id(id)
            .w_full()
            .min_h(px(52.0))
            .px(px(16.0))
            .py(px(9.0))
            .gap(px(12.0))
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                toggle(page, window, cx);
                cx.notify();
            }))
            .child(settings_checkbox(p, ticked, false))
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
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(17.0))
                                    .text_color(hsla(p.muted))
                                    .child(detail),
                            ),
                    )
                    .children(note.map(|(note, strong)| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(hsla(if strong { p.foreground } else { p.muted }))
                            .child(note)
                    })),
            )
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
        let account_rows: Vec<AnyElement> = accounts
            .iter()
            .map(|account| {
                let id = account.id();
                let note = if account.needs_sign_in() {
                    Some(("Signed out, this fixes it", true))
                } else if !account.eligible() {
                    Some(("Stays by hand only", false))
                } else {
                    None
                };
                let ticked = !self.year.skipped_accounts.contains(&id);
                self.year_tick_row(
                    p,
                    SharedString::from(format!("accounts-year-account-{id}")),
                    ticked,
                    self.year_badge(p, account),
                    account_text(&account.shown_name(), hide),
                    account_text(&account.email(), hide),
                    note,
                    Box::new(move |page, _window, _cx| {
                        if !page.year.skipped_accounts.remove(&id) {
                            page.year.skipped_accounts.insert(id.clone());
                        }
                    }),
                    cx,
                )
            })
            .collect();
        let computer_rows: Vec<AnyElement> = COMPUTERS
            .iter()
            .map(|computer| {
                let detail = match computer.reach {
                    _ if computer.this => "This computer",
                    Reach::On => "On",
                    Reach::Off => "Off now. Gets them by itself when it's on again.",
                    Reach::Older => "Needs a Ghostex update first, then gets them by itself.",
                };
                self.year_tick_row(
                    p,
                    SharedString::from(format!("accounts-year-computer-{}", computer.id)),
                    !self.year.skipped_computers.contains(computer.id),
                    div()
                        .size(px(28.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(settings_icon(computer.icon, 18.0, p.muted))
                        .into_any_element(),
                    computer.name.to_string(),
                    detail.to_string(),
                    None,
                    Box::new(move |page, _window, _cx| {
                        if !page.year.skipped_computers.remove(computer.id) {
                            page.year.skipped_computers.insert(computer.id);
                        }
                    }),
                    cx,
                )
            })
            .collect();
        let keep = self
            .year
            .keep
            .clone()
            .unwrap_or_else(|| "studio-pc".to_string());
        let mut options: Vec<ComputerOption> = COMPUTERS.iter().map(option).collect();
        options.push(ComputerOption::choice("none", "No computer"));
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
        let kept = COMPUTERS
            .iter()
            .find(|computer| computer.id == keep)
            .map(|computer| computer.name);
        let keep_detail = match kept {
            Some(name) => format!(
                "claude.ai's connectors, Remote Control and exact usage keep working on {name}. When a normal sign-in ends there, the one-year one takes over."
            ),
            None => "claude.ai's connectors and Remote Control stop everywhere. Usage shows only the 5-hour and weekly limits.".to_string(),
        };
        let lost = settings_list_item_wrapped_with_status(
            p,
            ListItemStatus::Warning,
            "What stops on the other computers",
            div()
                .child("claude.ai's own connectors (Slack, Gmail, Drive and others) and Remote Control. Connectors you set up in Ghostex keep working, and so do your chats, models and limits.")
                .into_any_element(),
            None,
        );
        let chosen = accounts
            .iter()
            .filter(|account| !self.year.skipped_accounts.contains(&account.id()))
            .count();
        let start = self.year_button(
            p,
            "accounts-year-start",
            format!("Start with {chosen} approvals"),
            true,
            Self::year_step(Step::Approve),
            cx,
        );
        let mut parts = vec![self.year_heading(
            p,
            "Sign in to Claude once a year",
            Some("Step 1 of 3"),
            "You approve each account once in your browser. Ghostex does the rest on all your computers, and chats that are running go on.",
        )];
        parts.extend(
            settings_section(p, "Accounts", None, None, account_rows)
                .map(IntoElement::into_any_element),
        );
        parts.extend(
            settings_section(p, "Computers", None, None, computer_rows)
                .map(IntoElement::into_any_element),
        );
        parts.extend(
            settings_section(
                p,
                "Before you start",
                None,
                None,
                vec![
                    settings_list_item_wrapped(
                        p,
                        "Keep the normal sign-in on",
                        div().child(keep_detail).into_any_element(),
                        Some(picker),
                    ),
                    lost,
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

    fn year_footer(
        &self,
        p: &SettingsPalette,
        text: &'static str,
        buttons: Vec<AnyElement>,
    ) -> AnyElement {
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
                    .text_color(hsla(p.muted))
                    .child(text),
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
        let at = self.year.approved.min(accounts.len().saturating_sub(1));
        let Some(account) = accounts.get(at) else {
            return Vec::new();
        };
        let name = account_text(&account.shown_name(), hide);
        let email = account_text(&account.email(), hide);
        let other = accounts
            .get(at + 1)
            .map(|account| account_text(&account.shown_name(), hide))
            .unwrap_or_default();
        let now = self.year.now;
        let (title, detail) = match now {
            Now::Browser => (
                format!("Approve {name}"),
                format!(
                    "Claude's page is open in your browser. Check that it shows {email}, then approve. If it shows another account, switch there first."
                ),
            ),
            Now::Checking => (
                format!("Checking {name}"),
                "Ghostex sends Claude one tiny message to see that it works and belongs to this account.".to_string(),
            ),
            Now::WrongKnown => (
                "That was another account".to_string(),
                format!("You approved {other} instead of {name}. Nothing has changed yet."),
            ),
            Now::WrongUnknown => (
                "That was another account".to_string(),
                format!(
                    "Your browser is signed in to an account that isn't in Ghostex. Nothing has changed. Switch to {email} on Claude's page, then try again."
                ),
            ),
            Now::Refused => (
                "Claude didn't accept it".to_string(),
                format!(
                    "Nothing has changed for {name}. Try again, or skip it and come back later."
                ),
            ),
        };
        let to = |now: Now| -> Press {
            Box::new(move |page, _window, cx| {
                page.year.now = now;
                cx.notify();
            })
        };
        let next = || -> Press {
            Box::new(|page, _window, cx| {
                page.year.approved += 1;
                page.year.now = Now::Browser;
                cx.notify();
            })
        };
        let buttons: Vec<AnyElement> = match now {
            Now::Checking => Vec::new(),
            Now::Browser => vec![
                self.year_button(p, "accounts-year-skip", "Skip", false, next(), cx),
                self.year_button(
                    p,
                    "accounts-year-open-page",
                    "Open the page again",
                    false,
                    to(Now::Browser),
                    cx,
                ),
            ],
            Now::WrongKnown => vec![
                self.year_button(
                    p,
                    "accounts-year-again",
                    format!("Try {name} again"),
                    false,
                    to(Now::Browser),
                    cx,
                ),
                self.year_button(
                    p,
                    "accounts-year-use",
                    format!("Use it for {other}"),
                    true,
                    next(),
                    cx,
                ),
            ],
            Now::WrongUnknown | Now::Refused => vec![
                self.year_button(p, "accounts-year-skip", "Skip", false, next(), cx),
                self.year_button(
                    p,
                    "accounts-year-again",
                    "Try again",
                    true,
                    to(Now::Browser),
                    cx,
                ),
            ],
        };
        let warning = matches!(now, Now::WrongKnown | Now::WrongUnknown | Now::Refused);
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
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.5))
                            .text_color(hsla(p.muted))
                            .child(detail),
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
        let rows: Vec<AnyElement> = accounts
            .iter()
            .enumerate()
            .map(|(index, account)| {
                let (status, said) = if index < at {
                    (ListItemStatus::Success, "Done, until 28 Dec 2027")
                } else if index > at {
                    (ListItemStatus::Neutral, "Next")
                } else if warning {
                    (ListItemStatus::Warning, "Not done")
                } else {
                    (ListItemStatus::Neutral, "Now")
                };
                settings_list_item(
                    p,
                    Some(status),
                    None,
                    account_text(&account.shown_name(), hide),
                    Some(
                        div()
                            .child(account_text(&account.email(), hide))
                            .into_any_element(),
                    ),
                    Some(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(p.muted))
                            .child(said)
                            .into_any_element(),
                    ),
                )
            })
            .collect();
        let stop = self.year_button(
            p,
            "accounts-year-stop",
            "Stop for now",
            false,
            Box::new(|page, _window, cx| page.leave_focused(cx)),
            cx,
        );
        let mut parts = vec![self.year_heading(
            p,
            format!("Account {} of {}", at + 1, accounts.len()),
            Some("Step 2 of 3"),
            "The next page opens by itself after each approval.",
        )];
        parts.extend(
            settings_section(p, "", None, None, vec![card]).map(IntoElement::into_any_element),
        );
        parts.extend(
            settings_section(p, "All accounts", None, None, rows)
                .map(IntoElement::into_any_element),
        );
        parts.push(self.year_footer(
            p,
            "Stop whenever you like and go on later. Accounts that are done stay done.",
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
                            .child(note)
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
        hide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let open = self.year.open.as_deref() == Some(id.as_str());
        let waits = account.raw["yearWaits"] == true;
        let note = if waits {
            Some("Not approved yet".into())
        } else {
            account.raw["yearUntil"]
                .as_str()
                .map(|day| SharedString::from(format!("Until {day}")))
        };
        let mut trailing = Vec::new();
        if waits {
            trailing.push(self.year_button(
                p,
                format!("accounts-year-finish-{id}"),
                "Approve…",
                false,
                Self::year_step(Step::Approve),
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
                !waits,
                account_text(&account.shown_name(), hide),
                note,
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
            let rows = COMPUTERS.iter().map(|computer| {
                let said = match computer.reach {
                    // Signed out here before, so there was no normal sign-in to keep.
                    _ if computer.this && !account.needs_sign_in() => {
                        "Normal sign-in, the one-year one steps in when it ends"
                    }
                    Reach::On => "One-year sign-in",
                    Reach::Off => "Waits until it's on again",
                    Reach::Older => "Waits for its Ghostex update",
                };
                h_flex()
                    .w_full()
                    .gap(px(12.0))
                    .items_start()
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .child(
                        div()
                            .w(px(104.0))
                            .flex_shrink_0()
                            .text_color(hsla(p.foreground))
                            .child(computer.name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(hsla(p.muted))
                            .child(said),
                    )
            });
            v_flex()
                .w_full()
                .pl(px(44.0))
                .pr(px(16.0))
                .pb(px(14.0))
                .gap(px(5.0))
                .child(
                    div()
                        .pb(px(3.0))
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(account_text(&account.email(), hide)),
                )
                .children(rows)
                .child(
                    h_flex()
                        .pt(px(7.0))
                        .gap(px(8.0))
                        .flex_wrap()
                        .child(self.year_button(
                            p,
                            "accounts-year-one-again",
                            "Approve again…",
                            false,
                            Self::year_step(Step::Approve),
                            cx,
                        ))
                        .child(self.year_button(
                            p,
                            "accounts-year-one-back",
                            "Back to normal sign-in…",
                            false,
                            Self::year_step(Step::GoBack),
                            cx,
                        )),
                )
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
            .child(label)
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
        let all = accounts.len();
        let done = accounts
            .iter()
            .filter(|account| account.raw["yearWaits"] != true)
            .count();
        let title = if done == all {
            format!("{all} accounts, signed in for a year")
        } else {
            format!("{done} of {all} accounts, signed in for a year")
        };
        let account_rows: Vec<AnyElement> = accounts
            .iter()
            .map(|account| self.render_year_done_account(p, account, hide, cx))
            .collect();
        let ready: Vec<&str> = COMPUTERS
            .iter()
            .filter(|computer| computer.this || matches!(computer.reach, Reach::On))
            .map(|computer| computer.name)
            .collect();
        let mut computer_rows = vec![
            self.year_line(p, true, ready.join(", "), None, Vec::new())
                .into_any_element(),
        ];
        computer_rows.extend(COMPUTERS.iter().filter_map(|computer| {
            let note = match computer.reach {
                Reach::On => return None,
                Reach::Off => "Gets them when it's on again",
                Reach::Older => "Gets them after its Ghostex update",
            };
            Some(
                self.year_line(p, false, computer.name, Some(note.into()), Vec::new())
                    .into_any_element(),
            )
        }));
        let mut parts = vec![self.year_heading(
            p,
            title,
            None,
            "Until 28 Dec 2027. Ghostex reminds you a month before.",
        )];
        parts.extend(
            settings_section(p, "", None, None, account_rows).map(IntoElement::into_any_element),
        );
        parts.extend(
            settings_section(p, "Computers", None, None, computer_rows)
                .map(IntoElement::into_any_element),
        );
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
                .child(self.year_quiet_link(
                    p,
                    "accounts-year-lost",
                    "Lost a computer?",
                    Step::Lost,
                    cx,
                ))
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
        let rows: Vec<AnyElement> = accounts
            .iter()
            .map(|account| {
                let id = account.id();
                let detail = if account.needs_sign_in() {
                    "Its normal sign-in has ended, so you sign in again on each computer"
                } else {
                    "Its normal sign-in comes back at once on every computer"
                };
                let ticked = !self.year.skipped_accounts.contains(&id);
                self.year_tick_row(
                    p,
                    SharedString::from(format!("accounts-year-return-{id}")),
                    ticked,
                    self.year_badge(p, account),
                    account_text(&account.shown_name(), hide),
                    detail.to_string(),
                    None,
                    Box::new(move |page, _window, _cx| {
                        if !page.year.skipped_accounts.remove(&id) {
                            page.year.skipped_accounts.insert(id.clone());
                        }
                    }),
                    cx,
                )
            })
            .collect();
        let chosen = accounts
            .iter()
            .filter(|account| !self.year.skipped_accounts.contains(&account.id()))
            .count();
        let cancel = self.year_button(
            p,
            "accounts-year-cancel",
            "Cancel",
            false,
            Self::year_step(Step::Done),
            cx,
        );
        let go = self.year_button(
            p,
            "accounts-year-go-back",
            format!("Go back for {chosen} accounts"),
            true,
            Box::new(|page, _window, cx| page.leave_focused(cx)),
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

    fn render_year_lost(
        &mut self,
        p: &SettingsPalette,
        accounts: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let lost = self
            .year
            .lost
            .clone()
            .unwrap_or_else(|| "macbook".to_string());
        let name = COMPUTERS
            .iter()
            .find(|computer| computer.id == lost)
            .map_or("That computer", |computer| computer.name);
        let picker = computer_dropdown(
            p,
            "accounts-year-lost-computer",
            COMPUTERS
                .iter()
                .filter(|computer| !computer.this)
                .map(option)
                .collect(),
            &lost,
            ComputerDropdownLook::fixed(200.0),
            |page: &mut Self, picked, _window, cx| {
                page.year.lost = Some(picked);
                cx.notify();
            },
            window,
            cx,
        );
        let open = self.year_button(
            p,
            "accounts-year-claude",
            "Open Claude's page",
            true,
            Box::new(|_page, _window, _cx| {}),
            cx,
        );
        let again = self.year_button(
            p,
            "accounts-year-renew",
            "Approve again…",
            false,
            Self::year_step(Step::Approve),
            cx,
        );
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
                    settings_list_item_wrapped(
                        p,
                        "Which computer is gone?",
                        div()
                            .child(format!(
                                "Ghostex stops sending anything to {name} and tells it to drop them if it ever comes back."
                            ))
                            .into_any_element(),
                        Some(picker),
                    ),
                    settings_list_item_wrapped(
                        p,
                        "Delete the sign-ins at Claude",
                        div()
                            .child(format!(
                                "{name} had {accounts} accounts. Delete the Claude Code sign-ins of each one on Claude's page. Ghostex then checks that the old ones really stopped working."
                            ))
                            .into_any_element(),
                        Some(open),
                    ),
                    settings_list_item_wrapped(
                        p,
                        "Approve your accounts again",
                        div()
                            .child(format!(
                                "Deleting stops your other computers too. After {accounts} approvals they get new sign-ins by themselves."
                            ))
                            .into_any_element(),
                        Some(again),
                    ),
                ],
            )
            .map(IntoElement::into_any_element),
        );
        parts
    }
}

fn option(computer: &Computer) -> ComputerOption {
    ComputerOption {
        id: computer.id.to_string(),
        name: computer.name.to_string(),
        icon: Some(ComputerGlyph::bare(computer.icon)),
        this_computer: computer.this,
        unavailable: None,
    }
}
