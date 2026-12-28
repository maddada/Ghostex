//! The small card at the sidebar's bottom when a badge is earned (app/native_achievements/).
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User: "i want the pop up on the sidebar basically" and "let's please also stagger when a
//! achievement was done dont show spam a bunch in the sidebar we show them with few mins between
//! better". One card at a time, without a sound, gone by itself after a few seconds; gxserver hands
//! out the next one minutes later (server/src/achievements/notices.rs). A click opens the badge on
//! the Achievements page.

use std::sync::Mutex;
use std::time::Duration;

use ghostex_i18n::{tr, tr_args, tr_sent};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, img, px,
};
use gpui_component::{h_flex, v_flex};

use super::appearance::SidebarAppearance;
use super::github_star::card_fill;
use crate::GhostexGpuiApp;
use crate::app::native_achievements::{Notice, keep_notices_coming};

const SHOWN_FOR: Duration = Duration::from_secs(6);

#[derive(Default)]
struct Shown {
    notice: Option<Notice>,
    /// The pointer is on it, so it stays.
    held: bool,
}

/// Every window's sidebar shows the same one.
static SHOWN: Mutex<Shown> = Mutex::new(Shown {
    notice: None,
    held: false,
});

fn with_shown<R>(change: impl FnOnce(&mut Shown) -> R) -> R {
    change(&mut SHOWN.lock().unwrap_or_else(|error| error.into_inner()))
}

impl GhostexGpuiApp {
    /// Whether the user is at the app with the sidebar in view.
    pub(crate) fn sees_achievement_notice(&self, cx: &gpui::App) -> bool {
        #[cfg(not(ghostex_web))]
        return !self.sidebar_collapsed && cx.active_window().is_some();
        // A page has an active window only while something is typed in.
        #[cfg(ghostex_web)]
        {
            let _ = cx;
            web_sys::window()
                .and_then(|window| window.document())
                .is_some_and(|document| !document.hidden())
        }
    }

    pub(crate) fn show_achievement_notice(&self, notice: Notice, cx: &mut gpui::Context<Self>) {
        with_shown(|shown| {
            *shown = Shown {
                notice: Some(notice),
                held: false,
            }
        });
        cx.refresh_windows();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SHOWN_FOR).await;
                if with_shown(|shown| !shown.held) {
                    break;
                }
            }
            with_shown(|shown| shown.notice = None);
            let _ = this.update(cx, |_, cx| cx.refresh_windows());
        })
        .detach();
    }

    pub(crate) fn render_native_sidebar_achievement_notice(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        keep_notices_coming(cx);
        let notice = with_shown(|shown| shown.notice.clone())?;
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let id = notice.id.clone();
        let name = tr_sent(&notice.name);
        let hover = appearance.hover;
        Some(
            h_flex()
                .id("native-sidebar-achievement")
                .role(gpui::Role::Button)
                .aria_label(tr_args(
                    "New badge: {name}. Open Achievements",
                    &[("name", &name)],
                ))
                .flex_shrink_0()
                .ml(px(insets.left))
                .mr(px(insets.right))
                .my(px(6.0 * scale))
                .p(px(9.0 * scale))
                .gap(px(10.0 * scale))
                .items_center()
                .rounded(px(9.0 * scale))
                .border_1()
                .border_color(appearance.foreground.opacity(0.12))
                .bg(card_fill(appearance))
                .occlude()
                .cursor_pointer()
                .hover(move |card| card.border_color(hover))
                .on_hover(|on, _, _| with_shown(|shown| shown.held = *on))
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    crate::app::helpers::telemetry::record_gpui_achievement_action_telemetry(
                        "notice_clicked",
                        Some(&id),
                    );
                    with_shown(|shown| *shown = Shown::default());
                    app.show_achievements_page(Some(id.clone()), cx);
                    cx.refresh_windows();
                }))
                .child(
                    img(SharedString::from(format!(
                        "achievements/{}.svg",
                        notice.id
                    )))
                    .flex_none()
                    .size(px(44.0 * scale)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(11.5 * scale))
                                .text_color(appearance.muted)
                                .child(tr("New badge")),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.0 * scale))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(appearance.foreground)
                                .child(name),
                        ),
                )
                .into_any_element(),
        )
    }
}
