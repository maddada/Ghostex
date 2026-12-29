//! What is wrong right now, at the top of the page: a limit that stops work, and a service that
//! refused its key. Each says what still works and has the one button that helps.
use super::super::super::fields::notice::settings_notice_colors;
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_limit::LimitBox;
use super::cloud_providers::{LISTED, connects_by_key};
use crate::app::window::native_modal_kit::{NoticeAction, NoticeCard, bind_press};
use ghostex_gx_protocol::cloud_box::{CloudProviderConnectionState, CloudSpendState};
use gpui::{AnyElement, Context};

const ICON: &str = "titlebar/alert-circle.svg";

/// "1 January", the day after the month `YYYY-MM`.
fn next_month(month: &str) -> Option<String> {
    let first = chrono::NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").ok()?;
    let next = first.checked_add_months(chrono::Months::new(1))?;
    Some(next.format("%-d %B").to_string())
}

impl CloudBoxesTab {
    pub(super) fn cloud_notices(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = settings_notice_colors(p);
        let raise = |which: LimitBox, cx: &mut Context<Self>| {
            NoticeAction::primary(
                "Raise the Limit",
                bind_press(cx, move |page: &mut Self, window, cx| {
                    page.go_to_limit(which, window, cx)
                }),
            )
        };
        let mut cards = Vec::new();
        if let Some(spend) =
            (self.month_spend(cx)).filter(|spend| spend.state == CloudSpendState::Reached)
        {
            let body = match next_month(&spend.month) {
                Some(day) => ghostex_i18n::tr_args(
                    "No new box starts until {day} unless you raise it. Boxes that are awake keep running.",
                    &[("day", &day)],
                ),
                None => ghostex_i18n::tr(
                    "No new box starts until you raise it. Boxes that are awake keep running.",
                )
                .to_string(),
            };
            cards.push(
                NoticeCard::new(
                    "cloud-boxes-month-reached",
                    ICON,
                    "This month's limit is reached",
                )
                .body(body)
                .action(raise(LimitBox::Month, cx))
                .render(&colors),
            );
        }
        if self
            .cloud
            .limit
            .as_ref()
            .is_some_and(|limit| limit.reached())
        {
            cards.push(
                NoticeCard::new("cloud-boxes-day-reached", ICON, "Today's limit is reached")
                    .body("Builds on boxes stopped, and agents ask you before they start one. The count starts again at midnight.")
                    .action(raise(LimitBox::Day, cx))
                    .render(&colors),
            );
        }
        for (id, name) in LISTED {
            let Some(provider) = (self.cloud.provider(id))
                .filter(|provider| provider.state == CloudProviderConnectionState::Expired)
            else {
                continue;
            };
            let (body, button) = if connects_by_key(provider) {
                (
                    "Ghostex can't see or stop its boxes until you paste a new one.",
                    "Paste a New Key",
                )
            } else {
                (
                    "Ghostex can't see or stop its boxes until you connect it again.",
                    "Connect Again",
                )
            };
            cards.push(
                NoticeCard::new(
                    format!("cloud-boxes-refused-{id}"),
                    ICON,
                    ghostex_i18n::tr_args("{service} refused your key", &[("service", name)]),
                )
                .body(body)
                .action(
                    NoticeAction::primary(
                        button,
                        bind_press(cx, move |page: &mut Self, _window, cx| {
                            page.start_connect(id, cx);
                            page.store.update(cx, |store, cx| {
                                store.scroll_to_section(
                                    SettingsTabId::CloudBoxes,
                                    "cloudProviders",
                                    cx,
                                )
                            });
                        }),
                    )
                    .busy(self.cloud.busy.contains(id)),
                )
                .render(&colors),
            );
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::next_month;

    #[test]
    fn the_limit_ends_with_the_first_of_the_next_month() {
        assert_eq!(next_month("2026-12").as_deref(), Some("1 January"));
        assert_eq!(next_month("2027-01").as_deref(), Some("1 February"));
        assert_eq!(next_month(""), None);
    }
}
