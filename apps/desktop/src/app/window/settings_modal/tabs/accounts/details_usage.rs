//! Usage of the account in focus, its limit resets (resets_row.rs) last.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ROW_PADDING_X, settings_note_row, settings_section, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::AccountsTab;
use super::data::{Account, UsageWindow};
use super::rows::{overview_windows, reset_mark};
use super::widgets::{account_text, card_label, usage_bar, usage_label_column};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;

impl AccountsTab {
    pub(super) fn detail_usage(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // CDXC:ScreenshotMode 2026-12-16 WHY: the plan's inventory found an account's plan and
        // usage still showing in Broadcast mode; they say who the account is, so its usage block
        // is left out while Broadcast mode is on (in app/screenshot_mode.rs).
        if account.user_disabled()
            || account.needs_sign_in()
            || crate::app::screenshot_mode::screenshot_mode_on()
        {
            return None;
        }
        let bars = account.usage_bars();
        let main = overview_windows(account);
        let extra = bars
            .into_iter()
            .filter(|w| !main.iter().any(|a| a.id == w.id && a.model == w.model));
        let windows: Vec<UsageWindow> = main.iter().cloned().chain(extra).collect();
        let client = self.client.read(cx);
        let busy = client.off(cx).or(client.refreshing);
        let mut rows = usage_rows(p, &windows, window);
        // A one-year sign-in can't read its own usage: a refresh finds nothing newer.
        let own_reading = account.raw["longToken"].is_null();
        let note = if let Some(error) = account.usage_error() {
            Some(account_text(&error, self.hide_emails(cx)))
        } else {
            // An older reading says so by its age beside Refresh.
            rows.is_empty().then(|| "No usage reading yet".to_string())
        };
        // Without a reading, the room of the two rows that come with one.
        let room = if rows.is_empty() { 81.0 } else { 0.0 };
        rows.extend(note.map(|note| {
            div()
                .min_h(px(room))
                .child(settings_note_row(p, note))
                .into_any_element()
        }));
        let refresh = own_reading
            .then(|| self.render_refresh(p, "accounts-detail-refresh", Some(account), cx));
        rows.extend(self.reset_rows(p, account, busy, cx));
        settings_section(p, "Usage", None, refresh, rows).map(IntoElement::into_any_element)
    }
}

/// Usage windows as rows, their names in one column (`usage_label_column` in widgets.rs).
pub(super) fn usage_rows(
    p: &SettingsPalette,
    windows: &[UsageWindow],
    window: &mut Window,
) -> Vec<AnyElement> {
    let labels: Vec<String> = windows.iter().map(card_label).collect();
    let (column, cut) = usage_label_column(&labels, 14.0, window);
    windows
        .iter()
        .zip(labels)
        .enumerate()
        .map(|(index, (usage, label))| usage_row(p, usage, label, column, cut.then_some(index)))
        .collect()
}

/// One usage window as a row: its name, the bar, what is used and when it starts over. `tooltip`
/// names the row when its name may be cut.
fn usage_row(
    p: &SettingsPalette,
    window: &UsageWindow,
    label: String,
    column: f32,
    tooltip: Option<usize>,
) -> AnyElement {
    let used = window.used_percent.clamp(0.0, 100.0);
    h_flex()
        .w_full()
        .min_h(px(40.0))
        .px(px(ROW_PADDING_X))
        .gap(px(16.0))
        .items_center()
        .text_size(px(13.0))
        .child(
            div()
                .id(("account-usage-label", tooltip.unwrap_or(0)))
                .w(px(column))
                .flex_shrink_0()
                .truncate()
                .text_size(px(14.0))
                .text_color(hsla(p.foreground))
                .when(tooltip.is_some(), |this| {
                    this.tooltip(tooltip_text(label.clone()))
                })
                .child(tr_text(label)),
        )
        .child(usage_bar(p, used, 5.0))
        .child(
            div()
                .w(px(40.0))
                .flex_shrink_0()
                .text_right()
                .text_color(hsla(p.foreground))
                .child(format!("{}%", used.round() as i64)),
        )
        .child(
            div()
                .w(px(96.0))
                .flex_shrink_0()
                .children(reset_mark(p, window, used >= 100.0)),
        )
        .into_any_element()
}
