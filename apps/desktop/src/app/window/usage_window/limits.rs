//! Usage's Limits view: a card per account, the closest to a limit first, every limit the same row
//! with what is used. The order, the names and the maths are the chat core's (gx-chat-core
//! `menus/limits_cards.rs`, which has the user's decisions), so the phone's Limits tab matches.
//! Q445: an account whose limits could not be read gets Try again, which reads that account again.

use ghostex_gx_chat_core::menus::limits_cards::{LimitBar, limits_cards};
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use super::UsageWindowRoot;
use super::render::{Ink, agent_logo, card, label, text};
use crate::app::helpers::titlebar_svg_icon;

/// Cards across, as on the Live page the user picked from.
const COLUMNS: u16 = 3;

impl UsageWindowRoot {
    /// The Limits view: every account the sidebar's usage strip shows, once across every
    /// computer (limits_accounts.rs).
    pub(super) fn render_limits(&self, p: Ink, cx: &mut Context<Self>) -> AnyElement {
        let now = chrono::Utc::now().timestamp_millis();
        let accounts = super::limits_accounts::limits_accounts(&self.accounts, now);
        if accounts.is_empty() {
            use crate::app::window::native_modal_kit::{
                NoticeAction, NoticeCard, NoticeColors, bind_press,
            };
            let colors = NoticeColors::new(
                crate::app::helpers::chrome_uses_light_appearance(),
                p.card.into(),
                p.line.into(),
                p.ink.into(),
                p.muted.into(),
            );
            return div()
                .mt(px(14.0))
                .child(
                    NoticeCard::new(
                        "usage-no-limits",
                        "titlebar/info-circle.svg",
                        "No limits to show",
                    )
                    .body("None of your accounts reports its limits yet.")
                    .action(NoticeAction::primary(
                        "Add an account",
                        bind_press(cx, |this: &mut Self, window, cx| {
                            this.open_accounts_settings(window, cx);
                        }),
                    ))
                    .render(&colors),
                )
                .into_any_element();
        }
        div()
            .mt(px(14.0))
            .grid()
            .grid_cols(COLUMNS)
            .items_start()
            .gap(px(12.0))
            .children(
                limits_cards(&accounts, now)
                    .into_iter()
                    .map(|limits| self.limits_card(&accounts[limits.index], limits, p, cx)),
            )
            .into_any_element()
    }

    fn limits_card(
        &self,
        account: &Value,
        limits: ghostex_gx_chat_core::menus::limits_cards::LimitsCard,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let provider = text(account, "provider");
        let machine = text(account, "titlebarMachine");
        let mut sub = crate::app::titlebar::account_usage::provider_label(provider).to_string();
        let plan = text(account, "plan");
        if !plan.is_empty() {
            sub = format!("{sub} · {plan}");
        }
        // An account on several computers is one card and names none of them.
        if !matches!(machine, "" | "local")
            && account[super::limits_accounts::ON_COMPUTERS].as_u64() <= Some(1)
        {
            sub = format!(
                "{sub} · {}",
                crate::app::titlebar::account_usage::machine_label(machine)
            );
        }
        let head = h_flex()
            .gap(px(8.0))
            .min_w_0()
            .child(titlebar_svg_icon(
                agent_logo(provider),
                15.0,
                p.agent(provider),
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.ink)
                    .child(crate::app::titlebar::account_usage::account_display_name(
                        account,
                    )),
            )
            .child(div().flex_1())
            .child(label(sub, 11.5, p.muted).flex_shrink_0());
        let body = if limits.limits.is_empty() {
            self.unread_limits(account, limits.try_again, p, cx)
        } else {
            v_flex()
                .mt(px(12.0))
                .gap(px(10.0))
                .children(limits.limits.iter().map(|bar| limit_row(bar, p)))
                .into_any_element()
        };
        let footer = self.resets_footer(account, &limits, p, cx);
        card(p)
            .min_w_0()
            .px(px(16.0))
            .py(px(14.0))
            .child(head)
            .child(body)
            .children(footer)
            .into_any_element()
    }

    /// An account with no limit to show: why, and Try again when the core says it can be read
    /// again (`LimitsCard::try_again`, the same rule as the phone's).
    fn unread_limits(
        &self,
        account: &Value,
        try_again: bool,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let failed = account["usageError"]
            .as_str()
            .is_some_and(|error| !error.trim().is_empty());
        let key = text(account, "titlebarKey").to_string();
        let trying = self.retrying.contains(&key);
        v_flex()
            .mt(px(14.0))
            .gap(px(12.0))
            .child(
                h_flex()
                    .gap(px(8.0))
                    .when(failed, |this| {
                        this.child(div().size(px(6.0)).rounded_full().bg(p.dim))
                    })
                    .child(label(
                        if failed {
                            "Could not read its limits."
                        } else {
                            "No limits reported yet."
                        },
                        12.5,
                        p.muted,
                    )),
            )
            .when(try_again, |this| {
                this.child(
                    h_flex().child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "usage-limits-retry-{key}"
                            )))
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(p.line)
                            .bg(p.raised)
                            .text_size(px(12.0))
                            .text_color(if trying { p.muted } else { p.ink })
                            .child(if trying { "Reading…" } else { "Try again" })
                            .when(!trying, |this| {
                                this.cursor_pointer()
                                    .hover(move |this| this.bg(p.line))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.read_account_again(key.clone(), cx)
                                    }))
                            }),
                    ),
                )
            })
            .into_any_element()
    }
}

/// Column widths shared by every limit row, so the bars, the numbers and the reset times line up
/// on every card (Q687).
const NAME_WIDTH: f32 = 84.0;
const VALUE_WIDTH: f32 = 64.0;
const RESET_WIDTH: f32 = 78.0;

/// One limit: its name, a bar filled with what is used, the % used (or "Used up") right-aligned,
/// and when it resets. A nearly used-up limit has a full-strength bar and a bold number; a used-up
/// one also has a bold name. No colour (Q687).
fn limit_row(bar: &LimitBar, p: Ink) -> AnyElement {
    h_flex()
        .gap(px(10.0))
        .text_size(px(12.5))
        .child(
            div()
                .w(px(NAME_WIDTH))
                .flex_shrink_0()
                .truncate()
                .text_color(if bar.used_up { p.ink } else { p.muted })
                .when(bar.used_up, |this| this.font_weight(FontWeight::SEMIBOLD))
                .child(bar.name.clone()),
        )
        .child(meter(bar, p).flex_1().min_w_0())
        .child(
            div()
                .w(px(VALUE_WIDTH))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .whitespace_nowrap()
                .text_color(p.ink)
                .when(bar.nearly_used_up, |this| {
                    this.font_weight(FontWeight::BOLD)
                })
                .child(bar.value.clone()),
        )
        .child(
            h_flex()
                .w(px(RESET_WIDTH))
                .flex_shrink_0()
                .gap(px(4.0))
                .text_size(px(12.0))
                .text_color(p.dim)
                .whitespace_nowrap()
                .when_some(bar.reset_in.as_ref(), |this, reset| {
                    this.child(titlebar_svg_icon("titlebar/refresh.svg", 11.0, p.dim))
                        .child(if reset == "due" {
                            "now".to_string()
                        } else {
                            reset.clone()
                        })
                }),
        )
        .into_any_element()
}

/// A bar filled with what is used: muted, full-strength ink once nearly used up.
fn meter(bar: &LimitBar, p: Ink) -> gpui::Div {
    div().h(px(6.0)).rounded(px(3.0)).bg(p.raised).child(
        div()
            .h_full()
            .w(relative((bar.used / 100.0) as f32))
            .rounded(px(3.0))
            .bg(if bar.nearly_used_up { p.ink } else { p.muted }),
    )
}
