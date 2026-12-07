// C1 wave-4 deferred split: apps/desktop/src/app/titlebar.rs (~3.9k lines)
// further divided into responsibility-scoped submodules, pure move (the
// only edit from the original app/titlebar.rs body is wrapping each group
// of `impl GhostexGpuiApp` methods in its own impl block; multiple impl
// blocks for the same type across files is the established pattern used by
// every sibling file in apps/desktop/src/app/). This file holds the update, prompt-editor, exit-focus, and git titlebar button renderers.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: titlebar menus, popups, actions, and titlebar render_* builders

use std::time::Duration;

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use gpui::AnyElement;
use gpui::FontWeight;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Styled as _;
use gpui::canvas;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui::rgb;
use gpui_component::ElementExt as _;
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;

use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::*;

impl GhostexGpuiApp {
    /// The titlebar update affordance: renders while a Ghostex update is available or downloading,
    /// or while Settings > Updates counts anything (app/updates/), shows a download icon at rest
    /// with that count beside it and a circular progress ring during the platform download, and
    /// opens the Updates list (titlebar/updates_menu.rs). While an update runs the icon is a
    /// spinner, and while a failure stands (until dismissed in that list) the button is red.
    ///
    /// CDXC:Updates 2026-11-05 DECISION:
    /// User (Q1361): the chat's top bar tells the user about updates with a quiet badge, and Update all is one click away from it. The existing ↑ button (left of the project name, 2026-09-20 below) carries the count of what Q1362 lights up; a click opens the small Updates list with Update all and Open Updates…
    pub(crate) fn render_titlebar_update_button(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let downloading = self.update_downloading;
        let progress = self.update_download_progress;
        let badge = self.updates_badge_items().len();
        let busy = self.updates_running();
        let failed_count = self.updates_failed_count();
        let failed = failed_count > 0;
        let ghostex = self.titlebar_ghostex_update_waiting();
        // The pill shows only at rest: downloading, running and failed keep their own faces.
        let ghostex_pill = ghostex.is_some() && !downloading && !busy && !failed;
        let others = ghostex.as_ref().map_or(badge, |ghostex| {
            badge.saturating_sub(ghostex.in_badge as usize)
        });
        let accent = titlebar_ghostex_update_accent();
        let button_bounds = self.titlebar_update_button_bounds.clone();
        let app = cx.entity().downgrade();
        let update_tooltip: gpui::SharedString = if ghostex_pill {
            let ready = match ghostex
                .as_ref()
                .and_then(|ghostex| ghostex.latest.as_deref())
            {
                Some(version) => format!("Ghostex {version} is ready."),
                None => "A new Ghostex is ready.".to_string(),
            };
            let more = match others {
                0 => String::new(),
                1 => " 1 other update too.".to_string(),
                n => format!(" {n} other updates too."),
            };
            format!("{ready} All your sessions will continue running.{more}").into()
        } else if downloading {
            match progress {
                Some(progress) => format!(
                    "Downloading... {}%",
                    (progress * 100.0).round().clamp(0.0, 100.0) as u8
                )
                .into(),
                None => "Downloading...".into(),
            }
        } else if failed_count == 1 {
            "1 update failed".into()
        } else if failed {
            format!("{failed_count} updates failed").into()
        } else if busy {
            "Updating…".into()
        } else if badge == 1 {
            "1 update".into()
        } else if badge > 1 {
            format!("{badge} updates").into()
        } else {
            TITLEBAR_UPDATE_AVAILABLE_TOOLTIP.into()
        };
        div()
            .id("ghostex-gpui-titlebar-button-update")
            .relative()
            .flex()
            .h(px(TITLEBAR_LEADING_TALL_BUTTON_HEIGHT))
            .px(px(TITLEBAR_BUTTON_HORIZONTAL_PADDING))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            // Same corner rounding as Back/Forward next to it, so its hover background matches theirs.
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .when(failed && !downloading, |this| {
                this.bg(super::updates_menu_rows::update_button_failed_background())
            })
            .when(ghostex_pill, |this| this.bg(accent.opacity(0.16)))
            .text_color(if downloading {
                titlebar_update_downloading_color()
            } else {
                titlebar_update_available_color()
            })
            .cursor_default()
            .when(!downloading && !ghostex_pill, |this| {
                this.hover(|this| {
                    this.bg(titlebar_button_hover_color())
                        .text_color(titlebar_update_available_color())
                })
            })
            .when(ghostex_pill, |this| {
                this.hover(move |this| this.bg(accent.opacity(0.26)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.toggle_gpui_titlebar_updates_menu(window, cx);
                }),
            )
            .on_prepaint(move |bounds, window, cx| {
                button_bounds.set(Some(bounds));
                GhostexGpuiApp::open_pending_titlebar_popup(
                    app.clone(),
                    &[GpuiTitlebarPopupKind::Updates],
                    bounds,
                    window,
                    cx,
                );
            })
            // CDXC:Updates 2026-11-07 WHY:
            // To the button's right the "5 updates" tooltip covered the "Ghostex" breadcrumb beside it; below the button, like the other titlebar tooltips, it covers nothing the user is reading.
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Below, move |window, cx| {
                titlebar_tooltip(update_tooltip.clone(), window, cx)
            })
            .map(|this| {
                if downloading {
                    let ring = canvas(
                        move |_bounds, _window, _cx| {},
                        move |bounds, _state: (), window, _cx| {
                            paint_titlebar_update_progress_ring(bounds, progress, window);
                        },
                    )
                    .size(px(TITLEBAR_UPDATE_PROGRESS_RING_SIZE))
                    .ml(px(1.0))
                    .mt(px(1.5));
                    if progress.is_none() {
                        // The ring reads the clock itself (`paint_titlebar_update_progress_ring`);
                        // this only redraws it, at the shared indicator rate rather than on every
                        // display frame.
                        this.child(ring.with_throttled_animation(
                            "ghostex-gpui-titlebar-update-progress-pending",
                            Duration::from_millis(1_250),
                            |ring, _progress| ring,
                        ))
                    } else {
                        this.child(ring)
                    }
                } else if ghostex_pill {
                    this.child(ghostex_update_pill_face(accent, others))
                } else {
                    this.child(super::updates_menu_rows::update_button_face(
                        busy, failed, badge,
                    ))
                }
            })
            .into_any_element()
    }

    /// A Ghostex release waiting on this computer: the platform updater found one
    /// (`update_available`), or gxserver's `app` item is available in the badge's list.
    fn titlebar_ghostex_update_waiting(&self) -> Option<GhostexUpdateWaiting> {
        let item = self
            .updates_badge_items()
            .into_iter()
            .find(|item| item["kind"] == "app" && item["state"] == "available");
        if item.is_none() && !self.update_available {
            return None;
        }
        Some(GhostexUpdateWaiting {
            in_badge: item.is_some(),
            latest: item
                .as_ref()
                .and_then(|item| item["latest"].as_str())
                .filter(|version| !version.is_empty())
                .map(str::to_string),
        })
    }

    /// Bring-the-open-standalone-editor-forward affordance. Occupies the
    /// Exit Focus slot with the same text-button chrome, but stays in the
    /// resting (non-active-tab) skin because it does not represent a mode
    /// the workspace is currently in.
    pub(crate) fn render_titlebar_prompt_editor_button(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        div()
            .id("ghostex-gpui-titlebar-prompt-editor")
            .relative()
            .flex()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .min_w(px(70.0))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(7.0))
            .when(cfg!(target_os = "windows"), |this| this.occlude())
            .px(px(14.0))
            .rounded(px(TITLEBAR_BUTTON_RADIUS))
            .text_size(px(13.55))
            .font_weight(FontWeight::NORMAL)
            .line_height(px(TITLEBAR_CONTROL_HEIGHT))
            .text_color(titlebar_icon_color())
            .cursor_default()
            .hover(|this| {
                this.bg(titlebar_button_hover_color())
                    .text_color(titlebar_icon_hover_color())
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.background_executor()
                        .spawn(async move { gpui_ghostex_editor_daemon_bring_to_front() })
                        .detach();
                }),
            )
            .child(div().size(px(6.0)).rounded_full().bg(rgb(0x95d7f6)))
            .child(ghostex_i18n::tr("Prompt Editor"))
            .into_any_element()
    }

    pub(crate) fn render_titlebar_exit_focus_button(
        &self,
        signature: GpuiTitlebarExitFocusControlSignature,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let styled_as_active_mode_tab = signature.styled_as_active_mode_tab;
        let clears_agents_focus_mode = signature.clears_agents_focus_mode;
        div()
            .id("ghostex-gpui-titlebar-exit-focus")
            .relative()
            .flex()
            .h(px(TITLEBAR_MODE_TAB_HEIGHT))
            .mt(px(TITLEBAR_MODE_TAB_TOP_INSET))
            .min_w(px(70.0))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .when(cfg!(target_os = "windows"), |this| this.occlude())
            .rounded(px(TITLEBAR_MODE_TAB_RADIUS))
            .px(px(TITLEBAR_MODE_TAB_HORIZONTAL_PADDING))
            .text_size(px(13.55))
            .font_weight(FontWeight::NORMAL)
            .line_height(px(TITLEBAR_MODE_TAB_HEIGHT))
            .text_color(titlebar_active_text_color())
            .cursor_default()
            .when(styled_as_active_mode_tab, |this| {
                this.bg(titlebar_active_segment_color())
            })
            .hover(move |this| {
                if styled_as_active_mode_tab {
                    this.bg(titlebar_active_segment_color())
                        .text_color(titlebar_active_text_color())
                } else {
                    this
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if clears_agents_focus_mode {
                        this.exit_titlebar_focus_mode(cx);
                    }
                }),
            )
            .child(signature.label)
            .into_any_element()
    }
}

/// What the header's Update button knows about a waiting Ghostex release.
struct GhostexUpdateWaiting {
    /// Whether gxserver's `app` item is one of the badge's counted items.
    in_badge: bool,
    /// The release's version, when gxserver named it.
    latest: Option<String>,
}

/// The Update button's face while a Ghostex release waits: an accent pill reading "Update Ghostex",
/// with the count of routine agent and tool updates beside it.
///
/// CDXC:Updates 2026-12-07 DECISION:
/// User approved Q4 "Separate Ghostex update badge in 12.x": the same quiet ↑ count lit up for a Ghostex release and for routine agent and tool updates, so a Ghostex release was easy to miss (167 installs stayed on 10.x/11.x). While a Ghostex release waits, the button is an accent pill that says "Update Ghostex"; agent and tool updates alone keep the quiet count (2026-11-05 above). A click still opens the same Updates list.
fn ghostex_update_pill_face(accent: gpui::Hsla, others: usize) -> impl IntoElement {
    gpui_component::h_flex()
        .items_center()
        .gap(px(4.0))
        .child(
            gpui::svg()
                .size(px(TITLEBAR_UPDATE_ICON_SIZE))
                .mt(px(0.5))
                .path(TITLEBAR_ICON_DOWNLOAD)
                .text_color(accent),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .text_color(accent)
                .child("Update Ghostex"),
        )
        .when(others > 0, |this| {
            this.child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(titlebar_update_available_color().opacity(0.72))
                    .child(format!("+{others}")),
            )
        })
}
