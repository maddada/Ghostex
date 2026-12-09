//! The sidebar's slim "Report a bug or send feedback" bar, docked at its bottom above the usage
//! meters, below the one card that may show there (phone_card.rs, github_star.rs).
//!
//! CDXC:Feedback 2026-12-09 DECISION:
//! User: "we need to add a new bar that allows the user to submit bugs/feedback", then "let the user dismiss it. When dismissed, open the sidebar's menu and highlight its Send Bug / Feedback row, with a short note there asking them to please report any issues they find, and saying we aim to resolve bugs and feedback within a very short time. Show that highlight once on dismiss, then the bar stays gone (remember it)". The bar is slim like the Connect a Phone entry and opens the same Send Bug / Feedback pop-up as the ☰ menu's row (apps/desktop/src/app/window/feedback_modal/). Its × hides it for good on this computer (one small file in Ghostex's state folder; the web build forgets on reload) and opens the ☰ menu once with that row pointed out (`callout`, menus.rs).
//! SEE-ALSO: packages/gx-core/src/sidebar_menu/navigation.rs (the ☰ row), apps/mobile/app/src/screens/FeedbackScreen.tsx (the phone's form).

use super::appearance::SidebarAppearance;
use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::h_flex;
use std::sync::Mutex;

/// What the menu row says when the bar's × points it out.
const MENU_NOTE: &str =
    "Please report any issue you find. We aim to fix bugs and feedback very quickly.";

/// `None` until first read.
static DISMISSED: Mutex<Option<bool>> = Mutex::new(None);

#[cfg(not(ghostex_web))]
fn state_path() -> Option<std::path::PathBuf> {
    Some(
        crate::shared_settings::ghostex_storage_paths()
            .state_dir
            .join("feedback-bar.json"),
    )
}

#[cfg(ghostex_web)]
fn state_path() -> Option<std::path::PathBuf> {
    None
}

fn dismissed() -> bool {
    let mut held = DISMISSED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *held.get_or_insert_with(|| {
        state_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|state| state["dismissed"] == true)
    })
}

fn dismiss() {
    *DISMISSED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(true);
    let Some(path) = state_path() else {
        return;
    };
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, br#"{ "dismissed": true }"#));
    if let Err(error) = written {
        log::warn!("Could not save the feedback bar's dismissal: {error}");
    }
}

impl GhostexGpuiApp {
    pub(crate) fn render_native_sidebar_feedback_bar(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if dismissed() {
            return None;
        }
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        Some(
            h_flex()
                .id("native-sidebar-feedback-bar")
                .flex_shrink_0()
                .ml(px(insets.left))
                .mr(px(insets.right))
                .mt(px(2.0 * scale))
                .mb(px(4.0 * scale))
                .h(px(28.0 * scale))
                .pl(px(8.0 * scale))
                .pr(px(4.0 * scale))
                .gap(px(7.0 * scale))
                .items_center()
                .rounded(px(7.0 * scale))
                .text_size(px(12.0 * scale))
                .text_color(appearance.muted)
                .cursor_pointer()
                .hover(|row| row.bg(appearance.hover))
                .occlude()
                .role(gpui::Role::Button)
                .aria_label("Report a bug or send feedback")
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    // The same `feedback` action the ☰ menu's Send Bug / Feedback row runs.
                    app.dispatch_native_sidebar_ui(
                        serde_json::json!({ "type": "sidebarAction", "action": "feedback" }),
                        cx,
                    );
                }))
                .child(titlebar_svg_icon(
                    "titlebar/message-circle.svg",
                    13.0 * scale,
                    appearance.muted,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Report a bug or send feedback"),
                )
                .child(
                    div()
                        .id("native-sidebar-feedback-bar-hide")
                        .size(px(20.0 * scale))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                        .cursor_pointer()
                        .hover(|button| button.bg(appearance.hover))
                        .role(gpui::Role::Button)
                        .aria_label("Hide (still in the ☰ menu)")
                        .tooltip(|window, cx| {
                            gpui_component::tooltip::Tooltip::new("Hide (still in the ☰ menu)")
                                .build(window, cx)
                        })
                        .on_click(
                            cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                                cx.stop_propagation();
                                dismiss();
                                app.point_out_feedback_menu_row(
                                    event.position(),
                                    scale,
                                    window,
                                    cx,
                                );
                                cx.notify();
                            }),
                        )
                        .child(titlebar_svg_icon(
                            "titlebar/x.svg",
                            11.0 * scale,
                            appearance.muted,
                        )),
                ),
        )
        .map(IntoElement::into_any_element)
    }

    /// Opens the ☰ menu with its Send Bug / Feedback row pointed out, once, as the bar goes.
    fn point_out_feedback_menu_row(
        &self,
        press: gpui::Point<gpui::Pixels>,
        scale: f32,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(snapshot) = self.native_sidebar.snapshot.as_ref() else {
            return;
        };
        let mut items = self.native_sidebar_more_menu_now(
            &snapshot.more_menu,
            true,
            snapshot.commands_shortcut.as_deref(),
            cx,
        );
        let Some(row) = items.as_array_mut().and_then(|rows| {
            rows.iter_mut()
                .find(|row| row["command"]["action"] == "feedback")
        }) else {
            return;
        };
        row["detail"] = serde_json::Value::String(MENU_NOTE.to_string());
        row["callout"] = serde_json::Value::Bool(true);
        Self::toggle_native_sidebar_more_menu(
            &items,
            self.native_sidebar
                .more_button_bounds
                .get()
                .unwrap_or_else(|| gpui::Bounds {
                    origin: press,
                    size: gpui::size(gpui::px(1.0), gpui::px(1.0)),
                }),
            press,
            scale,
            window,
            cx,
        );
    }
}
