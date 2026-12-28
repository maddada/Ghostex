//! The header's trailing half: the Start / Open / Commit split buttons and the two panel
//! toggles. Platform caption controls belong to the rightmost band region.

use gpui::AnyElement;
use gpui::Bounds;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Pixels;
use gpui::SharedString;
use gpui::Styled as _;
use gpui::Window;
use gpui::canvas;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui_component::ElementExt as _;
use gpui_component::h_flex;

use super::header_pins::{HEADER_ICON_BOX, HeaderSlot};
use crate::app::claude_web::HeaderControl;
use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::popup_rows::*;
use crate::app::helpers::titlebar::progress_indicators::*;
use crate::app::helpers::titlebar::titlebar_actions::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::helpers::titlebar_split_button::*;
use crate::app::window::titlebar_panels::*;
use crate::prelude::*;

/// What a press on one half of a split button runs. A plain `fn` pointer so the two halves and the
/// diagnostics wrapper can share it without boxing.
type WorkareaHeaderPress = fn(
    &mut GhostexGpuiApp,
    Option<Bounds<Pixels>>,
    &mut Window,
    &mut gpui::Context<GhostexGpuiApp>,
);

/// CDXC:Titlebar 2026-09-20 DECISION:
/// User: Quick Actions, Open In and Git actions become Start / Open / Commit split buttons in the
/// header, each labelled, each with a caret that opens the menu it already had, and each dropping
/// its label when the column is narrow.
pub(crate) struct WorkareaHeaderSplitButton {
    pub(crate) id: &'static str,
    pub(crate) kind: GpuiTitlebarPopupKind,
    pub(crate) icon: &'static str,
    pub(crate) icon_size: f32,
    pub(crate) label: SharedString,
    /// Dimmed while the button's primary press is on cooldown.
    pub(crate) dimmed: bool,
    /// Replaces the icon with the shared busy spinner, as the Git button did.
    pub(crate) busy: bool,
    /// Drawn in place of `label` when set (Commit's diff numbers and push / pull counts).
    pub(crate) rich_label: Option<AnyElement>,
    /// Hover text for the button's main half.
    pub(crate) tooltip: Option<SharedString>,
    /// Leaves the icon out while the label is shown (Commit's push / pull arrows stand in for it).
    pub(crate) hide_icon: bool,
}

/// A name longer than this is cut and given an ellipsis, so one verbose Action cannot push Open
/// and Commit out of the header.
const WORKAREA_HEADER_QUICK_ACTION_LABEL_MAX_CHARS: usize = 9;

/// CDXC:Titlebar 2026-09-21 DECISION:
/// User: the Quick Actions split button shows the name of the Action that was last used, like it
/// already does for its icon, cut to nine characters with an ellipsis when it is longer. "Start"
/// remains only when no Action is configured (or the name is blank). Supersedes the fixed "Start"
/// label from the 2026-09-20 split-button decision.
fn workarea_header_quick_action_label(action: Option<&GpuiTitlebarAction>) -> SharedString {
    let Some(name) = action
        .map(|action| action.name.trim())
        .filter(|name| !name.is_empty())
    else {
        return SharedString::new_static("Start");
    };
    let mut chars = name.chars();
    let head: String = chars
        .by_ref()
        .take(WORKAREA_HEADER_QUICK_ACTION_LABEL_MAX_CHARS)
        .collect();
    if chars.next().is_some() {
        SharedString::from(format!("{head}…"))
    } else {
        SharedString::from(head)
    }
}

fn run_quick_action(
    app: &mut GhostexGpuiApp,
    _trigger_bounds: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) {
    app.run_active_gpui_titlebar_action(window, cx);
}

fn toggle_quick_actions_menu(
    app: &mut GhostexGpuiApp,
    trigger_bounds: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) {
    let open = app.titlebar_popup_menu_open(GpuiTitlebarPopupKind::Actions);
    app.set_gpui_titlebar_popup_open(
        GpuiTitlebarPopupKind::Actions,
        !open,
        trigger_bounds,
        window,
        cx,
    );
}

fn open_active_open_target(
    app: &mut GhostexGpuiApp,
    _trigger_bounds: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) {
    app.open_active_project_with_active_open_target(window, cx);
}

fn toggle_open_targets_menu(
    app: &mut GhostexGpuiApp,
    trigger_bounds: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) {
    let open = app.titlebar_popup_menu_open(GpuiTitlebarPopupKind::OpenTargets);
    app.set_gpui_titlebar_popup_open(
        GpuiTitlebarPopupKind::OpenTargets,
        !open,
        trigger_bounds,
        window,
        cx,
    );
}

/*
CDXC:Git 2026-09-20 WHY:
Commit's main half opens the Git menu rather than running the primary Git action, because that is
exactly what the titlebar's Git button did on a left click. Nothing in the product confirms a
one-click commit, so the split button's shape changed and its behaviour did not.
*/
fn toggle_git_menu(
    app: &mut GhostexGpuiApp,
    trigger_bounds: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) {
    app.show_gpui_titlebar_git_menu(trigger_bounds, window, cx);
}

impl GhostexGpuiApp {
    fn render_workarea_header_split_button(
        &self,
        spec: WorkareaHeaderSplitButton,
        compact: bool,
        scale: f32,
        primary: WorkareaHeaderPress,
        menu: WorkareaHeaderPress,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        /*
        CDXC:PlatformSupport 2026-07-26:
        These controls are exact normal-layout children of the draggable
        header. On Windows each interactive frame must occlude the ancestor
        Drag hitbox so WM_NCHITTEST leaves that rectangle in the client area
        and GPUI delivers its normal mouse handlers. This is button-local
        ownership, not an overlay or synthetic event route.
        */
        let at_scale = |length: f32| px(length * scale);
        let segment_radius = px(TITLEBAR_SPLIT_BUTTON_RADIUS * scale - 1.0);
        let kind = spec.kind;
        let open = self.titlebar_popup_menu_open(kind);
        let icon_color = if open {
            titlebar_icon_hover_color()
        } else {
            titlebar_icon_color()
        };
        let anchor_state =
            window.use_keyed_state(spec.id, cx, |_, _| GpuiTitlebarPopupAnchorState::default());
        let anchor_main_left = anchor_state.clone();
        let anchor_main_right = anchor_state.clone();
        let anchor_caret_left = anchor_state.clone();
        let anchor_caret_right = anchor_state.clone();

        // CDXC:Accessibility 2026-12-25 DECISION: User picked "Give every button its name. Nothing looks different." (fix list, 25 Dec): a screen reader says what each header button does, here and in the browser (apps/gpui-web/src/app/web_host/header.rs). The caret is named after the menu it opens.
        let menu_name = match kind {
            GpuiTitlebarPopupKind::Actions => ghostex_i18n::tr("Actions"),
            GpuiTitlebarPopupKind::OpenTargets => ghostex_i18n::tr("Open in"),
            _ => ghostex_i18n::tr("Git actions"),
        };

        let main = div()
            .id(SharedString::from(format!("{}-main", spec.id)))
            .role(gpui::Role::Button)
            .aria_label(spec.label.clone())
            .flex()
            .h_full()
            .items_center()
            .justify_center()
            .gap(at_scale(6.0))
            .pl(at_scale(if compact { 9.0 } else { 10.0 }))
            .pr(at_scale(if compact { 7.0 } else { 9.0 }))
            .rounded_l(segment_radius)
            .when(cfg!(target_os = "windows"), |this| this.occlude())
            .text_color(icon_color)
            .text_size(at_scale(12.5))
            .cursor_default()
            .hover(move |this| {
                this.bg(titlebar_split_button_hover_color())
                    .text_color(titlebar_split_button_hover_text_color())
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.header_pins.unpin_row_in.set(None);
                    let state = anchor_main_left.read(cx);
                    let trigger_bounds = state.trigger_bounds_captured.then_some(state.bounds);
                    primary(this, trigger_bounds, window, cx);
                }),
            )
            // Right-click opens the menu as the arrow does, ending in "Unpin from header"
            // (header_pins.rs `header_menu_unpin_rows`).
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.header_pins.unpin_row_in.set(Some(kind));
                    let state = anchor_main_right.read(cx);
                    let trigger_bounds = state.trigger_bounds_captured.then_some(state.bounds);
                    menu(this, trigger_bounds, window, cx);
                }),
            )
            .map(|this| {
                if spec.busy {
                    this.child(
                        canvas(
                            move |_bounds, _window, _cx| {},
                            move |bounds, _state: (), window, _cx| {
                                paint_titlebar_git_busy_spinner(bounds, window);
                            },
                        )
                        .size(at_scale(15.0)),
                    )
                } else if spec.hide_icon && !compact {
                    this
                } else {
                    this.child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .size(at_scale(HEADER_ICON_BOX))
                            .items_center()
                            .justify_center()
                            .child(titlebar_svg_icon(
                                spec.icon,
                                spec.icon_size * scale,
                                icon_color,
                            )),
                    )
                }
            })
            .when(!compact, |this| match spec.rich_label {
                Some(rich) => this.child(rich),
                None => this.child(spec.label),
            })
            .when_some(spec.tooltip, |this, tooltip| {
                this.tooltip(move |window, cx| titlebar_tooltip(tooltip.clone(), window, cx))
            });

        let caret = div()
            .id(SharedString::from(format!("{}-caret", spec.id)))
            .role(gpui::Role::Button)
            .aria_label(menu_name)
            .aria_expanded(open)
            .flex()
            .h_full()
            .items_center()
            .justify_center()
            .pl(at_scale(5.0))
            .pr(at_scale(6.0))
            .rounded_r(segment_radius)
            .when(cfg!(target_os = "windows"), |this| this.occlude())
            .cursor_default()
            .when(open, |this| this.bg(titlebar_split_button_open_color()))
            .hover(move |this| this.bg(titlebar_split_button_hover_color()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.header_pins.unpin_row_in.set(None);
                    let state = anchor_caret_left.read(cx);
                    let trigger_bounds = state.trigger_bounds_captured.then_some(state.bounds);
                    menu(this, trigger_bounds, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.header_pins.unpin_row_in.set(Some(kind));
                    let state = anchor_caret_right.read(cx);
                    let trigger_bounds = state.trigger_bounds_captured.then_some(state.bounds);
                    menu(this, trigger_bounds, window, cx);
                }),
            )
            .child(titlebar_svg_icon(
                TITLEBAR_ICON_CHEVRON_DOWN,
                12.0 * scale,
                icon_color,
            ));

        titlebar_split_button_frame(h_flex().id(spec.id), TITLEBAR_CONTROL_HEIGHT * scale)
            .rounded(at_scale(TITLEBAR_SPLIT_BUTTON_RADIUS))
            .relative()
            .flex_shrink_0()
            .ml(at_scale(4.0))
            .items_center()
            .overflow_hidden()
            .when(spec.dimmed, |this| this.opacity(0.5))
            .child(main)
            .child(titlebar_split_button_divider(TITLEBAR_CONTROL_HEIGHT))
            .child(caret)
            .on_prepaint({
                let anchor_state = anchor_state.clone();
                let app = cx.entity().downgrade();
                move |bounds, window, cx| {
                    anchor_state.update(cx, |state, _| {
                        state.bounds = bounds;
                        state.trigger_bounds_captured = true;
                    });
                    GhostexGpuiApp::open_pending_titlebar_popup(
                        app.clone(),
                        &[kind],
                        bounds,
                        window,
                        cx,
                    );
                }
            })
            .into_any_element()
    }

    /// What Start, Open and Commit say beside their icon, or something as wide.
    pub(crate) fn project_button_words(&self, slot: HeaderSlot) -> Option<SharedString> {
        match slot {
            HeaderSlot::Start => Some(workarea_header_quick_action_label(
                self.active_gpui_titlebar_action().as_ref(),
            )),
            HeaderSlot::Open => Some(ghostex_i18n::tr("Open").into()),
            HeaderSlot::Commit if self.workarea_header_git_summary().is_empty() => {
                Some(ghostex_i18n::tr("Commit").into())
            }
            HeaderSlot::Commit => Some("\u{2195}  +99.9k  -99.9k".into()),
            _ => None,
        }
    }

    /// Start, Open and Commit, for the header and for a pane's bar in Ghostex Flow
    /// (islands/bar_buttons.rs), `scale` times as big. `drawn` leaves out those it is not true for.
    pub(crate) fn render_project_buttons(
        &self,
        compact: bool,
        scale: f32,
        drawn: impl Fn(HeaderSlot) -> bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let active_action = self.active_gpui_titlebar_action();
        let actions_icon_path = titlebar_action_icon_path(active_action.as_ref());
        let actions_label = workarea_header_quick_action_label(active_action.as_ref());
        /*
        Quick Actions is a discoverable header control on desktop, including
        before the first Action has been configured. Keep it visible on Windows
        as it is on macOS so its empty-state click can open Settings > Actions;
        Linux retains its existing configured-action-only behavior.
        */
        let show_actions_button =
            cfg!(any(target_os = "macos", target_os = "windows")) || active_action.is_some();
        let git_icon_path = self
            .titlebar_git_menu_state
            .as_ref()
            .map(|state| titlebar_git_action_icon_path(state.primary_action))
            .unwrap_or(TITLEBAR_ICON_GIT_COMMIT);
        let git_summary = self.workarea_header_git_summary();
        let (open_target_icon_path, _open_target_icon_size) = self.titlebar_open_target_icon();
        // While Claude is on only the app's own controls stay (app/claude_web/header.rs).
        let shown = |control| self.header_control_shown(control);
        let show_start = show_actions_button
            && shown(HeaderControl::Actions)
            && !self.built_in_feature_button_hidden(
                ghostex_settings_catalog::built_in_extensions::ACTIONS,
            )
            && drawn(HeaderSlot::Start);
        let show_open = shown(HeaderControl::OpenIn)
            && !self.built_in_feature_button_hidden(
                ghostex_settings_catalog::built_in_extensions::OPEN_IN,
            )
            && drawn(HeaderSlot::Open);
        let show_commit = shown(HeaderControl::Commit)
            && !self.titlebar_button_hidden(
                GIT_ACTIONS_TITLEBAR_BUTTON_HIDDEN_SETTINGS_KEY,
                "gitActions",
            )
            && drawn(HeaderSlot::Commit);
        // In a pane's bar in Flow an icon alone says its name.
        let named = |name: SharedString| (compact && self.islands_on()).then_some(name);
        let mut segments: Vec<AnyElement> = Vec::new();
        if show_start {
            segments.push(self.render_workarea_header_split_button(
                WorkareaHeaderSplitButton {
                    id: "ghostex-gpui-workarea-header-button-actions",
                    kind: GpuiTitlebarPopupKind::Actions,
                    icon: actions_icon_path,
                    icon_size: 16.0,
                    label: actions_label,
                    dimmed: self.titlebar_quick_action_button_on_cooldown(),
                    busy: false,
                    rich_label: None,
                    tooltip: named(match &active_action {
                        Some(action) if !action.name.trim().is_empty() => {
                            action.name.trim().to_string().into()
                        }
                        _ => ghostex_i18n::tr("Start").into(),
                    }),
                    hide_icon: false,
                },
                compact,
                scale,
                run_quick_action,
                toggle_quick_actions_menu,
                window,
                cx,
            ));
        }
        if show_open {
            segments.push(self.render_workarea_header_split_button(
                WorkareaHeaderSplitButton {
                    id: "ghostex-gpui-workarea-header-button-open-project",
                    kind: GpuiTitlebarPopupKind::OpenTargets,
                    icon: open_target_icon_path,
                    icon_size: 13.0,
                    label: ghostex_i18n::tr("Open").into(),
                    dimmed: false,
                    busy: false,
                    rich_label: None,
                    tooltip: named(ghostex_i18n::tr("Open").into()),
                    hide_icon: false,
                },
                compact,
                scale,
                open_active_open_target,
                toggle_open_targets_menu,
                window,
                cx,
            ));
        }
        if show_commit {
            segments.push(
                self.render_workarea_header_split_button(
                    WorkareaHeaderSplitButton {
                        id: "ghostex-gpui-workarea-header-button-git",
                        kind: GpuiTitlebarPopupKind::Git,
                        icon: git_icon_path,
                        icon_size: 16.0,
                        label: ghostex_i18n::tr("Commit").into(),
                        dimmed: false,
                        busy: self
                            .titlebar_git_menu_state
                            .as_ref()
                            .is_some_and(|state| state.is_busy),
                        rich_label: git_summary.render(scale),
                        tooltip: git_summary
                            .tooltip()
                            .map(SharedString::from)
                            .or_else(|| named(ghostex_i18n::tr("Commit").into())),
                        hide_icon: git_summary.shows_arrows(),
                    },
                    compact,
                    scale,
                    toggle_git_menu,
                    toggle_git_menu,
                    window,
                    cx,
                ),
            );
        }
        segments
    }

    /// The header's trailing controls, in the order the mockup lists them: the three split buttons,
    /// then the command terminal and view panel toggles.
    pub(crate) fn render_workarea_header_actions(
        &self,
        compact: bool,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        // While Claude is on only the app's own controls stay (app/claude_web/header.rs).
        let shown = |control| self.header_control_shown(control);
        let pinned_extension_buttons = if shown(HeaderControl::PinnedExtensions) {
            self.render_titlebar_pinned_extension_buttons(window, cx)
        } else {
            Vec::new()
        };
        // Pinned or in use (header_pins.rs); each button's own checks still decide if it applies.
        let drawn_slots = HeaderSlot::ALL.map(|slot| self.header_slot_drawn(slot, cx));
        let drawn = move |slot: HeaderSlot| {
            HeaderSlot::ALL
                .iter()
                .position(|candidate| *candidate == slot)
                .is_some_and(|index| drawn_slots[index])
        };
        /*
        CDXC:Titlebar 2026-11-20 DECISION:
        User: "separate these 2 please, I like them separate like they used to be, 2 buttons not one
        wide button". Start, Open and Commit are each their own outlined split button (main half,
        divider, arrow) with a gap between them again. Supersedes the shared outline of
        2026-11-19 (Q4196 C); the pins, the ⋯ menu and the one icon size from that change stay.
        */
        let segments = self.render_project_buttons(compact, 1.0, drawn, window, cx);
        let buttons = h_flex()
            .flex_shrink_0()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .items_center()
            .children(pinned_extension_buttons)
            .map(|this| {
                if !shown(HeaderControl::PromptEditorOrExitFocus) {
                    return this;
                }
                // Prompt Editor and Exit Focus share the same header slot;
                // when both are eligible only Prompt Editor renders.
                if self.prompt_editor_daemon_open {
                    return this.child(self.render_titlebar_prompt_editor_button(cx));
                }
                if let Some(signature) = self.titlebar_exit_focus_control_signature() {
                    return this.child(self.render_titlebar_exit_focus_button(signature, cx));
                }
                this
            })
            // A clone or other long job in progress (CDXC:BackgroundJobs in window/jobs_popover_view.rs).
            .children(self.render_workarea_header_jobs_button(cx))
            // The Voice button leads the split buttons (CDXC:VoiceMode in voice_agent/header_button.rs),
            // while pinned or in a call.
            .when(
                crate::app::voice_agent::voice_agent_on()
                    && shown(HeaderControl::Voice)
                    && drawn(HeaderSlot::Voice),
                |this| this.child(self.render_workarea_header_voice_button(1.0, cx)),
            )
            .children(segments);
        // The pinned controls and the two panel toggles never scroll out of reach: only the split buttons
        // and pinned extensions before them can, so a narrow column loses the least-needed first.
        let pinned = h_flex()
            .flex_shrink_0()
            .h(px(TITLEBAR_CONTROL_HEIGHT))
            .items_center()
            .gap(px(WORKAREA_HEADER_PINNED_GAP))
            .ml(px(6.0))
            // Approvals put aside with Escape or Close, until answered (notice_modal_host.rs).
            .children(self.render_approvals_waiting_pill(compact, cx))
            .children(self.render_workarea_header_box_chip(compact, cx))
            .when(shown(HeaderControl::ClaudeCloud), |this| {
                this.children(self.render_workarea_header_claude_cloud_button(compact, cx))
            })
            .when(
                shown(HeaderControl::SessionDetails) && drawn(HeaderSlot::SessionDetails),
                |this| this.children(self.render_workarea_header_session_details_button(cx)),
            )
            .when(drawn(HeaderSlot::Share), |this| {
                this.children(self.render_workarea_header_share_button(cx))
            })
            // The focused session in a window of its own (app/session_popup/).
            .when(drawn(HeaderSlot::Popout), |this| {
                this.children(self.render_workarea_header_session_popup_button(cx))
            })
            // What is not pinned (header_pins.rs). The app menus the old trailing ⋯ held stay in the
            // sidebar's menu (CDXC:Titlebar 2026-11-11 DECISION in titlebar/menu_panels.rs).
            .children(self.render_workarea_header_more_button(cx))
            // With a view open the toggles end the view tab strip instead (render_workarea_panel_toggles).
            .when(
                !self.workarea_header_hosts_view_tab_strip() && shown(HeaderControl::PanelToggles),
                |this| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .ml(px(self.workarea_header_closing_clearance()))
                            .child(self.render_workarea_panel_toggles(cx)),
                    )
                },
            )
            .child(self.render_titlebar_extension_popup_panel(window, cx));

        h_flex()
            .flex_shrink(1.0)
            .min_w_0()
            .max_w_full()
            .h_full()
            .items_center()
            .pr(px(
                WORKAREA_HEADER_EDGE_PADDING + self.workarea_header_opening_clearance()
            ))
            .child(
                h_flex()
                    .id("ghostex-gpui-workarea-header-controls-scroll")
                    .flex_shrink(1.0)
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .overflow_x_scroll()
                    .child(buttons),
            )
            .child(pinned)
    }
}
