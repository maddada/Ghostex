//! What something cost against its limit, at the right end of a row: a small bar, the amount, "of"
//! and the box the limit is typed in. Rows of these line up below each other.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::{settings_number_input, skeleton};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};
use gpui_component::h_flex;
use gpui_component::input::InputState;

const BAR_WIDTH: f32 = 120.0;
const LIMIT_WIDTH: f32 = 72.0;
/// Room for "No limit" in every language.
const NO_LIMIT_WIDTH: f32 = 112.0;
/// Room for "$999.99", so the amounts of two rows end at the same place.
const AMOUNT_WIDTH: f32 = 66.0;
/// Room for "a month".
const PER_WIDTH: f32 = 52.0;

pub(crate) struct Spent<'a> {
    /// "$1.90"; `None` hides it with the bar (Broadcast mode, or not read yet).
    pub(crate) amount: Option<String>,
    /// How much of the limit that is; `None` when there is no limit.
    pub(crate) part: Option<f64>,
    /// Close to the limit or past it: the bar is yellow.
    pub(crate) warn: bool,
    pub(crate) limit: &'a Entity<InputState>,
    /// A box of this group is empty and says "No limit", so all of them are wider.
    pub(crate) no_limit: bool,
    /// Today's own limit, such as "$30", while it isn't the one in the box.
    pub(crate) for_now: Option<String>,
    /// "a day", "a month", in the user's language.
    pub(crate) per: SharedString,
}

/// What of a [`Spent`] an answer still has to bring.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unread {
    Nothing,
    Amount,
    AmountAndLimit,
}

pub(crate) fn spent_of_limit(
    p: &SettingsPalette,
    spent: Spent,
    window: &Window,
    cx: &App,
) -> AnyElement {
    render(p, spent, Unread::Nothing, window, cx)
}

/// [`spent_of_limit`] before its answer: `spent` has the likely amount and part, which only give the
/// skeletons their size. The box is there already when its limit is a setting (`limit_known`).
pub(crate) fn spent_until_read(
    p: &SettingsPalette,
    spent: Spent,
    limit_known: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let unread = if limit_known {
        Unread::Amount
    } else {
        Unread::AmountAndLimit
    };
    render(p, spent, unread, window, cx)
}

fn render(
    p: &SettingsPalette,
    spent: Spent,
    unread: Unread,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let until_read = |waits: bool, of: AnyElement| {
        if waits {
            skeleton(p, of).flex_shrink_0().into_any_element()
        } else {
            of
        }
    };
    let amount_waits = unread != Unread::Nothing;
    let word = |text: SharedString| {
        div()
            .flex_shrink_0()
            .text_size(px(13.0))
            .text_color(hsla(p.muted))
            .whitespace_nowrap()
            .child(crate::app::window::native_modal_kit::tr_text(text))
    };
    // The bar gives up what a wider box takes, so the text beside them keeps its room.
    let (bar_width, limit_width) = if spent.no_limit {
        (BAR_WIDTH + LIMIT_WIDTH - NO_LIMIT_WIDTH, NO_LIMIT_WIDTH)
    } else {
        (BAR_WIDTH, LIMIT_WIDTH)
    };
    let bar = (spent.part.filter(|_| spent.amount.is_some()))
        .map(|part| until_read(amount_waits, spent_bar(p, bar_width, part, spent.warn)));
    let before_box = match (&spent.for_now, &spent.amount) {
        (Some(_), _) => ghostex_i18n::tr("then $"),
        (None, Some(_)) => ghostex_i18n::tr("of $"),
        (None, None) => "$",
    };
    let for_now = spent.for_now.filter(|_| spent.amount.is_some());
    h_flex()
        .max_w_full()
        .flex_wrap()
        .justify_end()
        .items_center()
        .gap(px(8.0))
        .children(bar)
        .children(spent.amount.map(|amount| {
            let amount = div()
                .min_w(px(AMOUNT_WIDTH))
                .text_right()
                .text_size(px(14.0))
                .text_color(hsla(p.foreground))
                .whitespace_nowrap()
                .child(amount);
            until_read(amount_waits, amount.into_any_element())
        }))
        .children(for_now.map(|limit| {
            div()
                .flex_shrink_0()
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .whitespace_nowrap()
                .child(ghostex_i18n::tr_args("of {limit},", &[("limit", &limit)]))
        }))
        // One piece, so a narrow window never leaves "a day" alone on the next line.
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.0))
                .child(word(before_box.to_string().into()))
                .child(until_read(
                    unread == Unread::AmountAndLimit,
                    settings_number_input(p, spent.limit, limit_width, window, cx),
                ))
                .child(word(spent.per).min_w(px(PER_WIDTH))),
        )
        .into_any_element()
}

fn spent_bar(p: &SettingsPalette, width: f32, part: f64, warn: bool) -> AnyElement {
    let part = part.clamp(0.0, 1.0) as f32;
    let fill = if warn {
        p.agent_flag_warning_yellow()
    } else {
        p.foreground_alpha(0.55)
    };
    div()
        .flex_shrink_0()
        .w(px(width))
        .h(px(5.0))
        .rounded(px(3.0))
        .overflow_hidden()
        .bg(hsla(p.foreground_alpha(0.12)))
        // Something spent always shows.
        .when(part > 0.0, |bar| {
            bar.child(
                div()
                    .h_full()
                    .w(gpui::relative(part.max(0.02)))
                    .rounded(px(3.0))
                    .bg(hsla(fill)),
            )
        })
        .into_any_element()
}
