//! The Accounts page of Gx Air's settings: the accounts with what is left of them, Add an account and one
//! switch. An account, a sign-in and Add open the same panes as in Gx Max.

use super::super::super::super::native_modal_kit::*;
use super::super::super::air::{
    PillKind, RowText, air_card, air_intro, air_pill, air_row, air_row_to_come, air_small,
    air_switch_row,
};
use super::super::super::fields::{settings_switch, skeleton};
use super::super::super::palette::SettingsPalette;
use super::data::{Account, AccountsState, PROVIDERS, UsageWindow, day_and_time};
use super::rows::overview_windows;
use super::widgets::{account_logo, account_text, usage_bar};
use super::{AccountsTab, MachineShown, Pane};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// "Back at 11:00 AM", or with the day when it is not today.
fn back_at(window: &UsageWindow) -> Option<String> {
    let at = chrono::DateTime::parse_from_rfc3339(window.resets_at.as_deref()?).ok()?;
    let at = at.with_timezone(&chrono::Local);
    let today = at.date_naive() == chrono::Local::now().date_naive();
    let time = if today {
        crate::app::helpers::clock::moment(&at, "{time}")
    } else {
        day_and_time(at)
    };
    Some(ghostex_i18n::tr_args("Back at {time}", &[("time", &time)]))
}

/// Whether both agents go on with another account at a limit (their Gx Max rule "Switch accounts").
fn goes_on(data: &AccountsState) -> bool {
    PROVIDERS.iter().all(|provider| {
        let policy = data.defaults(provider);
        policy["enabled"] == true && policy["atLimit"] == "switch"
    })
}

impl AccountsTab {
    pub(super) fn render_air(
        &mut self,
        shown: &MachineShown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.store.read(cx).palette();
        let page = v_flex().w_full().gap(px(16.0));
        if let MachineShown::Unreachable(name) = shown {
            return page.child(self.render_unreachable_section(name, cx));
        }
        if self.sign_ins_denied(cx) {
            return page.child(self.render_access_off_section(&p, cx));
        }
        // Until the first answer it stands on what the sidebar knows, as Gx Max's page does.
        let unread = self.never_read(cx);
        let data = self.client.read(cx).data.clone();
        let data = data.or_else(|| unread.then(|| self.sidebar_accounts(cx)));
        let to_come = (data.as_ref())
            .filter(|_| unread)
            .map(|known| self.rows_to_come(known, cx))
            .unwrap_or_default();
        let providers = self.sign_in_providers(cx);
        let pane = data
            .as_ref()
            .and_then(|data| self.effective_pane(data, providers, cx))
            .filter(|pane| !matches!(pane, Pane::Rules(_)))
            .filter(|pane| !unread || super::to_come::stands_unread(pane));
        if let (Some(pane), Some(data)) = (pane, &data) {
            return page.child(self.render_focused_pane(&p, pane, data, window, cx));
        }
        let intro = match self.shown_machine_name(cx) {
            Some(name) => ghostex_i18n::tr_args(
                "These are the accounts saved on {name}.",
                &[("name", &name)],
            ),
            None => "Gx works with the AI plans you already have.".to_string(),
        };
        self.settle_page(cx);
        let page = page
            .child(air_intro(&p, intro))
            // A helper to install, as Gx Max says it.
            .children(self.render_accounts_section(true, cx));
        let Some(data) = data else {
            return page;
        };
        let accounts: Vec<Account> = data
            .chat_providers()
            .iter()
            .chain(data.usage_providers())
            .flat_map(|provider| self.settled.in_order(data.listed(provider)))
            .collect();
        if unread {
            self.settled.drew(&accounts);
        }
        let mut rows: Vec<_> = accounts
            .iter()
            .map(|account| self.air_account(&p, account, cx))
            .collect();
        let known = rows.len();
        rows.extend(
            (known..known + to_come.all())
                .map(|index| air_row_to_come(&p, format!("air-account-to-come-{index}"), index)),
        );
        let several = PROVIDERS
            .iter()
            .any(|provider| data.listed(provider).len() + to_come.of(provider) > 1);
        let add = bind_press(cx, |page: &mut Self, _, cx| page.open_add_wizard(cx));
        let kind = if rows.is_empty() {
            PillKind::Main
        } else {
            PillKind::Plain
        };
        page.when(!rows.is_empty(), |page| page.child(air_card(&p, rows)))
            .child(h_flex().child(air_pill(
                &p,
                "air-add-account",
                "Add an account",
                Some("titlebar/plus.svg"),
                kind,
                add,
            )))
            .when(several, |page| {
                page.child(air_card(&p, vec![self.air_go_on(&p, &data, cx)]))
            })
            .children(self.render_accounts_section(false, cx))
    }

    fn air_go_on(
        &self,
        p: &SettingsPalette,
        data: &AccountsState,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if self.never_read(cx) {
            let text = RowText::new("Go on with the next account")
                .about("When one runs out, work does not stop");
            let switch = skeleton(p, settings_switch(p, false, false)).into_any_element();
            return air_row(p, "air-next-account", None, text, Some(switch));
        }
        // It saves each agent's whole rule, so it waits until this visit has read them.
        let waits = self.client.read(cx).unread(cx).dimmed();
        air_switch_row(
            p,
            "air-next-account",
            RowText::new("Go on with the next account")
                .about("When one runs out, work does not stop"),
            goes_on(data),
            |page: &mut Self, on, _, cx| {
                let client = page.client.read(cx);
                let Some(data) = client.data.clone().filter(|_| client.answered) else {
                    return;
                };
                for provider in PROVIDERS {
                    let mut policy = data.defaults(provider);
                    policy["enabled"] = json!(true);
                    policy["atLimit"] = json!(if on { "switch" } else { "wait" });
                    page.account_request(
                        json!({ "operation": "defaults", "provider": provider, "policy": policy }),
                        None,
                        cx,
                    );
                }
            },
            cx,
        )
        .when(waits, |row| row.opacity(0.5))
    }

    fn air_account(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hide = self.hide_emails(cx);
        let name = account_text(&account.shown_name(), hide);
        let email = account_text(&account.email(), hide);
        let plan = account
            .shown_plan()
            .map(|plan| ghostex_i18n::tr_args("{plan} plan", &[("plan", &plan)]));
        let line = [(email != name).then_some(email), plan]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let logo = account_logo(p, &account.provider(), 20.0);
        let text = match line.is_empty() {
            true => RowText::plain(name.clone()),
            false => RowText::plain(name.clone()).line(line),
        };
        let id = account.id();
        let open = bind_press(cx, move |page: &mut Self, _, cx| {
            page.select_pane(Pane::Account(id.clone()), cx)
        });
        let wash = ui_hover_wash(p.foreground);
        let ring = ui_focus_ring_inset(p.ring);
        air_row(
            p,
            format!("air-account-{}", account.id()),
            Some(logo),
            text,
            self.air_account_end(p, account, cx),
        )
        .role(Role::Button)
        .aria_label(name)
        .cursor_pointer()
        .hover(move |row| row.bg(hsla(wash)))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |row| row.shadow(ring))
        .on_bound_press(open)
    }

    /// What is used of the plan, or the sign-in it needs.
    fn air_account_end(
        &self,
        p: &SettingsPalette,
        account: &Account,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if account.user_disabled() {
            return Some(air_small(p, tr_text("Turned off")).into_any_element());
        }
        if account.needs_sign_in()
            || account.sign_in_ends_soon()
            || account.on_token_since().is_some()
        {
            let signed_out = account.clone();
            let press = bind_press(cx, move |page: &mut Self, _, cx| {
                page.select_pane(Pane::Account(signed_out.id()), cx);
                if signed_out.usage_only() {
                    page.reconnect_usage_account(&signed_out, cx);
                } else {
                    page.start_reconnect(&signed_out, cx);
                }
            });
            return Some(air_pill(
                p,
                format!("air-sign-in-{}", account.id()),
                "Sign in",
                None,
                PillKind::Main,
                press,
            ));
        }
        // Usage is hidden in Broadcast mode.
        if crate::app::screenshot_mode::screenshot_mode_on() {
            return None;
        }
        let tightest = overview_windows(account)
            .into_iter()
            .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))?;
        let used = tightest.used_percent.clamp(0.0, 100.0);
        let back = (used >= 100.0).then(|| back_at(&tightest)).flatten();
        let words = back.unwrap_or_else(|| {
            ghostex_i18n::tr_args("{percent}% used", &[("percent", &format!("{used:.0}"))])
        });
        Some(
            h_flex()
                .items_center()
                .gap(px(12.0))
                .child(div().w(px(110.0)).flex().child(usage_bar(p, used, 5.0)))
                .child(air_small(p, words).min_w(px(78.0)).text_right())
                .into_any_element(),
        )
    }
}
