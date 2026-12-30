//! What is wrong right now, at the top of the page: a limit that stops work, and a service that
//! refused its key. Each says what still works and has the one button that helps. One that comes up
//! while the page is open would push all of it down, so until the page opens again its own row says
//! it ([`CloudBoxesTab::came_late`]).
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
pub(super) const MONTH_REACHED: &str = "cloud-boxes-month-reached";
pub(super) const DAY_REACHED: &str = "cloud-boxes-day-reached";

/// "1 January", the day after the month `YYYY-MM`.
fn next_month(month: &str) -> Option<String> {
    let first = chrono::NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").ok()?;
    let next = first.checked_add_months(chrono::Months::new(1))?;
    Some(crate::app::window::settings_modal::fields::dates::day(
        next, "%-d %B",
    ))
}

impl CloudBoxesTab {
    /// Whether the page was already drawn without this notice, so it isn't at the top.
    pub(super) fn came_late(&self, id: &str) -> bool {
        (self.cloud.top_notices.as_ref()).is_some_and(|top| !top.iter().any(|known| known == id))
    }

    pub(super) fn cloud_notices(
        &mut self,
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
        let mut ids = Vec::new();
        let mut cards = Vec::new();
        if let Some(spend) =
            (self.month_spend(cx)).filter(|spend| spend.state == CloudSpendState::Reached)
            && !self.came_late(MONTH_REACHED)
        {
            ids.push(MONTH_REACHED.to_string());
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
                NoticeCard::new(MONTH_REACHED, ICON, "This month's limit is reached")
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
            && !self.came_late(DAY_REACHED)
        {
            ids.push(DAY_REACHED.to_string());
            cards.push(
                NoticeCard::new(DAY_REACHED, ICON, "Today's limit is reached")
                    .body("Builds on boxes stopped, and agents ask you before they start one. The count starts again at midnight.")
                    .action(raise(LimitBox::Day, cx))
                    .render(&colors),
            );
        }
        for (id, name) in LISTED {
            let notice = format!("cloud-boxes-refused-{id}");
            let Some(provider) = (self.cloud.provider(id))
                .filter(|provider| provider.state == CloudProviderConnectionState::Expired)
                .filter(|_| !self.came_late(&notice))
            else {
                continue;
            };
            ids.push(notice.clone());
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
                    notice,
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
        self.cloud.top_notices.get_or_insert(ids);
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
