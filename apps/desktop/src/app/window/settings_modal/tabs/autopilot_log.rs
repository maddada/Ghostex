//! Settings > Autopilot's summary (what it did since it went on) and its log (every decision,
//! newest first, in a dialog from the Log row's Open log), from the same `/api/autopilot` answer as the rest of the page (autopilot.rs).
use super::super::fields::{
    ButtonVariant, ListItemStatus, open_log_dialog, settings_button, settings_list_item,
    settings_log_dialog, settings_log_row, settings_log_row_coming, settings_section,
    settings_section_standing, skeleton, skeleton_item, waiting_words,
};
use super::super::model::SettingsTabId;
use super::super::palette::SettingsPalette;
use super::autopilot::{AutopilotTab, LOG_PAGE, PARKED, list, padded_text, text, when};
use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

/// [`when`] with its day or month in the app's language: "Fri 21:29".
fn when_in_words(at: Option<&str>) -> String {
    let at = when(at);
    match at.split_once(' ') {
        Some((day, time)) => format!("{} {time}", ghostex_i18n::tr(day)),
        None => at,
    }
}

/// How many rows the summary had the last time (`SettingsStore::skeleton_rows`): the numbers, and
/// one for each session left for the user.
pub(crate) const SUMMARY_ROWS: &str = "autopilot/summary";

/// The rows the summary has by this answer: none while Autopilot is off and did nothing.
pub(super) fn summary_rows(view: &Value) -> usize {
    if view["config"]["enabled"] != true && list(view, "log").is_empty() {
        return 0;
    }
    1 + list(&view["summary"], "parked").len().min(PARKED)
}

/// A session left for the user that is still to come.
fn coming_parked_row(p: &SettingsPalette, index: usize) -> AnyElement {
    let likely = settings_list_item(
        p,
        Some(ListItemStatus::Warning),
        None,
        "Session",
        Some(div().child(ghostex_i18n::tr("Note")).into_any_element()),
        None,
    );
    skeleton_item(p, index, true, false, likely).into_any_element()
}

impl AutopilotTab {
    /// Four numbers since Autopilot went on: what it did, how many sessions it kept moving, what
    /// it left for the user, and what failed. Shown once it has done something.
    pub(super) fn summary_section(
        &mut self,
        p: &SettingsPalette,
        view: &Value,
        coming: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let used = self.store.read(cx).set_up_here(SettingsTabId::Autopilot);
        let last_time = (self.store.read(cx)).skeleton_rows(SUMMARY_ROWS, usize::from(used));
        let summary = &view["summary"];
        let count = |key: &str| summary[key].as_u64().unwrap_or(0);
        let on = view["config"]["enabled"].as_bool() == Some(true);
        let row_count = if coming {
            last_time
        } else {
            summary_rows(view)
        };
        if row_count == 0 {
            return None;
        }
        let tile = |value: u64, label: &str| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(p.hairline)
                .bg(p.raised)
                .child({
                    let number = div()
                        .text_size(px(20.0))
                        .line_height(px(26.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.foreground);
                    if coming {
                        h_flex().child(skeleton(p, number.child("00")))
                    } else {
                        number.child(value.to_string())
                    }
                })
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.muted)
                        .child(label.to_string()),
                )
        };
        let tiles = h_flex()
            .w_full()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(12.0))
            .child(tile(count("actions"), "Actions"))
            .child(tile(count("keptMoving"), "Sessions kept moving"))
            .child(tile(count("parkedCount"), "Left for you"))
            .child(tile(count("failed"), "Failed"));
        let mut rows: Vec<AnyElement> = vec![tiles.into_any_element()];
        if coming {
            for index in 1..row_count {
                rows.push(coming_parked_row(p, index));
            }
        }
        for parked in list(summary, "parked").into_iter().take(PARKED) {
            let note = |note: &str| {
                div().child(crate::app::screenshot_mode::masked_string(format!(
                    "{note} · {}",
                    when(parked["at"].as_str())
                )))
            };
            // What an earlier visit knew has only the length of its note.
            let note = match parked["noteLength"].as_u64() {
                Some(length) => {
                    let likely = "note ".repeat((length / 5).min(200) as usize);
                    waiting_words(p, note(&likely), 280.0, 18.2)
                }
                None => note(&ghostex_i18n::tr_sent(&text(&parked, "note"))),
            };
            rows.push(settings_list_item(
                p,
                Some(ListItemStatus::Warning),
                None,
                // Broadcast mode masks these as it does in the log.
                crate::app::screenshot_mode::masked_string(format!(
                    "{} ({})",
                    text(&parked, "title"),
                    text(&parked, "project")
                )),
                Some(note.into_any_element()),
                None,
            ));
        }
        let since = view["config"]["enabledAt"].as_str();
        settings_section_standing(
            p,
            "Summary",
            None,
            // Since when comes with the answer.
            (!coming).then(|| {
                if on {
                    ghostex_i18n::tr_args(
                        "Since Autopilot went on, {time}.",
                        &[("time", &when_in_words(since))],
                    )
                    .into()
                } else {
                    "The last 24 hours.".into()
                }
            }),
            None,
            rows,
        )
    }

    /// The Log row: the newest decision, and Open log for all of them (CDXC:Settings 2026-12-09 in
    /// fields/log_dialog.rs).
    pub(super) fn log_section(
        &mut self,
        p: &SettingsPalette,
        view: &Value,
        coming: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let open = |page: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            page.log_dialog = Some(open_log_dialog(window, cx));
            cx.notify();
        };
        let (id, label) = ("autopilot-log-open", ghostex_i18n::tr("Log"));
        if coming {
            let row = settings_log_row_coming(p, id, label, open, cx);
            return settings_section(p, "Log", None, None, vec![row]);
        }
        let log = list(view, "log");
        let summary = match log.first() {
            Some(entry) => {
                let at = when_in_words(entry["at"].as_str());
                let title = format!("{} \u{b7} {at}", text(entry, "title"));
                ghostex_i18n::tr_args("Latest: {title}", &[("title", &title)])
            }
            None => ghostex_i18n::tr("Nothing yet").to_string(),
        };
        // Only a read that failed or is late holds it: the dialog waits for the entries itself.
        let off = self.holds(cx).dimmed();
        let row = settings_log_row(p, id, label, summary, off, open, cx);
        settings_section(p, "Log", None, None, vec![row])
    }

    /// Every decision, newest first: the session, what Autopilot saw, what it did, and when. Opened
    /// before this visit's own answer, it shows with it.
    pub(super) fn log_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let handle = self.log_dialog.clone()?;
        let view = self.view.as_ref().filter(|_| self.fresh)?;
        let log = std::sync::Arc::new(list(view, "log"));
        let count = log.len().max(1);
        let more = (log.len() as u64 >= self.log_limit).then(|| {
            h_flex()
                .w_full()
                .justify_center()
                .child(settings_button(
                    p,
                    "autopilot-log-more",
                    "Show more",
                    None,
                    ButtonVariant::Outline,
                    false,
                    None,
                    |page: &mut Self, _window, cx| {
                        page.log_limit += LOG_PAGE;
                        page.call(json!({ "op": "read" }), cx);
                    },
                    cx,
                ))
                .into_any_element()
        });
        let palette = *p;
        Some(settings_log_dialog(
            p,
            "autopilot-log-dialog",
            &handle,
            "Autopilot log",
            Some("Kept 30 days. Also in ghostex autopilot log.".into()),
            None,
            count,
            move |index, _window, _cx| {
                if log.is_empty() {
                    return padded_text(
                        &palette,
                        &[(
                            "Nothing yet. Each time Autopilot acts on a session, or leaves one for you, it shows here.",
                            false,
                        )],
                    );
                }
                let entry = &log[index];
                let status = match entry["outcome"].as_str() {
                    Some("done" | "fine") => ListItemStatus::Success,
                    _ => ListItemStatus::Warning,
                };
                let detail = v_flex()
                    .gap(px(2.0))
                    // Broadcast mode masks what Autopilot saw and did (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
                    .child(div().child(crate::app::screenshot_mode::masked_string(
                        ghostex_i18n::tr_sent(&text(entry, "saw")),
                    )))
                    .child(div().text_color(palette.foreground).child(
                        crate::app::screenshot_mode::masked_string(ghostex_i18n::tr_sent(&text(
                            entry, "did",
                        ))),
                    ))
                    .child(
                        div().child(crate::app::screenshot_mode::masked_string(format!(
                            "{} · {}",
                            text(entry, "project"),
                            when(entry["at"].as_str())
                        ))),
                    );
                settings_list_item(
                    &palette,
                    Some(status),
                    None,
                    crate::app::screenshot_mode::masked_string(text(entry, "title").to_string()),
                    Some(detail.into_any_element()),
                    None,
                )
            },
            more,
            |page: &mut Self, _window, cx| {
                page.log_dialog = None;
                cx.notify();
            },
            window,
            cx,
        ))
    }
}
