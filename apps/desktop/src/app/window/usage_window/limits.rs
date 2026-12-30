//! Usage's Limits view: a card per account, in the order the user dragged them into (the closest to
//! a limit first until then), every limit the same row with what is used. The order, the names and
//! the maths are the chat core's (gx-chat-core `menus/limits_cards.rs`, which has the user's
//! decisions), so the phone's Limits tab matches; moving a card is limits_drag.rs.
//! Q445: an account whose limits could not be read gets Try again, which reads that account again.

use ghostex_gx_chat_core::menus::limits_cards::{LimitBar, LimitsCard, limits_cards_in_order};
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use super::UsageWindowRoot;
use super::render::{Ink, agent_logo, card, label, text};
use crate::app::helpers::titlebar_svg_icon;

/// Cards across at most, as on the Live page the user picked from; fewer when a card that narrow
/// would leave its bars shorter than `MIN_BAR`.
const MAX_COLUMNS: usize = 3;
/// The space between cards, across and down.
const GAP: f32 = 12.0;
/// The shortest a limit's bar may get before Limits drops a column.
const MIN_BAR: f32 = 44.0;

/// What the Limits view is drawn with: its width as last laid out, and the widest limit name,
/// value and reset time on any card (the reset with its icon), so every card's columns fit the
/// longest text and still line up.
///
/// CDXC:AgentProviders 2026-12-08 WHY:
/// The user asked to fix Limits' flicker: its first frame drew every card with fixed name, value
/// and reset widths and three cards across, then jumped once a probe measured the text and the
/// view's width. The texts are now measured while the view is built (`measured_columns`, the same
/// font the cards draw with, since nothing between the window and the cards sets one), so the
/// first frame has the right columns; only the width needs layout, and until it has been laid out
/// once the cards are drawn invisible for that one frame rather than in a guessed number of
/// columns.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct LimitsFit {
    width: f32,
    name: f32,
    value: f32,
    reset: f32,
}

impl LimitsFit {
    /// The name, value and reset columns.
    fn columns(self) -> (f32, f32, f32) {
        (self.name, self.value, self.reset)
    }

    /// The view has been laid out once, so its width (and how many cards across) is known.
    fn laid_out(self) -> bool {
        self.width > 0.0
    }

    /// How many cards across: as many as fit with a bar at least `MIN_BAR` long, up to
    /// `MAX_COLUMNS`.
    fn card_columns(self) -> usize {
        if self.width <= 0.0 {
            return MAX_COLUMNS;
        }
        let (name, value, reset) = self.columns();
        // The card's border and padding, the row's three gaps, its columns and the shortest bar.
        let card = 2.0 + 32.0 + 3.0 * ROW_GAP + name + value + reset + MIN_BAR;
        (((self.width + GAP) / (card + GAP)).floor() as usize).clamp(1, MAX_COLUMNS)
    }
}

/// CDXC:AgentProviders 2026-12-07 DECISION:
/// User, of Limits laying its cards in a grid whose rows took the tallest card's height, leaving
/// holes, with "Claude/GPT…" cut off ("wtf is this.. very bad man ... pls fix"): the cards pack in
/// columns with no holes and every name shows in full. Each card goes into the shortest column in
/// the order the chat core gives (so the first row still reads left to right; since 2026-12-08 the
/// user's saved order, limits_drag.rs), counted by its
/// folded height so opening a card's resets never moves cards between columns; the name, value
/// and reset columns take the widest text on any card, so they still line up across cards (Q687),
/// and a narrow window drops to two or one column rather than squeeze the bars.
fn masonry(cards: &[LimitsCard], columns: usize) -> Vec<Vec<usize>> {
    let mut lanes: Vec<(f32, Vec<usize>)> = vec![(0.0, Vec::new()); columns.max(1)];
    for (index, limits) in cards.iter().enumerate() {
        let Some(lane) = lanes
            .iter_mut()
            .enumerate()
            .min_by(|(a, x), (b, y)| x.0.total_cmp(&y.0).then(a.cmp(b)))
            .map(|(_, lane)| lane)
        else {
            break;
        };
        lane.0 += folded_height(limits) + GAP;
        lane.1.push(index);
    }
    lanes.into_iter().map(|(_, cards)| cards).collect()
}

/// A card's height with its resets folded, from the same sizes `limits_card` draws with.
fn folded_height(limits: &LimitsCard) -> f32 {
    const LINE: f32 = 20.0;
    let mut height = 2.0 + 28.0 + LINE;
    if limits.limits.is_empty() {
        height += 14.0 + LINE;
        if limits.try_again {
            height += 12.0 + 26.0;
        }
    } else {
        let rows = limits.limits.len() as f32;
        height += 12.0 + rows * LINE + (rows - 1.0) * 10.0;
    }
    if limits.resets_left.is_some() {
        height += 10.0 + 8.0 + 1.0 + LINE;
    }
    height
}

/// The width `text` draws at in the text style around the Limits view (read while it is laid out,
/// so it is the font the cards draw with).
fn text_width(window: &Window, text: &str, size: f32, weight: FontWeight) -> f32 {
    let mut style = window.text_style();
    style.font_weight = weight;
    let text = SharedString::from(text.to_string());
    let run = style.to_run(text.len());
    f32::from(
        window
            .text_system()
            .shape_line(text, px(size), &[run], None)
            .width,
    )
}

impl UsageWindowRoot {
    /// The Limits view: every account the sidebar's usage strip shows, once across every
    /// computer (limits_accounts.rs).
    pub(super) fn render_limits(
        &self,
        p: Ink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = chrono::Utc::now().timestamp_millis();
        let accounts = super::limits_accounts::limits_accounts(&self.accounts);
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
        let cards = limits_cards_in_order(
            &accounts,
            now,
            self.limits_order.as_deref().unwrap_or_default(),
        );
        let shown = std::rc::Rc::new(
            cards
                .iter()
                .map(|card| card.key.clone())
                .filter(|key| !key.is_empty())
                .collect::<Vec<_>>(),
        );
        let (name, value, reset) = measured_columns(window, &cards);
        let fit = LimitsFit {
            width: self.limits_fit.get().width,
            name,
            value,
            reset,
        };
        self.limits_fit.set(fit);
        let columns = fit.card_columns();
        let lanes = masonry(&cards, columns);
        let probe = self.limits_probe(columns, cx);
        let mut cards: Vec<Option<LimitsCard>> = cards.into_iter().map(Some).collect();
        h_flex()
            .relative()
            .mt(px(14.0))
            .w_full()
            .items_start()
            .gap(px(GAP))
            .when(!fit.laid_out(), |this| this.opacity(0.0))
            .child(probe)
            .children(lanes.into_iter().map(|lane| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(GAP))
                    .children(lane.into_iter().filter_map(|index| {
                        let limits = cards[index].take()?;
                        Some(self.limits_card(
                            &accounts[limits.index],
                            limits,
                            fit,
                            shown.clone(),
                            p,
                            cx,
                        ))
                    }))
            }))
            .into_any_element()
    }

    /// Draws nothing: while the view is laid out it measures the view's width, and draws Limits
    /// again when that changes how many cards go across (or on the first layout, which shows the
    /// cards).
    fn limits_probe(&self, columns: usize, cx: &mut Context<Self>) -> AnyElement {
        let cell = self.limits_fit.clone();
        let view = cx.entity().downgrade();
        gpui::canvas(
            move |bounds, _window, cx| {
                let drawn_with = cell.get();
                let fit = LimitsFit {
                    width: f32::from(bounds.size.width).round(),
                    ..drawn_with
                };
                cell.set(fit);
                if !drawn_with.laid_out() || fit.card_columns() != columns {
                    if let Some(view) = view.upgrade() {
                        cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    fn limits_card(
        &self,
        account: &Value,
        limits: LimitsCard,
        fit: LimitsFit,
        shown: std::rc::Rc<Vec<String>>,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let provider = text(account, "provider");
        let name: SharedString =
            crate::app::titlebar::account_usage::account_display_name(account).into();
        let machine = text(account, "titlebarMachine");
        let mut sub = crate::app::titlebar::account_usage::provider_label(provider).to_string();
        // CDXC:ScreenshotMode 2026-12-16 WHY: the plan inventory found plans and usage bars still
        // showing in Broadcast mode; an account's plan and how much it has used say who it is, so
        // both are left out while it is on.
        let broadcast = crate::app::screenshot_mode::screenshot_mode_on();
        let plan = if broadcast { "" } else { text(account, "plan") };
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
                    .child(name.clone()),
            )
            .child(div().flex_1())
            .child(label(sub, 11.5, p.muted).flex_shrink_0());
        let body = if broadcast {
            div()
                .mt(px(12.0))
                .child(label(
                    ghostex_i18n::tr("Usage is hidden while Broadcast mode is on.").to_string(),
                    12.0,
                    p.muted,
                ))
                .into_any_element()
        } else if limits.limits.is_empty() {
            self.unread_limits(account, limits.try_again, p, cx)
        } else {
            v_flex()
                .mt(px(12.0))
                .gap(px(10.0))
                .children(limits.limits.iter().map(|bar| limit_row(bar, fit, p)))
                .into_any_element()
        };
        let footer = self.resets_footer(account, &limits, p, cx);
        let key = limits.key.clone();
        let card = card(p)
            .min_w_0()
            .px(px(16.0))
            .py(px(14.0))
            .child(head)
            .child(body)
            .children(footer);
        self.movable_limits_card(card, key, name, shown, p, cx)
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
        let key = text(account, "titlebarKey").to_string();
        let retry_error = self.retry_errors.get(&key);
        let failed = retry_error.is_some()
            || account["usageError"]
                .as_str()
                .is_some_and(|error| !error.trim().is_empty());
        let message = if let Some(error) = retry_error {
            crate::app::screenshot_mode::masked_string(error.as_str())
        } else if failed {
            "Could not read its limits.".to_string()
        } else {
            "No limits reported yet.".to_string()
        };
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
                    .child(label(message, 12.5, p.muted)),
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

/// The widest limit name, value and reset (with its icon) on any card, in the font the cards draw
/// with, so the bars, the numbers and the reset times line up on every card (Q687).
fn measured_columns(window: &Window, cards: &[LimitsCard]) -> (f32, f32, f32) {
    let bars = || cards.iter().flat_map(|card| card.limits.iter());
    let widest = |texts: &mut dyn Iterator<Item = String>, size, weight| {
        texts
            .map(|text| text_width(window, &text, size, weight))
            .fold(0.0_f32, f32::max)
            .ceil()
            + 1.0
    };
    let name = widest(
        &mut bars().map(|bar| bar.name.clone()),
        ROW_TEXT,
        FontWeight::SEMIBOLD,
    );
    let value = widest(
        &mut bars().map(|bar| bar.value.clone()),
        ROW_TEXT,
        FontWeight::SEMIBOLD,
    )
    .max(VALUE_MIN_WIDTH);
    let reset = widest(
        &mut bars().filter_map(|bar| bar.reset_in.as_deref().map(reset_words)),
        RESET_TEXT,
        FontWeight::NORMAL,
    ) + RESET_ICON
        + RESET_ICON_GAP;
    (name, value, reset)
}

/// The value column is never narrower than this, so "8%" and "100%" cards keep one bar length.
const VALUE_MIN_WIDTH: f32 = 36.0;
const ROW_TEXT: f32 = 12.5;
const ROW_GAP: f32 = 10.0;
const RESET_TEXT: f32 = 12.0;
const RESET_ICON: f32 = 11.0;
const RESET_ICON_GAP: f32 = 4.0;

/// A reset countdown as the row writes it.
fn reset_words(reset: &str) -> String {
    if reset == "due" {
        "now".to_string()
    } else {
        reset.to_string()
    }
}

/// One limit: its name, a bar filled with what is used, the % used (or "Used up") right-aligned,
/// and when it resets. A nearly used-up limit has a full-strength bar and a semibold number; a
/// used-up one also has a semibold name in full ink. No colour (Q687). The name column is as wide
/// as the longest name on any card, so names show in full.
fn limit_row(bar: &LimitBar, fit: LimitsFit, p: Ink) -> AnyElement {
    let (name, value, reset) = fit.columns();
    h_flex()
        .gap(px(ROW_GAP))
        .text_size(px(ROW_TEXT))
        .child(
            div()
                .w(px(name))
                .min_w_0()
                .truncate()
                .text_color(if bar.used_up { p.ink } else { p.muted })
                .when(bar.used_up, |this| this.font_weight(FontWeight::SEMIBOLD))
                .child(bar.name.clone()),
        )
        .child(meter(bar, p).flex_1().min_w_0())
        .child(
            div()
                .w(px(value))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .whitespace_nowrap()
                .text_color(p.ink)
                .when(bar.nearly_used_up, |this| {
                    this.font_weight(FontWeight::SEMIBOLD)
                })
                .child(bar.value.clone()),
        )
        .child(
            h_flex()
                .w(px(reset))
                .flex_shrink_0()
                .gap(px(RESET_ICON_GAP))
                .text_size(px(RESET_TEXT))
                .text_color(p.dim)
                .whitespace_nowrap()
                .when_some(bar.reset_in.as_deref(), |this, reset| {
                    this.child(titlebar_svg_icon("titlebar/refresh.svg", RESET_ICON, p.dim))
                        .child(reset_words(reset))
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
