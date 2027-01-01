//! A Settings page's log behind a button: the page keeps one row (the log's name, a short summary
//! and Open log) and the entries open in a nested dialog that scrolls on its own (Security's
//! activity log, Collab's guest messages, Autopilot's log).
//!
//! CDXC:Settings 2026-12-09 DECISION:
//! User, on the long Settings pages that show a log: "we can move those logs to a pop up modal btw would be fine with me". Every log on a Settings page opens in this dialog from an Open log button instead of growing the page; the page shows only the row.
use super::super::super::native_modal_kit::{app_vertical_scrollbar, hsla};
use super::super::palette::SettingsPalette;
use super::controls::{ButtonVariant, settings_button};
use super::dialog_sheet::settings_dialog_sheet;
use super::row::settings_list_item;
use super::steady::{Off, skeleton};
use crate::app::screenshot_mode::screenshot_mode_on;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, FocusHandle, IntoElement, ListAlignment, ListState,
    ParentElement as _, SharedString, Styled as _, Window, div, list, px,
};
use gpui_component::v_flex;
use std::cell::Cell;
use std::rc::Rc;

/// Small logs stay auto-sized in the scrolling sheet; larger ones virtualize via `gpui::list`.
const VIRTUALIZE_AFTER: usize = 12;

/// Focus and virtualized scroll state for an open log dialog (`open_log_dialog`).
#[derive(Clone)]
pub(crate) struct LogDialogHandle {
    pub(crate) focus: FocusHandle,
    list: ListState,
    count: Rc<Cell<usize>>,
}

/// A row's `summary` as the screen shows it. It may hold the newest entry, so it follows Broadcast
/// mode as the entries in the dialog do.
fn shown_summary(summary: &str, broadcast_mode: bool) -> String {
    if broadcast_mode {
        ghostex_gx_chat_core::screen_mask::mask_text(summary).into_owned()
    } else {
        summary.to_string()
    }
}

/// The page's row for a log: its name, `summary` under it, and Open log, which runs `on_open`
/// (the page then keeps the handle [`open_log_dialog`] returns) unless it is `off`.
pub(crate) fn settings_log_row<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    summary: impl Into<SharedString>,
    off: impl Into<Off>,
    on_open: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let summary: SharedString = summary.into();
    let summary = shown_summary(&summary, screenshot_mode_on());
    let summary = div().child(summary);
    log_row(p, id, label.into(), summary, off.into(), on_open, cx)
}

/// [`settings_log_row`] while the log is still to come: what stands under its name is a skeleton.
pub(crate) fn settings_log_row_coming<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    on_open: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let likely = div().child(ghostex_i18n::tr("Nothing yet"));
    let summary = div().flex().child(skeleton(p, likely));
    log_row(p, id, label.into(), summary, Off::No, on_open, cx)
}

fn log_row<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    label: SharedString,
    summary: Div,
    off: Off,
    on_open: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let button = settings_button(
        p,
        id,
        "Open log",
        None,
        ButtonVariant::Outline,
        off,
        None,
        on_open,
        cx,
    );
    settings_list_item(
        p,
        None,
        None,
        label,
        Some(summary.into_any_element()),
        Some(button),
    )
}

/// A handle for a log dialog being opened, focused so Escape closes it.
pub(crate) fn open_log_dialog<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
) -> LogDialogHandle {
    let focus = cx.focus_handle();
    focus.focus(window, cx);
    LogDialogHandle {
        focus,
        list: ListState::new(0, ListAlignment::Top, px(240.0)),
        count: Rc::new(Cell::new(0)),
    }
}

/// The dialog: `count` entries rendered lazily via `render_row` in one card, then `footer`
/// (Show more). Short logs auto-fit the sheet; longer logs virtualize inside the card so
/// hundreds or thousands of entries scroll without laying out offscreen rows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_log_dialog<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    handle: &LogDialogHandle,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    banner: Option<AnyElement>,
    count: usize,
    render_row: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
    footer: Option<AnyElement>,
    on_close: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let hairline = hsla(p.hairline);
    let max_height = f32::from(window.viewport_size().height) * 0.85;
    let virtualized = count > VIRTUALIZE_AFTER;
    let mut body: Vec<AnyElement> = Vec::new();
    let has_banner = banner.is_some();
    if let Some(banner) = banner {
        body.push(
            v_flex()
                .w_full()
                .rounded(px(10.0))
                .border_1()
                .border_color(hairline)
                .bg(hsla(p.raised))
                .overflow_hidden()
                .child(banner)
                .into_any_element(),
        );
    }
    if count > 0 {
        if virtualized {
            let previous = handle.count.get();
            if previous != count {
                if previous > 0 && count > previous {
                    handle.list.splice(previous..previous, count - previous);
                } else {
                    handle.list.reset(count);
                }
                handle.count.set(count);
            }
            let overhead = 140.0
                + if footer.is_some() { 50.0 } else { 0.0 }
                + if has_banner { 60.0 } else { 0.0 };
            let list_height = (max_height - overhead).max(240.0);
            let rows_list = list(handle.list.clone(), move |index, window, cx| {
                div()
                    .w_full()
                    .when(index > 0, |this| this.border_t_1().border_color(hairline))
                    .child(render_row(index, window, cx))
                    .into_any_element()
            })
            .size_full();
            body.push(
                div()
                    .relative()
                    .w_full()
                    .h(px(list_height))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(hairline)
                    .bg(hsla(p.raised))
                    .overflow_hidden()
                    .child(rows_list)
                    .child(app_vertical_scrollbar(&handle.list))
                    .into_any_element(),
            );
        } else {
            let rows = (0..count).map(|index| {
                div()
                    .w_full()
                    .when(index > 0, |this| this.border_t_1().border_color(hairline))
                    .child(render_row(index, window, cx))
            });
            body.push(
                v_flex()
                    .w_full()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(hairline)
                    .bg(hsla(p.raised))
                    .overflow_hidden()
                    .children(rows)
                    .into_any_element(),
            );
        }
    }
    body.extend(footer);
    settings_dialog_sheet(
        p,
        id,
        &handle.focus,
        title,
        description.map(|text| div().child(text).into_any_element()),
        720.0,
        Some(max_height),
        24.0,
        16.0,
        !virtualized,
        body,
        None,
        on_close,
        window,
        cx,
    )
}

#[cfg(test)]
mod tests {
    use super::shown_summary;
    use crate::app::broadcast_known_values::{contribute, values};

    #[test]
    fn the_newest_entry_in_a_row_follows_broadcast_mode() {
        contribute("logRowTest", values(["Quillon Farrow"]));
        let private = [
            "quillon@harbour-shop.example",
            "sk-ant-api03-AbCdEf0123456789AbCdEf0123456789",
            "Quillon Farrow",
        ];
        // The preview program compiles this page too, but keeps no list of private names
        // (bin/native_modal_demo/updates_menu_app.rs).
        let keeps_names = !module_path!().starts_with("native_modal_demo::");
        for secret in private {
            let summary = format!("Latest: Guest: use {secret} please");
            assert_eq!(shown_summary(&summary, false), summary);
            if secret == "Quillon Farrow" && !keeps_names {
                continue;
            }

            let shown = shown_summary(&summary, true);
            assert!(!shown.contains(secret), "{shown}");
            assert!(shown.starts_with("Latest: Guest: use "), "{shown}");
            assert!(shown.ends_with(" please"), "{shown}");
        }
        assert_eq!(shown_summary("Nothing yet", true), "Nothing yet");
        contribute("logRowTest", []);
    }
}
