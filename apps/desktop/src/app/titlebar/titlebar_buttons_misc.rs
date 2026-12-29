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
use crate::app::core::*;
use crate::app::helpers::indicator_animation::*;
use crate::app::helpers::remote::editor_daemon::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::progress_indicators::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::model::titlebar_mode::*;
use crate::app::sidebar_rail::{RAIL_BUTTON, RAIL_BUTTON_RADIUS};
use crate::app::window::settings_modal::fields::short_version;
use crate::app::window::titlebar_panels::*;
use crate::prelude::*;

/// Where the Update button stands: Classic's header, and in Ghostex Flow, which has no header, the
/// sidebar's top row (at the sidebar's zoom) or the rail (app/islands/update_sign.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum UpdateButtonPlace {
    Header,
    SidebarRow(f32),
    Rail,
}

impl UpdateButtonPlace {
    /// How much bigger than in the header it is drawn.
    fn scale(self) -> f32 {
        match self {
            Self::Header => 1.0,
            Self::SidebarRow(scale) => scale,
            // Beside the rail's 20pt icons the header's 14pt one looks lost.
            Self::Rail => 1.25,
        }
    }
}

impl GhostexGpuiApp {
    /// Whether there is anything the Update button tells of.
    pub(crate) fn titlebar_update_button_shown(&self) -> bool {
        self.update_available || self.update_downloading || !self.updates_badge_items().is_empty()
    }

    /// The titlebar update affordance: renders while a Ghostex update is available or downloading,
    /// or while Settings > Updates counts anything (app/updates/), shows a down arrow at rest
    /// with that count beside it (an accent dot on the icon while a Ghostex release waits) and a
    /// circular progress ring during the platform download, and opens the Updates list
    /// (titlebar/updates_menu.rs). While an update runs the icon is a spinner, and while a failure
    /// stands (until dismissed in that list) the button is red.
    ///
    /// CDXC:Updates 2026-11-05 DECISION:
    /// User (Q1361): the chat's top bar tells the user about updates with a quiet badge, and Update all is one click away from it. The existing ↑ button (left of the project name, 2026-09-20 below) carries the count of what Q1362 lights up; a click opens the small Updates list with Update all and Open Updates…
    pub(crate) fn render_titlebar_update_button(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        self.render_update_button(UpdateButtonPlace::Header, cx)
    }

    /// The same button in `place`.
    pub(crate) fn render_update_button(
        &self,
        place: UpdateButtonPlace,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let (button, tooltip) = self.update_button(place, cx);
        // CDXC:Updates 2026-11-07 WHY:
        // To the button's right the "5 updates" tooltip covered the "Ghostex" breadcrumb beside it; below the button, like the other titlebar tooltips, it covers nothing the user is reading.
        button
            .managed_tooltip_with_placement(ManagedTooltipPlacement::Below, move |window, cx| {
                titlebar_tooltip(tooltip.clone(), window, cx)
            })
            .into_any_element()
    }

    /// The button without its tooltip, and what that says: the rail's come up beside it.
    pub(crate) fn update_button(
        &self,
        place: UpdateButtonPlace,
        cx: &mut gpui::Context<Self>,
    ) -> (gpui::Stateful<gpui::Div>, gpui::SharedString) {
        let scale = place.scale();
        let downloading = self.update_downloading;
        let progress = self.update_download_progress;
        let badge = self.updates_badge_items().len();
        let busy = self.updates_running();
        let failed_count = self.updates_failed_count();
        let failed = failed_count > 0;
        let ghostex = self.titlebar_ghostex_update_waiting();
        // The Ghostex face shows only at rest: downloading, running and failed keep their own faces.
        let ghostex_face = ghostex.is_some() && !downloading && !busy && !failed;
        let ready = ghostex_face && self.titlebar_ghostex_update_downloaded();
        let others = ghostex.as_ref().map_or(badge, |ghostex| {
            badge.saturating_sub(ghostex.in_badge as usize)
        });
        // The rail's square holds a count of one digit at the rail's size, of two at the header's.
        let count = if ghostex_face { others } else { badge };
        let scale = match place {
            UpdateButtonPlace::Rail if count > 9 => 1.0,
            _ => scale,
        };
        let version = ghostex.as_ref().and_then(|ghostex| ghostex.latest.clone());
        let accent = titlebar_ghostex_update_accent();
        let button_bounds = self.titlebar_update_button_bounds.clone();
        let app = cx.entity().downgrade();
        // The face has no words, so the tooltip says what waits (and names the agents and tools).
        let update_tooltip: gpui::SharedString = if ghostex_face {
            let what = match (ready, version.as_deref()) {
                (true, Some(version)) => format!("Ghostex {version} is downloaded."),
                (true, None) => "The new Ghostex is downloaded.".to_string(),
                (false, Some(version)) => format!("Update Ghostex to {version}."),
                (false, None) => "Update Ghostex.".to_string(),
            };
            let more = match others {
                0 => String::new(),
                1 => " 1 other update too.".to_string(),
                n => format!(" {n} other updates too."),
            };
            format!("{what} Your sessions keep running.{more}").into()
        } else if downloading {
            let name = match version.as_deref() {
                Some(version) => format!("Ghostex {version}"),
                None => "Ghostex".to_string(),
            };
            match progress {
                Some(progress) => format!(
                    "Downloading {name}, {}%",
                    (progress * 100.0).round().clamp(0.0, 100.0) as u8
                )
                .into(),
                None => format!("Downloading {name}…").into(),
            }
        } else if failed_count == 1 {
            "1 update failed".into()
        } else if failed {
            format!("{failed_count} updates failed").into()
        } else if busy {
            "Updating…".into()
        } else if badge > 0 {
            updates_waiting_tooltip(&self.updates_badge_items()).into()
        } else {
            TITLEBAR_UPDATE_AVAILABLE_TOOLTIP.into()
        };
        let button = div()
            .id("ghostex-gpui-titlebar-button-update")
            .relative()
            .flex()
            .map(|this| match place {
                UpdateButtonPlace::Rail => {
                    this.size(px(RAIL_BUTTON)).rounded(px(RAIL_BUTTON_RADIUS))
                }
                // Same corner rounding as Back/Forward next to it, so its hover background matches theirs.
                _ => this
                    .h(px(TITLEBAR_LEADING_TALL_BUTTON_HEIGHT * scale))
                    .px(px(TITLEBAR_BUTTON_HORIZONTAL_PADDING * scale))
                    .rounded(px(TITLEBAR_BUTTON_RADIUS * scale)),
            })
            // The sidebar's top row moves the window, which on Windows takes a press on a button
            // that does not occlude (native_sidebar/navigation.rs).
            .when(
                cfg!(target_os = "windows") && matches!(place, UpdateButtonPlace::SidebarRow(_)),
                |this| this.occlude(),
            )
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .group(super::updates_menu_rows::UPDATE_BUTTON_GROUP)
            .when(failed && !downloading, |this| {
                this.bg(super::updates_menu_rows::update_button_failed_background())
            })
            .text_color(if downloading {
                titlebar_update_downloading_color()
            } else {
                titlebar_update_available_color()
            })
            .cursor_default()
            .when(!downloading, |this| {
                this.hover(|this| {
                    this.bg(titlebar_button_hover_color())
                        .text_color(titlebar_update_available_color())
                })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if place == UpdateButtonPlace::Rail {
                        // The hidden sidebar would float out over the list.
                        this.hold_sidebar_rail_reveal_for_menu(cx);
                    }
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
            .map(|this| {
                if downloading {
                    let ring = canvas(
                        move |_bounds, _window, _cx| {},
                        move |bounds, _state: (), window, _cx| {
                            paint_titlebar_update_progress_ring(bounds, progress, scale, window);
                        },
                    )
                    .size(px(TITLEBAR_UPDATE_PROGRESS_RING_SIZE * scale))
                    .ml(px(scale))
                    .mt(px(1.5 * scale));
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
                } else if ghostex_face {
                    this.child(ghostex_update_icon_face(accent, others, ready, scale))
                } else {
                    this.child(super::updates_menu_rows::update_button_face(
                        busy, failed, badge, scale,
                    ))
                }
            });
        (button, update_tooltip)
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

    /// The release is downloaded and waits for Restart and update: Windows and the AppImage keep
    /// the download (a Mac's Sparkle asks in its own window, and a package install updates in a
    /// terminal), so only they have this state.
    fn titlebar_ghostex_update_downloaded(&self) -> bool {
        #[cfg(target_os = "windows")]
        let downloaded = self.windows_ready_update.is_some();
        #[cfg(target_os = "linux")]
        let downloaded = self.linux_ready_appimage.is_some();
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let downloaded = false;
        downloaded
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
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr("Prompt Editor"))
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
            .role(gpui::Role::Button)
            .aria_label(signature.label.clone())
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

/// The Update button's face while a Ghostex release waits: the down arrow in the text
/// colour with a small dot in the theme's accent, and the count of the other updates beside it in
/// grey; once the release is downloaded and waits for a restart, the restart icon with the same dot.
///
/// CDXC:Updates 2026-12-21 DECISION:
/// User picked "D. Icon only" for every state on the Update chip options page (Q2214, Q2215, Q2216), after "this doesn't look nice ... We should make it more understated": no "Update Ghostex" label and no accent fill. A Ghostex release is the down arrow with an accent dot (the dot alone tells it from routine updates, the reason for the 12-07 pill, Q4: 167 installs stayed on 10.x/11.x); the other updates' count sits beside it in grey; agent and tool updates alone are the icon and count in grey, full colour on hover; downloading keeps the ring; a downloaded release waiting for a restart is the restart icon with the dot. The icon is a plain down arrow, `TITLEBAR_ICON_UPDATE_BUTTON` (Q2220 "Plain arrow", after the note "it's better as down arrow not as this download icon"); the Updates list's own rows keep the tray icon. The face has no words, so its tooltip says what waits. Supersedes the 2026-12-07 accent pill that read "Update Ghostex".
/// SEE-ALSO: updates_menu_rows.rs (`update_button_face`, the grey agent and tool face).
fn ghostex_update_icon_face(
    accent: gpui::Hsla,
    others: usize,
    downloaded: bool,
    scale: f32,
) -> impl IntoElement {
    // How far the dot sticks out past the icon's right edge. The plain arrow is narrow, so its dot
    // sits close in; the restart icon's arc reaches the top-right corner, so its dot sits further
    // out to stay clear of the stroke. The margin keeps the count the same 3px from either dot.
    let overhang = scale * if downloaded { 3.0 } else { 1.0 };
    gpui_component::h_flex()
        .items_center()
        .gap(px(3.0 * scale))
        .child(
            div()
                .relative()
                .flex()
                .ml(px(scale))
                .mr(px(overhang))
                .mt(px(0.5 * scale))
                .child(
                    gpui::svg()
                        .size(px(TITLEBAR_UPDATE_ICON_SIZE * scale))
                        .path(if downloaded {
                            TITLEBAR_ICON_RESTART_UPDATE
                        } else {
                            TITLEBAR_ICON_UPDATE_BUTTON
                        })
                        .text_color(titlebar_update_available_color()),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(-2.0 * scale))
                        .right(px(-overhang))
                        .size(px(6.0 * scale))
                        .rounded_full()
                        .bg(accent),
                ),
        )
        .when(others > 0, |this| {
            this.child(super::updates_menu_rows::update_button_count(others, scale))
        })
}

/// The tooltip of the agent and tool updates' face: what waits, by name, since the face shows only
/// a count ("OpenCode 2.6.6-1", "OpenCode and Claude Code", "OpenCode, Claude Code and 2 more").
fn updates_waiting_tooltip(items: &[serde_json::Value]) -> String {
    let named: Vec<(String, Option<String>)> = items
        .iter()
        .map(|item| {
            (
                super::updates_menu_rows::item_label(item),
                item["latest"].as_str().and_then(short_version),
            )
        })
        .filter(|(name, _)| !name.is_empty())
        .collect();
    if named.len() != items.len() {
        return match items.len() {
            1 => "1 update".to_string(),
            count => format!("{count} updates"),
        };
    }
    match named.as_slice() {
        [] => "1 update".to_string(),
        [(name, Some(latest))] => format!("{name} {latest}"),
        [(name, None)] => name.clone(),
        [(first, _), (second, _)] => format!("{first} and {second}"),
        [(first, _), (second, _), rest @ ..] => {
            format!("{first}, {second} and {} more", rest.len())
        }
    }
}
