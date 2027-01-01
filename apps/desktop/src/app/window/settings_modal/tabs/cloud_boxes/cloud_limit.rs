//! The two limits of "What it costs": how many dollars agents may start in a day, kept by gxserver
//! (server/src/cloud_boxes/runs/limits.rs, which has the user's decision), and the most for a month
//! over all boxes, a setting. Raising the daily one goes with this app's owner session
//! (`is_door_call` in app/owner_security/mod.rs).
use super::super::super::fields::{
    ButtonVariant, Spent, settings_button, settings_list_item_wrapped, spent_of_limit,
    spent_until_read,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_spend::{CAP_KEY, usd, whole};
use super::notices::DAY_REACHED;
use super::rows::{in_room_of, only_shown, plain_title, row_info};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use gpui_component::input::{InputEvent, InputState};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

const BUSY: &str = "daily-limit";
/// The bar is yellow from here on: no new box starts (`NEW_BOX_PART` in limits.rs).
const DAY_WARNS: f64 = 0.85;
/// Everything stops here (`STOP_PART` in limits.rs).
const DAY_STOPS: f64 = 0.97;

/// The answer to `runLimit`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DailyLimit {
    /// Today's.
    pub(super) limit_usd: f64,
    /// The one for every day.
    pub(super) kept_usd: f64,
    pub(super) today_usd: f64,
}

impl DailyLimit {
    fn part(&self) -> Option<f64> {
        (self.limit_usd > 0.0).then_some(self.today_usd / self.limit_usd)
    }

    /// What runs was stopped for it. A limit of 0 is a choice, not something that happened.
    pub(super) fn reached(&self) -> bool {
        self.part().is_some_and(|part| part >= DAY_STOPS)
    }
}

/// Which limit a number box holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LimitBox {
    Day,
    Month,
}

/// "20", or "20.50".
pub(super) fn amount(usd: f64) -> String {
    if usd.fract() == 0.0 {
        format!("{usd:.0}")
    } else {
        format!("{usd:.2}")
    }
}

/// A row of "What it costs": its name, a line that may wrap, and what stands at the right. `before`
/// is what the line said until something came up during the visit; its room stays.
pub(super) fn cost_row(
    p: &SettingsPalette,
    id: &str,
    title: &'static str,
    info: &'static str,
    line: AnyElement,
    before: Option<String>,
    controls: AnyElement,
) -> AnyElement {
    let title = h_flex()
        .min_w_0()
        .items_center()
        .gap(px(4.0))
        .child(plain_title(ghostex_i18n::tr(title).to_string()))
        .child(row_info(p, id, info));
    div()
        .id(gpui::SharedString::from(format!("cloud-boxes-{id}")))
        .group(format!("cloud-boxes-row-{id}"))
        .w_full()
        .child(settings_list_item_wrapped(
            p,
            title,
            in_room_of(line, before),
            Some(controls),
        ))
        .into_any_element()
}

impl CloudBoxesTab {
    pub(super) fn load_cloud_limit(&mut self, cx: &mut Context<Self>) {
        self.cloud_read::<DailyLimit>(
            "runLimit",
            json!({}),
            |cloud, result| match result {
                Ok(limit) => {
                    cloud.limit = Some(limit);
                    cloud.limit_error = None;
                }
                Err(error) => cloud.limit_error = Some(error),
            },
            cx,
        );
    }

    /// The limit for every day; a higher one for today ends with it.
    fn save_cloud_limit(&mut self, dollars: f64, cx: &mut Context<Self>) {
        if !self.cloud.busy.insert(BUSY.to_string()) {
            return;
        }
        self.cloud.failed = None;
        cx.notify();
        // Only a higher one needs to be the owner's own click.
        let raise = (self.cloud.limit.as_ref())
            .is_some_and(|now| dollars > now.kept_usd.min(now.limit_usd));
        self.cloud_rpc(
            "runLimit",
            json!({ "usd": dollars, "raise": raise }),
            Duration::from_secs(30),
            |page, result, cx| {
                page.cloud.busy.remove(BUSY);
                // The box shows what is kept now, also when this was refused.
                page.show_kept_limit(LimitBox::Day);
                match result.map(serde_json::from_value::<DailyLimit>) {
                    Ok(Ok(limit)) => {
                        page.cloud.limit = Some(limit);
                        page.cloud.overtake("runLimit");
                    }
                    Ok(Err(_)) => page.read_after_change("runLimit", cx),
                    Err(error) => page.fail(
                        BUSY,
                        ghostex_i18n::tr("Daily limit not changed"),
                        &error,
                        cx,
                    ),
                }
            },
            cx,
        );
    }

    /// The limit for a month; 0 is none.
    fn save_cap(&mut self, dollars: f64, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.update_setting(CAP_KEY, json!(dollars), cx);
        });
        self.load_cloud_spend(false, cx);
    }

    fn limit_slot(&mut self, which: LimitBox) -> &mut Option<(Entity<InputState>, String)> {
        match which {
            LimitBox::Day => &mut self.cloud.limit_input,
            LimitBox::Month => &mut self.cloud.cap_input,
        }
    }

    /// Forgets what the box was given, so the next draw writes the kept limit into it.
    fn show_kept_limit(&mut self, which: LimitBox) {
        if let Some((_, shown)) = self.limit_slot(which) {
            shown.clear();
            // No limit is an empty box, so "nothing given yet" can't be one.
            shown.push('?');
        }
    }

    pub(super) fn limit_typed(&mut self, which: LimitBox, typed: &str, cx: &mut Context<Self>) {
        let typed = typed.trim().trim_start_matches('$').trim();
        let (kept, most) = match which {
            LimitBox::Day => match &self.cloud.limit {
                Some(limit) if self.cloud.held("runLimit").is_none() => (limit.kept_usd, 1000.0),
                // Whether it is a higher one can't be said from what an earlier visit knew.
                _ => {
                    self.show_kept_limit(which);
                    cx.notify();
                    return;
                }
            },
            LimitBox::Month => (self.store.read(cx).f64(CAP_KEY).max(0.0), 10_000.0),
        };
        let dollars = match which {
            LimitBox::Month if typed.is_empty() => Some(0.0),
            _ => typed.parse::<f64>().ok(),
        };
        match dollars.filter(|dollars| (0.0..=most).contains(dollars)) {
            Some(dollars) if dollars != kept && which == LimitBox::Day => {
                self.save_cloud_limit((dollars * 100.0).round() / 100.0, cx)
            }
            Some(dollars) if dollars != kept => {
                self.save_cap(dollars.round(), cx);
                self.show_kept_limit(which);
            }
            // The same, or not an amount: what is kept comes back.
            _ => self.show_kept_limit(which),
        }
        cx.notify();
    }

    /// The number box. It saves on Enter or when it is left, never while a number is half typed: a
    /// lower limit stops what runs.
    pub(super) fn limit_input(
        &mut self,
        which: LimitBox,
        kept: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if self.limit_slot(which).is_none() {
            let input = cx.new(|cx| {
                let input = InputState::new(window, cx).default_value(kept.to_string());
                match which {
                    LimitBox::Day => input,
                    LimitBox::Month => input.placeholder(ghostex_i18n::tr("No limit")),
                }
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |page: &mut Self, input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        let typed = input.read(cx).value().to_string();
                        page.limit_typed(which, &typed, cx);
                    }
                },
            );
            self.fields.subscriptions.push(subscription);
            *self.limit_slot(which) = Some((input, kept.to_string()));
        }
        let (input, shown) = self.limit_slot(which).as_mut().expect("made above");
        let input = input.clone();
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        if shown != kept && !typing {
            *shown = kept.to_string();
            let kept = kept.to_string();
            input.update(cx, |input, cx| input.set_value(kept, window, cx));
        }
        input
    }

    /// Brings a limit into view with the cursor in its box, for a notice's Raise the Limit.
    pub(super) fn go_to_limit(
        &mut self,
        which: LimitBox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.store.update(cx, |store, cx| {
            store.scroll_to_section(SettingsTabId::CloudBoxes, "cloudSpending", cx)
        });
        if let Some((input, _)) = self.limit_slot(which) {
            let input = input.clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// "Today": what agents started, against the daily limit.
    pub(super) fn today_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut line =
            ghostex_i18n::tr("Boxes agents start. At the limit, builds stop and agents ask you.")
                .to_string();
        let mut controls = h_flex()
            .max_w_full()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(8.0));
        let held = self.cloud.held("runLimit");
        let off = self.cloud.off("runLimit", cx);
        if let Some(limit) = self.cloud.limit.clone() {
            if limit.limit_usd != limit.kept_usd {
                let today = amount(limit.limit_usd);
                let args = [("limit", today.as_str())];
                line = if limit.limit_usd > limit.kept_usd {
                    ghostex_i18n::tr_args("Raised to ${limit} for today.", &args)
                } else {
                    ghostex_i18n::tr_args("Lowered to ${limit} for today.", &args)
                };
                let kept = limit.kept_usd;
                controls = controls.child(settings_button(
                    p,
                    "cloud-boxes-limit-back",
                    ghostex_i18n::tr_args("Back to ${limit}", &[("limit", &amount(kept))]),
                    None,
                    ButtonVariant::Ghost,
                    off.or(self.cloud.busy.contains(BUSY)),
                    held.map(Into::into),
                    move |page: &mut Self, _window, cx| page.save_cloud_limit(kept, cx),
                    cx,
                ));
            }
            let input = self.limit_input(LimitBox::Day, &amount(limit.kept_usd), window, cx);
            let part = limit.part();
            controls = controls.child(spent_of_limit(
                p,
                Spent {
                    amount: (!crate::app::screenshot_mode::screenshot_mode_on())
                        .then(|| usd(limit.today_usd)),
                    part,
                    warn: part.is_some_and(|part| part >= DAY_WARNS),
                    limit: &input,
                    no_limit: self.no_month_limit(cx),
                    for_now: (limit.limit_usd != limit.kept_usd)
                        .then(|| format!("${}", amount(limit.limit_usd))),
                    per: ghostex_i18n::tr("a day").to_string().into(),
                },
                window,
                cx,
            ));
            controls = only_shown(controls, off);
        } else if self.to_come("runLimit", cx) {
            let input = self.limit_input(LimitBox::Day, "", window, cx);
            controls = controls.child(spent_until_read(
                p,
                Spent {
                    amount: (!crate::app::screenshot_mode::screenshot_mode_on()).then(|| usd(0.0)),
                    part: Some(0.0),
                    warn: false,
                    limit: &input,
                    no_limit: self.no_month_limit(cx),
                    for_now: None,
                    per: ghostex_i18n::tr("a day").to_string().into(),
                },
                false,
                window,
                cx,
            ));
        }
        let reached = self.cloud.limit.as_ref().is_some_and(DailyLimit::reached);
        let mut before = (reached && self.came_late(DAY_REACHED)).then(|| {
            let reached = ghostex_i18n::tr("Today's limit is reached").to_string();
            std::mem::replace(&mut line, reached)
        });
        // Without a limit to show, the line under the page's title says it.
        if let Some(error) =
            (self.cloud.limit_error.as_ref()).filter(|_| self.cloud.limit.is_some())
        {
            let failed = ghostex_i18n::tr_args(
                "Ghostex could not read today's costs: {error}",
                &[("error", error)],
            );
            before.get_or_insert(std::mem::replace(&mut line, failed));
        }
        if let Some(failed) = self.failure_of(BUSY) {
            line = failed.to_string();
        }
        cost_row(
            p,
            "today",
            "Today",
            "What the boxes agents run commands on and the chat boxes agents start may cost together in a day. The commands stop there, and an agent has to ask you before it starts another box. Only you can raise it.",
            line.into_any_element(),
            before,
            controls.into_any_element(),
        )
    }

    /// Whether the month has no limit: its box is empty then.
    pub(super) fn no_month_limit(&self, cx: &App) -> bool {
        self.store.read(cx).f64(CAP_KEY) <= 0.0
    }

    /// The number box of the monthly limit, with what is kept in it.
    pub(super) fn cap_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let cap = self.store.read(cx).f64(CAP_KEY);
        let shown = if cap > 0.0 { whole(cap) } else { String::new() };
        self.limit_input(LimitBox::Month, &shown, window, cx)
    }
}
