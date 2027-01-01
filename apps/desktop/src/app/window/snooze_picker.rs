//! Custom… in a Snooze menu: a small picker the menu shows in place of its rows. A number with
//! minutes, hours, days or weeks, or a date and a time; the two rows follow each other, and the
//! line under them says when the item comes back. Enter snoozes, Escape goes back to the menu.
//!
//! It is one view of a fixed size that whoever owns the menu draws inside it: the sidebar's menus
//! (native_sidebar/menus.rs), the chat's menus (native_chat/option_menu/), the Work card's menu
//! (native_chat/coordinator_board/) and the page window's ⋯ menu
//! (visual_page_modal/snooze_popover.rs).
//!
//! CDXC:Snooze 2026-12-22 DECISION:
//! User: "i want a custom snooze option please instead of 1 week". Custom… opens this picker in the
//! same menu, never a window of its own. It supersedes the Snooze until window that the session
//! menu's Pick a time… opened (2026-12-03, Q5401 "Snooze gets a Custom row with a small date and time
//! picker" and Q5886 "date and time"); its date and time are this picker's second row.
//! SEE-ALSO: packages/gx-protocol/src/snooze.rs (the lengths and what is refused),
//! apps/mobile/app/src/components/common/dialog/pickSnoozeEnd.ts (the phone's).
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Datelike as _, Days, Local, Months, NaiveDate, NaiveTime, TimeZone as _};
use ghostex_gx_protocol::snooze::{SnoozeFor, SnoozeUnit};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, svg,
};
use gpui_component::input::{Enter, Escape, IndentInline, Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};

use super::native_modal_kit::UI_RADIUS_SMALL;

/// The picker's size before the zoom; its two pages (the rows and the month) share it.
pub(crate) const SNOOZE_PICKER_WIDTH: f32 = 268.0;
pub(crate) const SNOOZE_PICKER_HEIGHT: f32 = 178.0;

const PAD_X: f32 = 6.0;
const HEADER: f32 = 28.0;
const FIELD: f32 = 30.0;
const WEEKDAYS: f32 = 18.0;
const DAY: f32 = 21.0;
const WEEKS: u64 = 6;
/// The longest number: 9999 minutes is a week.
const AMOUNT_DIGITS: usize = 4;
/// How often "in 3 hours" is worked out again while the picker is open.
const FOLLOW_CLOCK_EVERY: Duration = Duration::from_secs(15);

const AMOUNT_ERROR: &str = "Type a number.";
const TIME_ERROR: &str = "Type a time like 1:30 PM or 13:30.";

/// The menu's colours and zoom.
#[derive(Clone, Copy)]
pub(crate) struct SnoozePickerLook {
    pub(crate) foreground: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) hover: Hsla,
    pub(crate) border: Hsla,
    pub(crate) light: bool,
    pub(crate) scale: f32,
}

/// What the menu does with the picker's answer: the picked end (epoch milliseconds), or `None` to
/// go back to the lengths.
pub(crate) type SnoozePickerAnswer = Rc<dyn Fn(Option<i64>, &mut Window, &mut App)>;

/// Which of the two rows says when: the other one follows it.
#[derive(Clone, Copy, PartialEq)]
enum Picks {
    Amount,
    DateAndTime,
}

pub(crate) struct SnoozePicker {
    look: SnoozePickerLook,
    answer: SnoozePickerAnswer,
    picks: Picks,
    amount: Entity<InputState>,
    unit: SnoozeUnit,
    day: NaiveDate,
    time: Entity<InputState>,
    /// The month on screen (its first day) while the date is being picked.
    month: Option<NaiveDate>,
    _subscriptions: Vec<Subscription>,
}

impl SnoozePicker {
    pub(crate) fn new(
        look: SnoozePickerLook,
        answer: SnoozePickerAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let amount = cx.new(|cx| InputState::new(window, cx).default_value("3"));
        let time = cx.new(|cx| InputState::new(window, cx).placeholder("09:00"));
        amount.update(cx, |input, cx| {
            // Selected, so typing replaces it.
            input.set_selected_range(0..1, cx);
            input.focus(window, cx);
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &amount,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.amount_typed(window, cx);
                    }
                },
            ),
            cx.subscribe_in(&time, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.picks_date_and_time(window, cx);
                }
            }),
        ];
        let mut picker = Self {
            look,
            answer,
            picks: Picks::Amount,
            amount,
            unit: SnoozeUnit::Hours,
            day: Local::now().date_naive(),
            time,
            month: None,
            _subscriptions: subscriptions,
        };
        picker.follow_amount(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(FOLLOW_CLOCK_EVERY).await;
                if this
                    .update_in(cx, |this, window, cx| this.follow_amount(window, cx))
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        picker
    }

    /// The end as the rows say it now, or why there is none.
    fn end(&self, cx: &App) -> Result<DateTime<Local>, &'static str> {
        let now = Local::now();
        let end = match self.picks {
            Picks::Amount => end_after(self.amount.read(cx).value().trim(), self.unit, now)
                .ok_or(AMOUNT_ERROR)?,
            Picks::DateAndTime => {
                let time = parse_time(self.time.read(cx).value().trim()).ok_or(TIME_ERROR)?;
                Local
                    .from_local_datetime(&self.day.and_time(time))
                    .earliest()
                    .ok_or(TIME_ERROR)?
            }
        };
        SnoozeFor::Until(end.timestamp_millis()).ends_at(now.timestamp_millis())?;
        Ok(end)
    }

    /// The date and time show where the number lands.
    fn follow_amount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picks == Picks::Amount
            && let Ok(end) = self.end(cx)
        {
            self.day = end.date_naive();
            let time = crate::app::helpers::clock::moment(&end, "{time}");
            if self.time.read(cx).value().as_ref() != time {
                self.time
                    .update(cx, |input, cx| input.set_value(time, window, cx));
            }
        }
        cx.notify();
    }

    /// Only digits stay; a unit's first letter typed after the number picks it ("2d").
    fn amount_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.amount.read(cx).value().to_string();
        let digits: String = typed
            .chars()
            .filter(char::is_ascii_digit)
            .take(AMOUNT_DIGITS)
            .collect();
        if let Some(unit) = typed.chars().rev().find_map(unit_named) {
            self.unit = unit;
        }
        if digits != typed {
            let end = digits.len();
            self.amount.update(cx, |input, cx| {
                input.set_value(digits, window, cx);
                input.set_selected_range(end..end, cx);
            });
        }
        self.picks = Picks::Amount;
        self.follow_amount(window, cx);
    }

    fn pick_unit(&mut self, unit: SnoozeUnit, window: &mut Window, cx: &mut Context<Self>) {
        self.unit = unit;
        self.picks = Picks::Amount;
        if self.amount.read(cx).value().trim().is_empty() {
            self.amount
                .update(cx, |input, cx| input.set_value("1", window, cx));
        }
        self.amount.update(cx, |input, cx| input.focus(window, cx));
        self.follow_amount(window, cx);
    }

    /// The date or the time was set by hand: the number no longer says when, so it empties.
    fn picks_date_and_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picks = Picks::DateAndTime;
        self.amount
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn pick_day(&mut self, day: NaiveDate, window: &mut Window, cx: &mut Context<Self>) {
        self.day = day;
        self.month = None;
        self.time.update(cx, |input, cx| input.focus(window, cx));
        self.picks_date_and_time(window, cx);
    }

    fn turn_month(&mut self, forward: bool, cx: &mut Context<Self>) {
        let turned = self.month.and_then(|month| {
            if forward {
                month.checked_add_months(Months::new(1))
            } else {
                month.checked_sub_months(Months::new(1))
            }
        });
        if turned.is_some() {
            self.month = turned;
            cx.notify();
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.month.is_some() {
            return;
        }
        if let Ok(end) = self.end(cx) {
            let (answer, end) = (self.answer.clone(), end.timestamp_millis());
            // The menu may drop this view or its window with the answer.
            window.defer(cx, move |window, cx| answer(Some(end), window, cx));
        }
    }

    /// Out of the month to the rows, and from them back to the menu.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.month.take().is_some() {
            self.time.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }
        let answer = self.answer.clone();
        window.defer(cx, move |window, cx| answer(None, window, cx));
    }

    /// Tab moves between the number and the time, and never out of the menu.
    fn other_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = if self.amount.focus_handle(cx).is_focused(window) {
            &self.time
        } else {
            &self.amount
        };
        field
            .clone()
            .update(cx, |input, cx| input.focus(window, cx));
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.back(window, cx),
            "enter" if !event.is_held => self.confirm(window, cx),
            "tab" => self.other_field(window, cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn text(&self, size: f32) -> Div {
        div()
            .text_size(px(size * self.look.scale))
            .line_height(px(16.0 * self.look.scale))
    }

    fn header(&self, title: String, turns: bool, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let s = look.scale;
        h_flex()
            .h(px(HEADER * s))
            .flex_shrink_0()
            .gap(px(2.0 * s))
            .child(
                h_flex()
                    .id("snooze-picker-back")
                    .role(gpui::Role::Button)
                    .aria_label(ghostex_i18n::tr("Back").to_string())
                    .h(px(24.0 * s))
                    .pl(px(2.0 * s))
                    .pr(px(8.0 * s))
                    .gap(px(4.0 * s))
                    .rounded(px(UI_RADIUS_SMALL * s))
                    .hover(move |back| back.bg(look.hover))
                    .child(self.icon("titlebar/chevron-left.svg", 14.0))
                    .child(self.text(13.0).child(title))
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
            .child(div().flex_1())
            .when(turns, |header| {
                header
                    .child(self.month_button("Previous month", "chevron-left", false, cx))
                    .child(self.month_button("Next month", "chevron-right", true, cx))
            })
            .into_any_element()
    }

    fn month_button(
        &self,
        label: &'static str,
        icon: &'static str,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = self.look;
        div()
            .id(label)
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(label).to_string())
            .size(px(24.0 * look.scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(UI_RADIUS_SMALL * look.scale))
            .hover(move |button| button.bg(look.hover))
            .child(self.icon(&format!("titlebar/{icon}.svg"), 14.0))
            .on_click(cx.listener(move |this, _, _, cx| this.turn_month(forward, cx)))
            .into_any_element()
    }

    fn icon(&self, path: &str, size: f32) -> gpui::Svg {
        svg()
            .path(SharedString::from(path.to_string()))
            .size(px(size * self.look.scale))
            .flex_shrink_0()
            .text_color(self.look.muted)
    }

    /// A field's box: only its 1px border says it has the keyboard (CDXC:DesignSystem 2026-12-11).
    fn field(&self, focused: bool) -> Div {
        let look = self.look;
        div()
            .h(px(FIELD * look.scale))
            .flex()
            .items_center()
            .rounded(px(UI_RADIUS_SMALL * look.scale))
            .border_1()
            .border_color(if focused { look.muted } else { look.border })
            .bg(look.hover.opacity(0.6))
    }

    fn input(
        &self,
        state: &Entity<InputState>,
        width: f32,
        label: &str,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let look = self.look;
        let focused = state.focus_handle(cx).is_focused(window);
        self.field(focused)
            .w(px(width * look.scale))
            .flex_shrink_0()
            .px(px(8.0 * look.scale))
            .child(
                Input::new(state)
                    .aria_label(ghostex_i18n::tr(label).to_string())
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .w_full()
                    .p_0()
                    .text_size(px(13.0 * look.scale))
                    .text_color(look.foreground)
                    .placeholder_color(look.muted.opacity(0.6))
                    .caret_color(look.foreground),
            )
            .into_any_element()
    }

    /// The four units as one row of choices, the picked one filled. Beside the number while they
    /// fit there, on a row of their own where they don't (a narrow sidebar, longer words).
    fn units(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let s = look.scale;
        let mut row = h_flex()
            .id("snooze-picker-units")
            .role(gpui::Role::RadioGroup)
            .flex_auto()
            .min_w_0()
            .h(px(FIELD * s))
            .gap(px(2.0 * s));
        for unit in SnoozeUnit::ALL {
            let picked = self.unit == unit && self.picks == Picks::Amount;
            let label = ghostex_i18n::tr(unit.label()).to_string();
            row = row.child(
                div()
                    .id(unit.label())
                    .role(gpui::Role::RadioButton)
                    .aria_label(label.clone())
                    .aria_selected(picked)
                    .h_full()
                    .flex_auto()
                    .min_w_0()
                    .px(px(5.0 * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(UI_RADIUS_SMALL * s))
                    .text_size(px(12.0 * s))
                    .text_color(if picked { look.foreground } else { look.muted })
                    .when(picked, |unit| unit.bg(look.hover))
                    .hover(move |unit| unit.bg(look.hover))
                    .child(div().truncate().child(label))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.pick_unit(unit, window, cx)),
                    ),
            );
        }
        row.into_any_element()
    }

    fn rows(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let s = look.scale;
        let end = self.end(cx);
        let ready = end.is_ok();
        let line = match end {
            Ok(end) => ghostex_i18n::tr_args(
                "Back {when}",
                &[("when", &back_when(end, Local::now().year()))],
            ),
            Err(why) => ghostex_i18n::tr(why).to_string(),
        };
        let day = day_label(self.day, Local::now().year());
        let (fill, ink) = if look.light {
            (gpui::rgb(0x292929), gpui::rgb(0xfcfcfc))
        } else {
            (gpui::rgb(0xfcfcfc), gpui::rgb(0x292929))
        };
        v_flex()
            .size_full()
            .child(self.header(ghostex_i18n::tr("Custom").to_string(), false, cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .mt(px(8.0 * s))
                    .gap_x(px(8.0 * s))
                    .gap_y(px(4.0 * s))
                    .child(self.input(&self.amount, 52.0, "Snooze for", window, cx))
                    .child(self.units(cx)),
            )
            .child(
                h_flex()
                    .mt(px(8.0 * s))
                    .gap(px(8.0 * s))
                    .child(
                        self.field(false)
                            .id("snooze-picker-date")
                            .role(gpui::Role::Button)
                            .aria_label(format!("{}, {day}", ghostex_i18n::tr("Date")))
                            .flex_1()
                            .min_w_0()
                            .px(px(8.0 * s))
                            .gap(px(6.0 * s))
                            .hover(move |field| field.bg(look.hover))
                            .child(self.icon("modals/find/calendar-week.svg", 14.0))
                            .child(self.text(13.0).flex_1().min_w_0().truncate().child(day))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.month = this.day.with_day(1);
                                cx.notify();
                            })),
                    )
                    .child(self.input(&self.time, time_width(), "Time", window, cx)),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .h(px(28.0 * s))
                    .gap(px(8.0 * s))
                    .child(
                        self.text(12.0)
                            .flex_1()
                            .min_w_0()
                            .text_color(if ready { look.foreground } else { look.muted })
                            .child(line),
                    )
                    .child(
                        div()
                            .id("snooze-picker-confirm")
                            .role(gpui::Role::Button)
                            .aria_label(ghostex_i18n::tr("Snooze").to_string())
                            .h_full()
                            .px(px(12.0 * s))
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .rounded(px(UI_RADIUS_SMALL * s))
                            .bg(fill)
                            .text_color(ink)
                            .text_size(px(12.0 * s))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(!ready, |button| button.opacity(0.42))
                            .when(ready, |button| {
                                button.hover(|button| button.opacity(0.88)).on_click(
                                    cx.listener(|this, _, window, cx| this.confirm(window, cx)),
                                )
                            })
                            .child(ghostex_i18n::tr("Snooze").to_string()),
                    ),
            )
            .into_any_element()
    }

    /// The month: weeks from Monday, days that have passed greyed, the picked one filled.
    fn calendar(&self, month: NaiveDate, cx: &mut Context<Self>) -> AnyElement {
        let look = self.look;
        let s = look.scale;
        let today = Local::now().date_naive();
        let lead = u64::from(month.weekday().num_days_from_monday());
        let first = month.checked_sub_days(Days::new(lead)).unwrap_or(month);
        let mut names = h_flex().h(px(WEEKDAYS * s));
        for offset in 0..7 {
            names = names.child(
                self.text(11.0)
                    .flex_1()
                    .text_center()
                    .text_color(look.muted)
                    .child((first + Days::new(offset)).format("%a").to_string()),
            );
        }
        let mut page = v_flex()
            .size_full()
            .child(self.header(month.format("%B %Y").to_string(), true, cx))
            .child(names);
        for week in 0..WEEKS {
            let mut row = h_flex().h(px(DAY * s));
            for offset in 0..7 {
                let day = first + Days::new(week * 7 + offset);
                let (past, picked) = (day < today, day == self.day);
                row = row.child(
                    div()
                        .id(SharedString::from(day.to_string()))
                        .role(gpui::Role::Button)
                        .aria_label(day.format("%A %-d %B %Y").to_string())
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(UI_RADIUS_SMALL * s))
                        .text_size(px(12.0 * s))
                        .text_color(if day.month() == month.month() {
                            look.foreground
                        } else {
                            look.muted
                        })
                        .when(day == today, |day| day.font_weight(FontWeight::SEMIBOLD))
                        .when(picked, |day| day.bg(look.hover))
                        .when(past, |day| day.opacity(0.35))
                        .when(!past, |cell| {
                            cell.hover(move |cell| cell.bg(look.hover))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.pick_day(day, window, cx)
                                }))
                        })
                        .child(day.day().to_string()),
                );
            }
            page = page.child(row);
        }
        page.into_any_element()
    }
}

impl Focusable for SnoozePicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.amount.focus_handle(cx)
    }
}

impl Render for SnoozePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.look.scale;
        let page = match self.month {
            Some(month) => self.calendar(month, cx),
            None => self.rows(window, cx),
        };
        div()
            .id("snooze-picker")
            .role(gpui::Role::Group)
            .aria_label(ghostex_i18n::tr("Custom").to_string())
            .w_full()
            .h(px(SNOOZE_PICKER_HEIGHT * s))
            .flex_shrink_0()
            .px(px(PAD_X * s))
            .pb(px(4.0 * s))
            .text_color(self.look.foreground)
            // The fields take Enter, Escape and Tab as their own actions, before any key listener.
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                cx.stop_propagation();
                this.confirm(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.back(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                this.other_field(window, cx);
            }))
            .on_key_down(cx.listener(Self::key_down))
            .child(page)
    }
}

/// `amount` `unit`s from `now`: days and weeks keep the time of day over a clock change.
fn end_after(amount: &str, unit: SnoozeUnit, now: DateTime<Local>) -> Option<DateTime<Local>> {
    let amount: u32 = amount.parse().ok().filter(|amount| *amount > 0)?;
    match unit {
        SnoozeUnit::Minutes | SnoozeUnit::Hours => now.checked_add_signed(
            chrono::Duration::milliseconds(unit.millis() * i64::from(amount)),
        ),
        SnoozeUnit::Days => now.checked_add_days(Days::new(u64::from(amount))),
        SnoozeUnit::Weeks => now.checked_add_days(Days::new(7 * u64::from(amount))),
    }
}

/// `9:00`, `13:30` or `1:30 PM`, and `0900` or `9` on the 24-hour clock.
fn parse_time(text: &str) -> Option<NaiveTime> {
    if let Some((hours, minutes)) = ghostex_i18n::clock::parse(text) {
        return NaiveTime::from_hms_opt(hours, minutes, 0);
    }
    let (hours, minutes) = match text.split_once([':', '.']) {
        Some((hours, minutes)) => (hours, minutes),
        None if text.len() > 2 && text.is_ascii() => text.split_at(text.len() - 2),
        None => (text, "0"),
    };
    NaiveTime::from_hms_opt(hours.parse().ok()?, minutes.parse().ok()?, 0)
}

/// How wide the time field is: "12:30 PM", in any language, needs more than "12:30".
fn time_width() -> f32 {
    if ghostex_i18n::clock::hour24() {
        66.0
    } else {
        88.0
    }
}

fn unit_named(letter: char) -> Option<SnoozeUnit> {
    match letter.to_ascii_lowercase() {
        'm' => Some(SnoozeUnit::Minutes),
        'h' => Some(SnoozeUnit::Hours),
        'd' => Some(SnoozeUnit::Days),
        'w' => Some(SnoozeUnit::Weeks),
        _ => None,
    }
}

/// "Thu 24 Dec", with the year when it is another one.
fn day_label(day: NaiveDate, this_year: i32) -> String {
    let format = if day.year() == this_year {
        "%a %-d %b"
    } else {
        "%a %-d %b %Y"
    };
    day.format(format).to_string()
}

/// "Thu 24 Dec, 9:00 AM".
fn back_when(end: DateTime<Local>, this_year: i32) -> String {
    format!(
        "{}, {}",
        day_label(end.date_naive(), this_year),
        // The narrow line may wrap before the time, never inside it.
        crate::app::helpers::clock::moment(&end, "{time}").replace(' ', "\u{a0}")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Local> {
        Local
            .from_local_datetime(
                &chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap(),
            )
            .earliest()
            .unwrap()
    }

    #[test]
    fn a_number_and_a_unit_say_when_it_comes_back() {
        let now = at("2026-12-22 09:00");
        let back = |amount, unit| end_after(amount, unit, now).map(|end| back_when(end, 2026));
        assert_eq!(
            back("90", SnoozeUnit::Minutes).unwrap(),
            "Tue 22 Dec, 10:30\u{a0}AM"
        );
        assert_eq!(
            back("2", SnoozeUnit::Days).unwrap(),
            "Thu 24 Dec, 9:00\u{a0}AM"
        );
        assert_eq!(
            back("2", SnoozeUnit::Weeks).unwrap(),
            "Tue 5 Jan 2027, 9:00\u{a0}AM"
        );
        assert!(back("0", SnoozeUnit::Hours).is_none());
        assert!(back("", SnoozeUnit::Hours).is_none());
    }

    #[test]
    fn a_time_is_read_the_ways_people_type_it() {
        for text in ["9:00", "09:00", "0900", "900", "9", "9.00"] {
            assert_eq!(parse_time(text), NaiveTime::from_hms_opt(9, 0, 0), "{text}");
        }
        for text in ["", "25:00", "9:75", "soon"] {
            assert_eq!(parse_time(text), None, "{text}");
        }
    }
}
