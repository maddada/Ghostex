//! The rows of a computer's dialog: labelled groups (Identity, Connection, Advanced) of rows that
//! put the label on the left and the control on the right, like the Settings pages.
//!
//! CDXC:RemoteMachines 2026-12-14 DECISION: User, of the computer dialog ("This screen is very
//! ugly here please make it way better"), picked the settings-list layout (Q1512, D): a header
//! with the computer's icon, name and state, then grouped label-and-control rows, with the
//! gxserver row inside Connection so its button is never cut off at the bottom.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::InfoIcon;
use super::style::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Rgba,
    SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};

/// The width of a row's label column.
const LABEL_WIDTH: f32 = 128.0;

/// A group: its small heading over a rounded box of rows split by hairlines.
pub(super) fn list_group(
    t: &RemoteTokens,
    heading: &'static str,
    rows: Vec<AnyElement>,
) -> AnyElement {
    let line = t.edge(0.92);
    let count = rows.len();
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .when(!heading.is_empty(), |group| {
            group.child(group_heading(t, heading))
        })
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(line))
                .bg(hsla(t.card(0.42)))
                .children(rows.into_iter().enumerate().map(move |(index, row)| {
                    div()
                        .w_full()
                        .min_w_0()
                        .when(index + 1 < count, |row| {
                            row.border_b_1().border_color(hsla(line))
                        })
                        .child(row)
                        .into_any_element()
                })),
        )
        .into_any_element()
}

/// A group's heading.
pub(super) fn group_heading(t: &RemoteTokens, heading: &'static str) -> AnyElement {
    div()
        .px(px(2.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(t.muted))
        .child(crate::app::window::native_modal_kit::tr_text(heading))
        .into_any_element()
}

/// A row: the label (with its (i) on hover when it has an explanation) on the left, the control
/// on the right, and a message (an error or the reading of a value) under the control.
pub(super) fn list_row(
    t: &RemoteTokens,
    label: &'static str,
    info: Option<&str>,
    control: AnyElement,
    message: Option<(String, Option<Rgba>)>,
) -> AnyElement {
    let group = SharedString::from(format!("remote-dialog-row-{label}"));
    h_flex()
        .group(group.clone())
        .w_full()
        .min_w_0()
        .min_h(px(48.0))
        .px(px(12.0))
        .py(px(8.0))
        .gap(px(12.0))
        .items_center()
        .child(div().w(px(LABEL_WIDTH)).flex_shrink_0().child(dialog_label(
            t,
            label,
            info.map(|text| SharedString::from(text.to_string())),
            group,
        )))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(control)
                .children(message.map(|(text, color)| {
                    div()
                        .w_full()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(color.unwrap_or(t.muted)))
                        .child(text)
                })),
        )
        .into_any_element()
}

/// A row holding a whole-row switch (`dialog_switch_row`), padded like the other rows.
pub(super) fn list_switch_row(switch_row: AnyElement) -> AnyElement {
    div()
        .w_full()
        .min_h(px(48.0))
        .px(px(12.0))
        .py(px(8.0))
        .flex()
        .items_center()
        .child(switch_row)
        .into_any_element()
}

/// A row's control that is a line of text with a button at its end (Connect both ways, gxserver).
pub(super) fn text_with_action(
    t: &RemoteTokens,
    text: impl IntoElement,
    action: Option<AnyElement>,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .gap(px(8.0))
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(t.muted))
                .child(text),
        )
        .children(action.map(|action| div().flex_shrink_0().child(action)))
        .into_any_element()
}

/// The top of a computer's window: its icon, its name, and one quiet line with a green dot while it is
/// connected.
pub(super) fn dialog_header(
    t: &RemoteTokens,
    icon: ComputerGlyph,
    title: String,
    status: Option<String>,
    connected: bool,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .items_center()
        .child(
            div()
                .flex_shrink_0()
                .size(px(36.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.0))
                .border_1()
                .border_color(hsla(t.edge(0.92)))
                .bg(hsla(t.card(0.58)))
                .child(icon.element(20.0, 1.0, hsla(t.foreground))),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    h_flex()
                        .min_w_0()
                        .gap(px(4.0))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(16.0))
                                .line_height(px(20.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(t.foreground))
                                .child(title.clone()),
                        )
                        .when(status.is_none(), |line| {
                            line.child(
                                InfoIcon::new(
                                    &t.p,
                                    "new-computer-about",
                                    super::ssh_form::words::NEW_INTRO,
                                )
                                .label(tr_text(title)),
                            )
                        }),
                )
                .children(status.map(|subtitle| {
                    h_flex()
                        .min_w_0()
                        .gap(px(6.0))
                        .items_center()
                        .when(connected, |line| {
                            line.child(
                                div()
                                    .flex_shrink_0()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(hsla(t.success)),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(hsla(t.muted))
                                .child(crate::app::window::native_modal_kit::tr_text(subtitle)),
                        )
                })),
        )
        .into_any_element()
}
