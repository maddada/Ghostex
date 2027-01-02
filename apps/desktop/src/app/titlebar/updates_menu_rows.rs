//! What the top bar's Updates list and its button draw for each state: an item updating shows a
//! spinner and its step, a failed one a red icon whose tooltip says why and a dismiss button, and
//! the button itself turns red while a failure stands and spins while an update runs.
//!
//! CDXC:Updates 2026-11-06 DECISION:
//! User, of the top bar's Updates list: "when i click update on one of these please show a spinner next to it and show spinner on the download button and show red update button if failed to update until i dismiss that failure notice (should be icon with tooltip for the one that failed". A row's click runs (or retries) its update and the list stays open on its spinner; a dismissed failure stays hidden, in every window and on the Settings page, until that item's next update.
//! SEE-ALSO: app/updates/mod.rs (the list, dismissals), server/src/updates/store.rs (gxserver's dismissals).
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Action, AnyElement, ElementId, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px, svg,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use crate::app::actions::{
    DismissGpuiTitlebarUpdateFailure, RunGpuiTitlebarUpdateItem, RunGpuiTitlebarUpdates,
};
use crate::app::consts::{
    TITLEBAR_ICON_DOWNLOAD, TITLEBAR_ICON_UPDATE_BUTTON, TITLEBAR_POPUP_MENU_ITEM_PADDING_X,
    TITLEBAR_POPUP_MENU_ROW_HEIGHT, TITLEBAR_POPUP_MENU_ROW_ICON_SIZE, TITLEBAR_UPDATE_ICON_SIZE,
};
use crate::app::helpers::{
    titlebar_active_text_color, titlebar_button_hover_color, titlebar_inactive_text_color,
    titlebar_popup_menu_destructive, titlebar_popup_menu_foreground,
    titlebar_popup_standard_menu_row, titlebar_tooltip, titlebar_update_available_color,
    titlebar_update_quiet_color,
};
use crate::app::window::native_modal_kit::modal_spinner;
use crate::app::window::settings_modal::fields::{is_long_value, short_version};

pub(crate) const UPDATES_MENU_HEADER_HEIGHT: f32 = 52.0;
/// The menu's own padding (`titlebar_popup_menu_with_scroll_behavior`) on each side of a row.
const MENU_PADDING_X: f32 = 6.0;

/// What a row may draw across, given the menu's width: a menu item sizes itself to its content, so
/// text longer than this would push the row (and its version) past the popup's edge instead of
/// being cut with an ellipsis.
fn row_content_width(menu_width: f32) -> f32 {
    (menu_width - 2.0 * (MENU_PADDING_X + TITLEBAR_POPUP_MENU_ITEM_PADDING_X)).max(0.0)
}
const ICON_FAILED: &str = "titlebar/alert-circle.svg";
const ICON_LOCK: &str = "titlebar/lock.svg";
const ICON_DISMISS: &str = "modals/kit/x.svg";
/// A failure's reason in its tooltip is cut here; the Settings page shows all of it.
const REASON_MAX_CHARS: usize = 220;

fn text<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item[key].as_str().filter(|text| !text.is_empty())
}

/// What an item's row says on its right: Retry or Failed, Needs you, its step while it updates,
/// or the new version. It never shrinks, so a build id or a CLI's whole sentence would push the
/// name out of the row: the version is shortened as on the Settings page, and a sentence is left out.
fn item_trailing(item: &Value) -> String {
    match item["state"].as_str() {
        Some("failed") if item["canUpdate"] == true => "Retry".to_string(),
        Some("failed") => "Failed".to_string(),
        Some("needsYou") => "Needs you".to_string(),
        Some("updating") => text(item, "progress").unwrap_or("Updating…").to_string(),
        _ => text(item, "latest")
            .and_then(short_version)
            .or_else(|| {
                text(item, "summary")
                    .filter(|summary| !is_long_value(summary))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "Update".to_string()),
    }
}

/// The most of a row its right side takes: an update's step comes from its installer and can be long.
const TRAILING_MAX_SHARE: f32 = 0.6;

/// What the right side says in full, for its tooltip, when the row shows it shortened.
fn item_trailing_full(item: &Value) -> Option<String> {
    let full = match item["state"].as_str() {
        Some("failed" | "needsYou") => None,
        Some("updating") => text(item, "progress"),
        _ => text(item, "latest"),
    }?;
    is_long_value(full).then(|| full.to_string())
}

/// The row's name; an item of another computer says which one ("Claude Code · Linux box"), while
/// a computer's own Ghostex row is already named after it.
pub(crate) fn item_label(item: &Value) -> String {
    let name = text(item, "name").unwrap_or_default();
    let other_computer = text(item, "computer").is_some_and(|computer| computer != "local");
    match text(item, "computerName") {
        Some(computer) if other_computer && item["kind"] != "machine" => {
            format!("{name} · {computer}")
        }
        _ => name.to_string(),
    }
}

/// The tooltip of a failed item's icon, in plain words.
fn failure_reason(item: &Value) -> String {
    let reason = text(item, "error").unwrap_or("The update failed.").trim();
    let mut reason: String = reason.chars().take(REASON_MAX_CHARS).collect();
    if reason.chars().count() == REASON_MAX_CHARS {
        reason.push('…');
    }
    format!("Update failed: {reason}")
}

/// `other_computers`: some of the items are another computer's, so the line says every computer.
/// `menu_width`: the menu's width, so a long line is cut with an ellipsis inside its padding.
pub(crate) fn updates_menu_header(
    count: usize,
    failed: usize,
    other_computers: bool,
    password_line: Option<String>,
    menu_width: f32,
) -> impl IntoElement {
    let subtitle: gpui::SharedString = match failed {
        0 if password_line.is_some() => password_line.unwrap_or_default(),
        0 if other_computers => {
            "Ghostex, the agents you use and what failed, on every computer.".to_string()
        }
        0 => "Ghostex, the agents you use and what failed.".to_string(),
        1 => "1 update failed. Point at its icon to see why.".to_string(),
        failed => format!("{failed} updates failed. Point at an icon to see why."),
    }
    .into();
    let tooltip_text = subtitle.clone();
    v_flex()
        .w(px(row_content_width(menu_width)))
        .min_h(px(UPDATES_MENU_HEADER_HEIGHT))
        .justify_center()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(titlebar_active_text_color())
                .child(if count == 1 {
                    "1 update".to_string()
                } else {
                    format!("{count} updates")
                }),
        )
        .child(
            div()
                .id("updates-menu-subtitle")
                .min_w_0()
                .max_w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(if failed > 0 {
                    titlebar_popup_menu_destructive()
                } else {
                    titlebar_inactive_text_color()
                })
                .child(subtitle)
                .tooltip(move |window, cx| titlebar_tooltip(tooltip_text.clone(), window, cx)),
        )
}

/// A row's whole face, edge to edge over the menu row's padding. Its click runs `action` itself
/// instead of the menu's activation, which would close the list before the spinner shows.
fn keep_open_row(
    id: impl Into<ElementId>,
    action: impl Action + Clone,
    child: impl IntoElement,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .flex_1()
        .min_w_0()
        .min_h(px(TITLEBAR_POPUP_MENU_ROW_HEIGHT))
        .items_center()
        .mx(px(-TITLEBAR_POPUP_MENU_ITEM_PADDING_X))
        .px(px(TITLEBAR_POPUP_MENU_ITEM_PADDING_X))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            window.dispatch_action(action.boxed_clone(), cx);
        })
        .child(child)
}

fn row_spinner() -> AnyElement {
    div()
        .flex_shrink_0()
        .size(px(15.0))
        .flex()
        .items_center()
        .justify_center()
        .child(modal_spinner(titlebar_popup_menu_foreground().to_rgb()))
        .into_any_element()
}

/// `menu_width`: the menu's width; the name is cut to leave the version its room.
///
/// CDXC:Updates 2026-12-03 FIX:
/// User, of a failed row's red icon: "i dont see the error when i hover on the i icon". The list is its own pop-up window with no GPUI Kit `Root` (titlebar_panels.rs), so a managed tooltip, which asks the window's `Root` for its tooltip overlay, never showed: not the reason, the name, Dismiss or the header line. The list's tooltips are the element's own (`.tooltip`), which the tooltip host window draws for this list (`host_window_tooltips_always`), as the links card's do.
pub(crate) fn updates_menu_item_row(item: &Value, menu_width: f32) -> AnyElement {
    let id = text(item, "id").unwrap_or_default().to_string();
    let state = item["state"].as_str().unwrap_or_default();
    let failed = state == "failed";
    let updating = state == "updating";
    let reason: gpui::SharedString = failure_reason(item).into();
    let error = text(item, "error").unwrap_or_default().to_string();
    let label: gpui::SharedString = item_label(item).into();
    let label_tooltip = label.clone();
    // An update that needs the password on its computer, waiting for its click.
    let needs_password = item["passwordUpdate"] == true && state == "available";
    let lock_tooltip: gpui::SharedString = format!(
        "Needs your password on {}.",
        text(item, "computerName")
            .filter(|_| text(item, "computer").is_some_and(|computer| computer != "local"))
            .unwrap_or("this computer")
    )
    .into();
    let row = h_flex()
        .w(px(row_content_width(menu_width)))
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            // The name gives way first: the version and any badge beside it keep their width.
            div()
                .id(ElementId::Name(format!("updates-name-{id}").into()))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(13.0))
                .text_color(titlebar_popup_menu_foreground())
                .child(label)
                .tooltip(move |window, cx| titlebar_tooltip(label_tooltip.clone(), window, cx)),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(6.0))
                .when(updating, |this| this.child(row_spinner()))
                .when(needs_password, |this| {
                    this.child(
                        div()
                            .id(ElementId::Name(format!("updates-lock-{id}").into()))
                            .flex()
                            .size(px(16.0))
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .size(px(13.0))
                                    .path(ICON_LOCK)
                                    .text_color(titlebar_inactive_text_color()),
                            )
                            .tooltip(move |window, cx| {
                                titlebar_tooltip(lock_tooltip.clone(), window, cx)
                            }),
                    )
                })
                .when(failed, |this| {
                    this.child(
                        div()
                            .id(ElementId::Name(format!("updates-failed-{id}").into()))
                            .flex()
                            .size(px(18.0))
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .size(px(14.0))
                                    .path(ICON_FAILED)
                                    .text_color(titlebar_popup_menu_destructive()),
                            )
                            .tooltip(move |window, cx| {
                                titlebar_tooltip(reason.clone(), window, cx)
                            }),
                    )
                })
                .child(
                    div()
                        .id(ElementId::Name(format!("updates-version-{id}").into()))
                        .flex_shrink_0()
                        .max_w(px(row_content_width(menu_width) * TRAILING_MAX_SHARE))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.0))
                        .text_color(if failed {
                            titlebar_popup_menu_destructive()
                        } else {
                            titlebar_inactive_text_color()
                        })
                        .child(item_trailing(item))
                        .when_some(item_trailing_full(item), |this, full| {
                            let full: gpui::SharedString = full.into();
                            this.tooltip(move |window, cx| {
                                titlebar_tooltip(full.clone(), window, cx)
                            })
                        }),
                )
                .when(!updating, |this| {
                    let dismiss = DismissGpuiTitlebarUpdateFailure {
                        id: id.clone(),
                        error: error.clone(),
                    };
                    this.child(
                        div()
                            .id(ElementId::Name(format!("updates-dismiss-{id}").into()))
                            .flex()
                            .size(px(20.0))
                            .ml(px(-2.0))
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .hover(|this| this.bg(titlebar_button_hover_color()))
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                            })
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                window.dispatch_action(dismiss.boxed_clone(), cx);
                            })
                            .child(
                                svg()
                                    .size(px(12.0))
                                    .path(ICON_DISMISS)
                                    .text_color(titlebar_inactive_text_color()),
                            )
                            .tooltip(|window, cx| {
                                titlebar_tooltip(ghostex_i18n::tr("Dismiss"), window, cx)
                            }),
                    )
                }),
        );
    keep_open_row(
        ElementId::Name(format!("updates-row-{id}").into()),
        RunGpuiTitlebarUpdateItem { id },
        row,
    )
    .into_any_element()
}

/// Update all; it keeps the list open so each row shows its spinner. `terminals`: how many
/// terminals it opens for updates that need a password (one per computer), said on its right.
pub(crate) fn updates_menu_update_all_row(terminals: usize) -> AnyElement {
    let row = h_flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(titlebar_popup_standard_menu_row(
            TITLEBAR_ICON_DOWNLOAD,
            TITLEBAR_POPUP_MENU_ROW_ICON_SIZE,
            "Update all".to_string(),
            false,
        ))
        .when(terminals > 0, |this| {
            this.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(titlebar_inactive_text_color())
                    .child(if terminals == 1 {
                        "opens 1 terminal".to_string()
                    } else {
                        format!("opens {terminals} terminals")
                    }),
            )
        });
    keep_open_row(
        "updates-update-all",
        RunGpuiTitlebarUpdates { update_all: true },
        row,
    )
    .into_any_element()
}

/// The group the top bar's Update button gives its face, so the grey face turns full colour while
/// the pointer is on the button.
pub(crate) const UPDATE_BUTTON_GROUP: &str = "ghostex-titlebar-update-button";

/// The count beside the Update button's icon: grey at rest, full colour on hover.
pub(crate) fn update_button_count(count: usize, scale: f32) -> impl IntoElement {
    // Text colour is fixed when the text is laid out, so the group hover reaches it only through
    // the hover state GPUI keeps for an element with an id.
    div()
        .id("titlebar-update-button-count")
        .text_size(px(11.0 * scale))
        .line_height(px(14.0 * scale))
        .font_weight(FontWeight::MEDIUM)
        .text_color(titlebar_update_quiet_color())
        .group_hover(UPDATE_BUTTON_GROUP, |this| {
            this.text_color(titlebar_update_available_color())
        })
        .child(count.to_string())
}

/// The top bar button's face while Ghostex itself isn't downloading: the down arrow and count
/// for agent and tool updates (grey at rest, full colour on hover; the Ghostex release's face is in
/// titlebar_buttons_misc.rs), a spinner while anything updates, red while a failure stands.
pub(crate) fn update_button_face(
    busy: bool,
    failed: bool,
    badge: usize,
    scale: f32,
) -> impl IntoElement {
    let resting = !busy && !failed;
    let color = if failed {
        titlebar_popup_menu_destructive()
    } else if busy {
        titlebar_update_available_color()
    } else {
        titlebar_update_quiet_color()
    };
    h_flex()
        .items_center()
        .gap(px(3.0 * scale))
        .map(|this| {
            if busy {
                this.child(
                    div()
                        .flex()
                        .size(px((TITLEBAR_UPDATE_ICON_SIZE + 1.0) * scale))
                        .ml(px(scale))
                        .items_center()
                        .justify_center()
                        .child(modal_spinner(color.to_rgb())),
                )
            } else {
                this.child(
                    svg()
                        .size(px(TITLEBAR_UPDATE_ICON_SIZE * scale))
                        .ml(px(scale))
                        .mt(px(0.5 * scale))
                        .path(if failed {
                            ICON_FAILED
                        } else {
                            TITLEBAR_ICON_UPDATE_BUTTON
                        })
                        .text_color(color)
                        .when(resting, |this| {
                            this.group_hover(UPDATE_BUTTON_GROUP, |this| {
                                this.text_color(titlebar_update_available_color())
                            })
                        }),
                )
            }
        })
        .when(badge > 0, |this| {
            if resting {
                this.child(update_button_count(badge, scale).into_any_element())
            } else {
                this.child(
                    div()
                        .text_size(px(11.0 * scale))
                        .line_height(px(14.0 * scale))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .child(badge.to_string())
                        .into_any_element(),
                )
            }
        })
}

/// The faint red wash behind the button while a failure stands (a tint, never a dark fill).
pub(crate) fn update_button_failed_background() -> gpui::Hsla {
    titlebar_popup_menu_destructive().opacity(0.16)
}

#[cfg(test)]
mod tests {
    use super::item_label;
    use serde_json::json;

    #[test]
    fn a_row_of_another_computer_names_it() {
        let local = json!({ "name": "Claude Code", "computer": "local" });
        assert_eq!(item_label(&local), "Claude Code");
        let remote = json!({ "name": "Claude Code", "kind": "agent", "computer": "remote-box", "computerName": "Linux box" });
        assert_eq!(item_label(&remote), "Claude Code · Linux box");
        let machine = json!({ "name": "Linux box", "kind": "machine", "computer": "remote-box", "computerName": "Linux box" });
        assert_eq!(item_label(&machine), "Linux box");
    }
}
