//! A Settings page's log behind a button: the page keeps one row (the log's name, a short summary
//! and Open log) and the entries open in a nested dialog that scrolls on its own (Security's
//! activity log, Collab's guest messages, Autopilot's log).
//!
//! CDXC:Settings 2026-12-09 DECISION:
//! User, on the long Settings pages that show a log: "we can move those logs to a pop up modal btw would be fine with me". Every log on a Settings page opens in this dialog from an Open log button instead of growing the page; the page shows only the row.
use super::super::super::native_modal_kit::hsla;
use super::super::palette::SettingsPalette;
use super::controls::{ButtonVariant, settings_button};
use super::dialog_sheet::settings_dialog_sheet;
use super::row::settings_list_item;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FocusHandle, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};
use gpui_component::v_flex;

/// The page's row for a log: its name, `summary` under it, and Open log, which runs `on_open`
/// (the page then keeps the focus handle [`open_log_dialog`] returns).
pub(crate) fn settings_log_row<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    label: impl Into<SharedString>,
    summary: impl Into<SharedString>,
    on_open: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let label: SharedString = label.into();
    let summary: SharedString = summary.into();
    let button = settings_button(
        p,
        id,
        "Open log",
        None,
        ButtonVariant::Outline,
        false,
        None,
        on_open,
        cx,
    );
    settings_list_item(
        p,
        None,
        None,
        label,
        Some(div().child(summary).into_any_element()),
        Some(button),
    )
}

/// A focus handle for a log dialog being opened, focused so Escape closes it.
pub(crate) fn open_log_dialog<V: 'static>(window: &mut Window, cx: &mut Context<V>) -> FocusHandle {
    let focus = cx.focus_handle();
    focus.focus(window, cx);
    focus
}

/// The dialog: `entries` (or the empty state's note) in one card, then `footer` (Show more). The
/// whole sheet scrolls; it is at most 85% of the window tall.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settings_log_dialog<V: 'static>(
    p: &SettingsPalette,
    id: &'static str,
    focus: &FocusHandle,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    entries: Vec<AnyElement>,
    footer: Option<AnyElement>,
    on_close: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let hairline = hsla(p.hairline);
    let mut body: Vec<AnyElement> = Vec::new();
    if !entries.is_empty() {
        let rows = entries.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |this| this.border_t_1().border_color(hairline))
                .child(row)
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
    body.extend(footer);
    let max_height = f32::from(window.viewport_size().height) * 0.85;
    settings_dialog_sheet(
        p,
        id,
        focus,
        title,
        description.map(|text| div().child(text).into_any_element()),
        720.0,
        Some(max_height),
        24.0,
        16.0,
        true,
        body,
        None,
        on_close,
        window,
        cx,
    )
}
