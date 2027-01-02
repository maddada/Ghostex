//! The sidebar resize divider, drag, width reset, collapse, hover reveal polling and the command pane side.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;

use crate::app::floating_reveal::model::SIDEBAR_HOVER_REVEAL_ACTIVE_POLL;
use crate::app::floating_reveal::model::SIDEBAR_HOVER_REVEAL_IDLE_POLL;

use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::MouseMoveEvent;
use gpui::MouseUpEvent;
use gpui::ParentElement as _;
use gpui::Pixels;
use gpui::StatefulInteractiveElement as _;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;

/// Narrower than this the open list and two islands do not fit side by side.
const FLOW_DOCKED_SIDEBAR_MIN_WINDOW: f32 = 960.0;

use crate::app::consts::*;
use crate::app::helpers::*;
use crate::app::model::*;
use crate::app::render::resize_rail::*;
use crate::*;

impl GhostexGpuiApp {
    pub(crate) fn render_sidebar_resize_divider(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        let (edge_offset, grab_side) = sidebar_divider_grab_edge();
        div()
            .id("ghostex-gpui-sidebar-resize-divider")
            .relative()
            .flex_shrink_0()
            .w(px(SIDEBAR_DIVIDER_WIDTH))
            .h_full()
            // The divider is part of the work area frame's gutter and draws nothing of its own:
            // the body row (or, under glass, the gutter ring) paints there, and the card's border
            // is the only edge. It stays the grab target.
            // Under glass the ring starts at this divider's snapped edge.
            .child(crate::app::element::work_area_frame_sidebar_edge_marker())
            .child(resize_rail_deferred_strip(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(edge_offset))
                    .w(px(SIDEBAR_DIVIDER_WIDTH))
                    .child(
                        resize_rail_grab_strip(
                            "ghostex-gpui-sidebar-resize-grab-strip",
                            WorkspaceSplitAxis::Horizontal,
                            grab_side,
                        )
                        .on_hover(cx.listener(|this, hovered, _, cx| {
                            this.set_sidebar_divider_hovering(*hovered, cx);
                        }))
                        .on_mouse_move(cx.listener(|this, _event: &MouseMoveEvent, _window, cx| {
                            // A row dragged over the edge never hovers it, so nothing would end that.
                            if !cx.has_active_drag() {
                                this.set_sidebar_divider_hovering(true, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                this.handle_sidebar_divider_mouse_down(event, window, cx);
                            }),
                        )
                        .when(self.sidebar_divider_hover_visible, |this| {
                            this.child(resize_rail_hover_line(
                                "ghostex-gpui-sidebar-resize-divider-hover-line",
                                WorkspaceSplitAxis::Horizontal,
                                grab_side,
                            ))
                        }),
                    ),
            ))
    }

    pub(crate) fn set_sidebar_divider_hovering(
        &mut self,
        hovered: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.sidebar_divider_hovering == hovered {
            if !hovered && self.sidebar_divider_hover_visible {
                self.sidebar_divider_hover_visible = false;
                cx.notify();
            }
            return;
        }

        self.sidebar_divider_hover_epoch = self.sidebar_divider_hover_epoch.wrapping_add(1);
        self.sidebar_divider_hovering = hovered;

        if !hovered {
            self.sidebar_divider_hover_visible = false;
            cx.notify();
            return;
        }

        self.sidebar_divider_hover_visible = false;
        let epoch = self.sidebar_divider_hover_epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SIDEBAR_DIVIDER_HOVER_DELAY)
                .await;

            let _ = this.update(cx, |this, cx| {
                if this.sidebar_divider_hover_epoch == epoch && this.sidebar_divider_hovering {
                    this.sidebar_divider_hover_visible = true;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn handle_sidebar_root_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.handle_sidebar_drag_move(event, window, cx);

        let hovering =
            self.sidebar_drag.is_some() || self.sidebar_divider_contains_mouse_position(event);
        self.set_sidebar_divider_hovering(hovering, cx);
    }

    pub(crate) fn sidebar_divider_contains_mouse_position(&self, event: &MouseMoveEvent) -> bool {
        self.sidebar_divider_contains_position(event.position)
    }

    pub(crate) fn sidebar_divider_contains_position(&self, position: gpui::Point<Pixels>) -> bool {
        if !gpui_sidebar_chrome_visible(self.sidebar_layout_collapsed()) {
            return false;
        }
        let x = position.x.as_f32();
        let (start_x, end_x) =
            gpui_sidebar_divider_x_bounds(self.sidebar_width + self.sidebar_rail_width());
        // The band is the line the strip sits on: the card's left border under the frame.
        let (edge_offset, _) = sidebar_divider_grab_edge();
        let (start_x, end_x) = (start_x + edge_offset, end_x + edge_offset);

        // CDXC:Sidebar 2026-09-20 WHY:
        // The divider used to start below the titlebar row. That row is gone, so the body row and
        // its divider own the window from its top edge down; the header is a child of the
        // workspace column to the divider's right and never overlaps this band.
        x >= start_x && x <= end_x
    }

    pub(crate) fn handle_sidebar_divider_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        window.prevent_default();
        cx.stop_propagation();

        if event.click_count >= 2 {
            self.reset_sidebar_width(window);
            cx.notify();
            return;
        }

        self.sidebar_drag = Some(SidebarDragState {
            start_x: event.position.x.as_f32(),
            start_width: self.sidebar_width,
        });
        self.set_sidebar_divider_hovering(true, cx);
        // The grab strip stops blocking the mouse once a drag is active, which needs a new frame even
        // when the hover state above was already set.
        cx.notify();
    }

    pub(crate) fn handle_sidebar_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(drag) = self.sidebar_drag else {
            return;
        };

        if !event.dragging() {
            self.finish_sidebar_drag(cx);
            return;
        }

        window.prevent_default();
        cx.stop_propagation();

        let max_width = self.sidebar_max_width(window);
        let delta = event.position.x.as_f32() - drag.start_x;
        let next_width = clamp_sidebar_width(drag.start_width + delta, max_width);
        if (next_width - self.sidebar_width).abs() >= 0.5 {
            self.sidebar_width = next_width;
            self.choose_sidebar_width(next_width);
            cx.notify();
        }
    }

    pub(crate) fn handle_sidebar_drag_mouse_up(
        &mut self,
        _event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.sidebar_drag.is_some() {
            window.prevent_default();
            cx.stop_propagation();
        }
        self.finish_sidebar_drag(cx);
    }

    pub(crate) fn finish_sidebar_drag(&mut self, cx: &mut gpui::Context<Self>) {
        if self.sidebar_drag.take().is_none() {
            return;
        }
        self.clear_sidebar_divider_hover_state();
        self.persist_sidebar_width_if_lead_window();
        cx.notify();
    }

    pub(crate) fn reset_sidebar_width(&mut self, window: &Window) {
        let reset_width = match self.gx_air_on() {
            true => crate::app::gx_air::SIDEBAR_WIDTH,
            false => read_sidebar_default_width_setting().unwrap_or(SIDEBAR_RESET_WIDTH),
        };
        self.choose_sidebar_width(reset_width);
        self.sidebar_width = clamp_sidebar_width(reset_width, self.sidebar_max_width(window));
        self.cancel_sidebar_divider_interaction_state();
        self.persist_sidebar_width_if_lead_window();
    }

    /// The width the user wants, whatever this window has room for.
    pub(crate) fn sidebar_wanted_width(&self) -> f32 {
        match self.gx_air_on() {
            true => self.gx_air.sidebar_width,
            false => self.sidebar_chosen_width,
        }
    }

    fn choose_sidebar_width(&mut self, width: f32) {
        match self.gx_air_on() {
            true => self.gx_air.sidebar_width = width,
            false => self.sidebar_chosen_width = width,
        }
    }

    /// The widest the sidebar may be drawn in this window now. In Flow the views are islands that
    /// scroll, so none of them takes its minimum from the sidebar.
    pub(crate) fn sidebar_max_width(&self, window: &Window) -> f32 {
        let mode = if self.islands_on() {
            TitlebarMode::Agents
        } else {
            self.active_mode
        };
        current_sidebar_max_width(window, mode, self.sidebar_rail_width_at_rest())
    }

    /// The saved width is the one the next launch opens with, which is the lead window's; a New
    /// Window keeps its own width to itself (app/workspace_windows/).
    fn persist_sidebar_width_if_lead_window(&self) {
        // Gx Air's is in the window's own layout, and Gx Max keeps its own.
        if self.gx_air_on() {
            self.persist_shell_layout_state();
            return;
        }
        if self.is_lead_window() {
            persist_sidebar_width_setting(self.sidebar_chosen_width);
        }
    }

    pub(crate) fn cancel_sidebar_divider_interaction_state(&mut self) {
        self.sidebar_drag = None;
        self.clear_sidebar_divider_hover_state();
    }

    pub(crate) fn clear_sidebar_divider_hover_state(&mut self) {
        self.sidebar_divider_hovering = false;
        self.sidebar_divider_hover_visible = false;
        self.sidebar_divider_hover_epoch = self.sidebar_divider_hover_epoch.wrapping_add(1);
    }

    /// Whether the docked sidebar is out of the layout this frame: collapsed by the user, or hidden
    /// while the window is too narrow for it (`sync_sidebar_hidden_for_narrow_window`). Everything
    /// that lays out or draws from the sidebar reads this; saving and the per-view layouts read
    /// `sidebar_collapsed`, the user's own setting.
    pub(crate) fn sidebar_layout_collapsed(&self) -> bool {
        // Gx Air's always shows, and leaves Gx Max's own setting alone.
        !self.gx_air_on() && (self.sidebar_collapsed || self.sidebar_hidden_for_narrow_window)
    }

    /// CDXC:Workarea 2026-12-10 DECISION:
    /// User (Q1074, "A"): "the docked sidebar hides itself while the window is too narrow for all three and comes back when it widens, without changing your sidebar setting". With a view open beside the Agents column (not maximised, not popped out), a window that cannot hold the rail, the docked sidebar at its minimum, the Agents column's 388pt and the view panel's 455pt leaves the sidebar out of the layout, as if collapsed, so the panel no longer runs past the window's right edge. `sidebar_collapsed` and everything saved from it stay as they are; the edge-hover floating sidebar and the sidebar toggle open it over the work area meanwhile (`toggle_sidebar_from_user`). The sidebar shrinks toward its minimum first (`current_sidebar_max_width`), and the hide and the return do not animate.
    pub(crate) fn sync_sidebar_hidden_for_narrow_window(
        &mut self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let view_beside_agents =
            self.view_panel_open() && !self.view_panel_maximized() && !self.side_panel_popped_out();
        let width = window.bounds().size.width.as_f32();
        let hidden = if self.islands_on() {
            // Beside the column the list opens over the islands where it would leave them no room.
            width < FLOW_DOCKED_SIDEBAR_MIN_WINDOW && self.sidebar_closes_to_column()
        } else {
            view_beside_agents && !docked_sidebar_fits_beside_open_view(width)
        };
        if hidden != self.sidebar_hidden_for_narrow_window {
            self.sidebar_hidden_for_narrow_window = hidden;
            self.gx_store_update_narrow_column(&Default::default(), cx);
            self.panel_motion.sidebar.reset();
            self.cancel_sidebar_divider_interaction_state();
            // Wakes the floating reveal's parked sweep, which now has (or no longer has) an edge to watch.
            cx.notify();
        }
    }

    /// Toggle sidebar while the sidebar is hidden for a narrow window: floats it out as the edge
    /// hover does, or takes the floating sidebar away when it is already out.
    pub(crate) fn toggle_floating_sidebar_for_narrow_window(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let sidebar_out = self
            .floating_reveal
            .panel
            .as_ref()
            .is_some_and(|panel| panel.content.sidebar);
        if sidebar_out {
            self.close_floating_reveal(cx);
            self.sidebar_closed_by_toggle();
            return;
        }
        self.floating_reveal.want.sidebar = true;
        self.update_sidebar_reveal(true, false, cx);
    }

    pub(crate) fn toggle_gpui_sidebar_collapsed(&mut self, cx: &mut gpui::Context<Self>) {
        /*
        CDXC:Sidebar 2026-06-26-10:04:
        GPUI Cmd+B and the shared `toggleSidebarCollapsed` action collapse only shell chrome state. Preserve `sidebar_width` and cancel divider interaction state so expanding restores the user's resized sidebar without writing a zero-width setting or leaving stale hover/drag chrome active.
        */
        if self.gx_air_on() {
            return;
        }
        self.sidebar_collapsed = gpui_next_sidebar_collapsed_state(self.sidebar_collapsed);
        if self.sidebar_collapsed && self.sidebar_rail_hovered() {
            self.hold_sidebar_rail_reveal();
        }
        match self.sidebar_collapsed {
            true => self.sidebar_closed_by_toggle(),
            false => self.sidebar_shown_by_toggle(),
        }
        self.gx_store_update_narrow_column(&Default::default(), cx);
        self.cancel_sidebar_divider_interaction_state();
        self.update_sidebar_cef_surface_visibility(cx);
        self.persist_shell_layout_state();
        cx.notify();
    }

    pub(crate) fn update_sidebar_cef_surface_visibility(&mut self, cx: &mut gpui::Context<Self>) {
        self.update_sidebar_reveal(false, false, cx);
    }

    /// CDXC:Sidebar 2026-09-20 DECISION:
    /// User (ruling 7B, screen 10): edge-hover floating is on all three platforms, not macOS only.
    /// The gesture, its panel and its dismissal therefore live in `app/floating_reveal/`, which is
    /// shared; only the host that owns the child window is per platform. This supersedes the
    /// macOS-only reveal this function used to forward to.
    pub(crate) fn update_sidebar_reveal(
        &mut self,
        requested: bool,
        keep_under_pointer: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.update_floating_reveal(requested, keep_under_pointer, cx);
    }

    /// The gesture's clock. Pointer-leave is the only thing no element can report (the panel covers
    /// the strip that armed it), so one sweep owns the whole reveal. It tightens to a frame while a
    /// panel is on screen, because the backends that animate the slide themselves step it here.
    ///
    /// CDXC:Sidebar 2026-10-23 WHY:
    /// The sweep used to wake the app every 60ms for as long as the window existed, although with
    /// nothing folded away there is no edge to watch, and a minimized or covered window has no
    /// pointer over it. It now parks after a sweep that finds neither a panel or armed edge nor
    /// something folded away in a visible window, and wakes when the app changes (folding the
    /// sidebar or maximizing a view always notifies it) or the window is shown again. The sweep
    /// that parks has already hidden the macOS edge zone and closed any panel.
    pub(crate) fn start_sidebar_hover_reveal_polling(
        &self,
        window: &gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // Only the two observers own the slot a parked sweep waits on, so when the app and its
        // window are gone the slot goes with them and the parked sweep ends.
        let waker: Rc<RefCell<Option<oneshot::Sender<()>>>> = Rc::default();
        let parked_slot = Rc::downgrade(&waker);
        let window_visible = Rc::new(Cell::new(window.is_visible()));
        cx.observe_self({
            let waker = waker.clone();
            let window_visible = window_visible.clone();
            move |this, _cx| {
                if window_visible.get() && this.floating_reveal_sweep_needed() {
                    wake_floating_reveal_sweep(&waker);
                }
            }
        })
        .detach();
        window
            .observe_window_visibility(move |visibility, _window, _cx| {
                window_visible.set(visibility.is_visible());
                if visibility.is_visible() {
                    wake_floating_reveal_sweep(&waker);
                }
            })
            .detach();
        let window = window.window_handle();
        cx.spawn(async move |this, cx| {
            let mut interval = Some(SIDEBAR_HOVER_REVEAL_IDLE_POLL);
            loop {
                match interval {
                    Some(interval) => cx.background_executor().timer(interval).await,
                    None => {
                        let Some(slot) = parked_slot.upgrade() else {
                            break;
                        };
                        let (sender, receiver) = oneshot::channel();
                        *slot.borrow_mut() = Some(sender);
                        drop(slot);
                        // Canceled when the observers holding the slot are dropped with the app
                        // or its window, which the update below then reports.
                        let _ = receiver.await;
                    }
                }
                let result = window.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        if this.poll_floating_reveal(window, cx) {
                            Some(SIDEBAR_HOVER_REVEAL_ACTIVE_POLL)
                        } else if window.is_visible() && this.floating_reveal_eligible() {
                            Some(SIDEBAR_HOVER_REVEAL_IDLE_POLL)
                        } else {
                            None
                        }
                    })
                });
                match result {
                    Ok(Ok(next)) => interval = next,
                    _ => break,
                }
            }
        })
        .detach();
    }

    /// Whether the reveal's sweep has anything to watch: something folded away that the edge
    /// floats back, or a panel, an armed edge or a reveal asked for by name still pending.
    fn floating_reveal_sweep_needed(&self) -> bool {
        self.floating_reveal_eligible()
            || self.floating_reveal.panel.is_some()
            || self.floating_reveal.edge_hovered
            || self.floating_reveal.requested_until.is_some()
    }

    pub(crate) fn apply_gpui_command_pane_side_from_saved_settings(
        &mut self,
        settings_snapshot: &shared_settings::SharedSidebarSettingsSnapshot,
    ) {
        // Settings persists commandsPanelSide through the patch path; a save
        // whose side differs from the live placement re-docks the pane on the
        // next render instead of waiting for relaunch. Any in-flight rail drag
        // belongs to the old axis, so drop it rather than let it keep resizing.
        let saved_side = gpui_command_pane_side_from_shared_settings(settings_snapshot);
        if saved_side == self.command_pane_side {
            return;
        }
        self.command_pane_side = saved_side;
        self.command_pane.resize_drag = None;
        self.clear_command_resize_hover_state();
    }
}

/// Where the sidebar's grab strip and hover line sit, as an offset from the divider's left edge, and
/// which side of that line the strip covers.
///
/// CDXC:Sidebar 2026-11-25 DECISION:
/// User: "can we please make the line for resizing appear exactly on the frame's left line (so when i resize the line isnt off where i expect to hover?". The card's left border sits one gutter right of the divider (the divider's 1pt and the card's 5pt of padding), so the hover line drawn on the divider showed in the middle of the gutter, short of the edge the user sees and aims for. The strip and its line move onto the card's left border, the strip straddling it so the hit area is centred on that border, and the line's extra pixel goes into the gutter, never over the card's content, which may be a CEF page clipped inside the border (`ResizeRailGrabSide::FrameEdge`). The divider stays where it is, so the drag, the double-click reset and the glass ring that starts at its snapped edge are unchanged.
pub(crate) fn sidebar_divider_grab_edge() -> (f32, ResizeRailGrabSide) {
    (WORK_AREA_FRAME_MARGIN, ResizeRailGrabSide::FrameEdge)
}

/// Resumes a parked reveal sweep; a sweep that is running has nothing stored here.
fn wake_floating_reveal_sweep(waker: &RefCell<Option<oneshot::Sender<()>>>) {
    if let Some(sender) = waker.borrow_mut().take() {
        let _ = sender.send(());
    }
}
