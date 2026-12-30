//! "What it costs": what was spent today of the day's limit and by which service, and above which
//! price the user is asked.
use super::super::super::fields::{
    RoomSide, Spent, focus_money_field, money_field, money_input, room_for,
    settings_list_item_wrapped, settings_section, spent_dollars, spent_of_limit, spent_until_read,
};
use super::super::super::palette::SettingsPalette;
use super::services::KEY_SERVICES;
use super::snapshot::Snapshot;
use super::{LINE, MediaGenTab, words_to_come};
use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement as _, Styled as _, Window, div,
};
use serde_json::json;

const DAY_FIELD: &str = "mediaGenDailyCap";
const EACH_FIELD: &str = "mediaGenConfirmAbove";
/// The most gxserver takes (`local_set_config`).
const MOST_A_DAY: f64 = 10_000.0;
const MOST_EACH: f64 = 1_000.0;
/// The bar turns yellow from this much of the day's limit, as under Cloud Boxes.
const DAY_WARNS: f64 = 0.85;

impl MediaGenTab {
    /// CDXC:MediaGen 2026-12-28 DECISION: User, on the Media Gen page review, picked "one page": "One page, cost first. Your pictures, what they cost, which model, then plans and keys apart. The cost rows look the same as on the new Cloud Boxes page." So what is spent, the limit and what happens at the limit stand above everything that can spend, and plans the user already pays for never share a list with services that bill per picture.
    pub(super) fn cost_section(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let hidden = crate::app::screenshot_mode::screenshot_mode_on();
        let waiting = self.waiting();
        let limit_said = (self.opened.as_ref()).is_some_and(|opened| opened.limit_notice);
        let limit = money_input(
            self,
            DAY_FIELD,
            media.config.daily_cap_usd,
            MOST_A_DAY,
            |page: &mut Self, usd, cx| {
                page.change_config(json!({ "dailyCapUsd": usd }), cx);
            },
            window,
            cx,
        );
        let each = money_field(
            self,
            p,
            EACH_FIELD,
            media.config.confirm_above_usd,
            MOST_EACH,
            ghostex_i18n::tr("each"),
            waiting,
            |page: &mut Self, usd, cx| {
                page.change_config(json!({ "confirmAboveUsd": usd }), cx);
            },
            window,
            cx,
        );
        let part = media.today_spend_usd / media.config.daily_cap_usd.max(0.01);
        let today = Spent {
            amount: (!hidden).then(|| spent_dollars(media.today_spend_usd)),
            part: Some(part),
            warn: part >= DAY_WARNS,
            limit: &limit,
            for_now: None,
            no_limit: false,
            per: ghostex_i18n::tr("a day").to_string().into(),
        };
        let today = if waiting {
            spent_until_read(p, today, false, window, cx)
        } else {
            spent_of_limit(p, today, window, cx)
        };
        // Wrapped, so a long line goes on below instead of under the bar.
        let line = |text: String| div().w_full().min_w_0().child(text).into_any_element();
        let said = today_line(media, hidden, limit_said);
        let said = if waiting {
            words_to_come(p, said, 0.0, LINE, window)
        } else {
            line(said)
        };
        let rows = vec![
            settings_list_item_wrapped(
                p,
                ghostex_i18n::tr("Today").to_string(),
                room_for(
                    RoomSide::Start,
                    Some(said),
                    vec![line(longest_today(media, hidden))],
                )
                .into_any_element(),
                Some(today),
            ),
            wrapped_row(
                p,
                "Ask me before a picture, video or sound costs more than",
                "Most pictures cost 1 to 11 cents, a minute of voice up to 8 cents, 5 seconds of video 25 cents to $2.".into(),
                each,
            ),
        ];
        settings_section(p, "What it costs", None, None, rows)
    }

    /// "Raise the Limit": the day's amount is ready to be typed over.
    pub(super) fn focus_day_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        focus_money_field(self, DAY_FIELD, window, cx);
    }
}

pub(super) fn wrapped_row(
    p: &SettingsPalette,
    title: &'static str,
    line: String,
    control: AnyElement,
) -> AnyElement {
    settings_list_item_wrapped(
        p,
        ghostex_i18n::tr(title).to_string(),
        ghostex_i18n::tr(&line).to_string().into_any_element(),
        Some(control),
    )
}

/// "OpenRouter $0.20 · fal.ai $1.00. At the limit your agents ask you before each paid one."
/// Once the limit is reached, the notice above the page says what happens, if it is there
/// (`limit_said`).
fn today_line(media: &Snapshot, hidden: bool, limit_said: bool) -> String {
    let spent: Vec<String> = KEY_SERVICES
        .iter()
        .filter_map(|service| {
            let usd = *media.today_by_provider.get(service.id)?;
            (usd > 0.0).then(|| format!("{} {}", service.name, spent_dollars(usd)))
        })
        .collect();
    let mut line = Vec::new();
    if !hidden && !spent.is_empty() {
        line.push(format!("{}.", spent.join(" · ")));
    }
    let reached = media.limit_reached();
    if !reached {
        line.push(
            ghostex_i18n::tr("At the limit your agents ask you before each paid one.").to_string(),
        );
    } else if !limit_said {
        line.push(format!("{}.", ghostex_i18n::tr("Today's limit is reached")));
    }
    line.join(" ")
}

/// [`today_line`] once every service with a key has cost something: the room the row keeps.
fn longest_today(media: &Snapshot, hidden: bool) -> String {
    let mut spent = media.clone();
    spent.today_spend_usd = 0.0;
    spent.today_by_provider = KEY_SERVICES
        .iter()
        .filter(|service| {
            media
                .service(service.id)
                .is_some_and(|known| known.configured)
        })
        .map(|service| (service.id.to_string(), 88.88))
        .collect();
    today_line(&spent, hidden, false)
}
