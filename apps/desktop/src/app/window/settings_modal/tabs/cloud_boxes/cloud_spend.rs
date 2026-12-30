//! "What it costs": today against the daily limit (cloud_limit.rs) and this month against the
//! monthly one (Q1000, Q1001, D8), and "When boxes start and stop": the idle stop, the
//! archived-box delete and phone starts (Q1011, Q1012, D7).
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    RowSpec, Spent, reset_key, select_field, settings_section, spent_of_limit, spent_until_read,
    toggle_field,
};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_limit::cost_row;
use super::cloud_providers::LISTED;
use super::notices::MONTH_REACHED;
use super::rows::words_to_come;
use ghostex_gx_protocol::cloud_box::{CloudProviderId, CloudSpend, CloudSpendState, setting_keys};
use gpui::{AnyElement, Context, IntoElement, Window};
use serde_json::json;

pub(super) const CAP_KEY: &str = setting_keys::MONTHLY_CAP_USD;
pub(super) const IDLE_KEY: &str = setting_keys::IDLE_STOP_MINUTES;
const DELETE_KEY: &str = setting_keys::DELETE_STOPPED_AFTER_DAYS;
const PHONE_KEY: &str = setting_keys::PHONE_START_ENABLED;

pub(super) fn usd(amount: f64) -> String {
    format!("${amount:.2}")
}

/// The options of a catalog row (the Stop and Delete menus), plus the saved value when it is not
/// one of them (set with `ghostex settings set`).
pub(super) fn row_options(key: &str, saved: &str, unit: &str) -> Vec<SettingOption> {
    let mut options: Vec<SettingOption> =
        ghostex_settings_catalog::extra_pages(ghostex_settings_catalog::Platform::current())
            .into_iter()
            .flat_map(|page| page.sections)
            .flat_map(|section| section.settings)
            .find(|row| row.key == key)
            .map(|row| {
                row.options
                    .into_iter()
                    .map(|option| SettingOption {
                        label: option.label,
                        value: option.value,
                    })
                    .collect()
            })
            .unwrap_or_default();
    if !options.iter().any(|option| option.value == saved) {
        options.push(SettingOption {
            label: format!("{saved} {unit}"),
            value: saved.to_string(),
        });
    }
    options
}

pub(super) fn whole(value: f64) -> String {
    format!("{}", value.round() as i64)
}

impl CloudBoxesTab {
    pub(super) fn cloud_spending_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut rows = Vec::new();
        if show("cloudBoxesDailyLimit") {
            rows.push(self.today_row(p, window, cx));
        }
        if show("cloudBoxesSpend") || show(CAP_KEY) {
            rows.push(self.month_row(p, window, cx));
        }
        settings_section(p, "What it costs", None, None, rows).map(IntoElement::into_any_element)
    }

    /// This month's costs against the limit this page shows: gxserver's answer has the limit of its
    /// last read, which is the old one for a moment after a change.
    pub(super) fn month_spend(&self, cx: &Context<Self>) -> Option<CloudSpend> {
        let spend = self.cloud.spend.clone()?;
        let cap = self.store.read(cx).f64(CAP_KEY);
        let cap_usd = (cap > 0.0).then_some(cap);
        Some(CloudSpend {
            state: CloudSpend::state_for(spend.total_usd, cap_usd),
            cap_usd,
            ..spend
        })
    }

    /// "This month": every service's part, and their sum against the monthly limit.
    fn month_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // CDXC:ScreenshotMode 2026-12-16 WHY: the plan's inventory lists billing and spend as
        // private on a stream ("cover spend while on"), so Broadcast mode leaves the amounts out.
        let hidden = crate::app::screenshot_mode::screenshot_mode_on();
        let no_limit = self.no_month_limit(cx);
        let rule = if no_limit {
            ghostex_i18n::tr("Set a limit to stop new boxes there.")
        } else {
            ghostex_i18n::tr("At the limit no new box starts.")
        };
        let month = self.month_spend(cx);
        let reached = (month.as_ref()).is_some_and(|spend| spend.state == CloudSpendState::Reached);
        let to_come = self.to_come("spend", cx);
        let mut before = None;
        let line = match (&self.cloud.spend, &self.cloud.spend_error) {
            (Some(_), Some(error)) => ghostex_i18n::tr_args(
                "Ghostex could not read this month's costs: {error}",
                &[("error", error)],
            ),
            _ if hidden => {
                ghostex_i18n::tr("Costs are hidden while Broadcast mode is on.").to_string()
            }
            (None, _) => rule.to_string(),
            (Some(spend), None) => {
                let with_parts = |rule: &str| match service_parts(spend) {
                    parts if parts.is_empty() => rule.to_string(),
                    parts => format!("{parts}. {rule}"),
                };
                if reached && self.came_late(MONTH_REACHED) {
                    before = Some(with_parts(rule));
                    with_parts(ghostex_i18n::tr("This month's limit is reached"))
                } else {
                    with_parts(rule)
                }
            }
        };
        // Each service's part stands before the rule.
        let parts =
            Some(self.likely_parts(cx)).filter(|parts| to_come && !hidden && !parts.is_empty());
        let line = match parts {
            Some(parts) => words_to_come(p, format!("{parts}. {rule}")),
            None => line.into_any_element(),
        };
        let input = self.cap_input(window, cx);
        let spend = month.filter(|_| !hidden);
        let spend = spend.as_ref();
        let likely = (to_come && !hidden).then_some(0.0);
        let spent = Spent {
            amount: spend.map(|spend| spend.total_usd).or(likely).map(usd),
            part: match spend {
                Some(spend) => spend.cap_usd.map(|cap| spend.total_usd / cap),
                None => likely.filter(|_| !no_limit),
            },
            warn: spend.is_some_and(|spend| {
                matches!(
                    spend.state,
                    CloudSpendState::Warn | CloudSpendState::Reached
                )
            }),
            limit: &input,
            no_limit,
            for_now: None,
            per: ghostex_i18n::tr("a month").to_string().into(),
        };
        let control = if to_come {
            spent_until_read(p, spent, true, window, cx)
        } else {
            spent_of_limit(p, spent, window, cx)
        };
        cost_row(
            p,
            "this-month",
            "This month",
            "Instabox and Agent 37 count the whole account. Boat counts only Ghostex boxes. A ≈ marks Ghostex's estimate from running time. The month starts at midnight UTC. Boxes that are awake keep running at the limit; leave it empty for no limit.",
            line,
            before,
            control,
        )
    }

    /// What will most likely stand for [`service_parts`]: a part of each service that was on.
    fn likely_parts(&self, cx: &Context<Self>) -> String {
        (LISTED.iter())
            .filter(|(id, _)| self.was_on(id, cx))
            .map(|(_, name)| format!("{name} {}", usd(10.0)))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub(super) fn cloud_lifetime_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let values = self.store.read(cx).values();
        let mut rows = Vec::new();
        for (key, label, description, unit) in [
            (
                IDLE_KEY,
                "Stop idle boxes after",
                "With no agent working and no terminal open, a box pauses (Instabox or Agent 37) or stops (Boat). Sending a message wakes it.",
                "minutes",
            ),
            (
                DELETE_KEY,
                "Delete archived boxes after",
                "When every session on a box is archived, the box stops, and is deleted after this long. A box with unpushed work is kept.",
                "days",
            ),
        ] {
            if !show(key) {
                continue;
            }
            let saved = whole(values.f64(key));
            let options = row_options(key, &saved, unit);
            rows.push(select_field(
                self,
                p,
                key,
                RowSpec::new(label)
                    .description(description)
                    .keyed(&values, key),
                Some(reset_key(key)),
                &options,
                &saved,
                Some(180.0),
                move |page: &mut Self, value, _window, cx| {
                    if let Ok(number) = value.parse::<f64>() {
                        let store = page.store.clone();
                        store.update(cx, |store, cx| store.update_setting(key, json!(number), cx));
                    }
                },
                window,
                cx,
            ));
        }
        if show(PHONE_KEY) {
            rows.push(toggle_field(
                self,
                p,
                PHONE_KEY,
                RowSpec::new("Start boxes from your phone")
                    .description("Your paired phones keep your provider key, the accounts your boxes may use, Default snapshots and picked secrets in their secure storage, so they can start a box while this computer is off.")
                    .keyed(&values, PHONE_KEY),
                values.bool(PHONE_KEY),
                cx,
            ));
        }
        settings_section(p, "When boxes start and stop", None, None, rows)
            .map(IntoElement::into_any_element)
    }
}

/// "Instabox $24.10 · Agent 37 $7.30".
fn service_parts(spend: &CloudSpend) -> String {
    (spend.providers.iter())
        // The Local provider never bills; listing "$0.00" for it says nothing.
        .filter(|line| line.provider != CloudProviderId::Local)
        .map(|line| {
            let about = if line.estimated { "≈" } else { "" };
            let mut text = format!("{} {about}{}", line.provider.label(), usd(line.usd));
            if line.error.is_some() {
                text.push_str(&format!(" ({})", ghostex_i18n::tr("last read")));
            }
            text
        })
        .collect::<Vec<_>>()
        .join(" · ")
}
