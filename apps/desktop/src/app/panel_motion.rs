//! The reveal and hide motion of the window's collapsible panels: the sidebar, the view panel and
//! the command pane, bottom or right. One spring drives all of them so they open and close alike.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{Context, Window};

use crate::GhostexGpuiApp;

mod tween;
pub(crate) use tween::*;

/// Whether the view panel itself is sliding open or shut this frame. Its page is the only one a
/// slide clips; every other slide just pushes pages, which then resize live.
static VIEW_PANEL_SLIDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn view_panel_sliding() -> bool {
    VIEW_PANEL_SLIDING.load(Ordering::Relaxed)
}

/// Whether the view panel is shut and would slide if it opened now: a page shown at this point is
/// the panel opening, and it starts transparent so its last frame never flashes before the slide's
/// first paint takes it over (`CefSurface::set_visible`).
static VIEW_PANEL_WOULD_SLIDE_OPEN: AtomicBool = AtomicBool::new(false);

pub(crate) fn view_panel_would_slide_open() -> bool {
    VIEW_PANEL_WOULD_SLIDE_OPEN.load(Ordering::Relaxed)
}

/// The three panels' motion, sampled once at the top of each root render so the body and the
/// header band read the same frame.
#[derive(Debug, Default)]
pub(crate) struct PanelMotions {
    /// The icon rail, which slides away when its pin is taken out (sidebar_rail/pinned_open.rs).
    pub(crate) rail: PanelMotion,
    pub(crate) sidebar: PanelMotion,
    pub(crate) view_panel: PanelMotion,
    /// The Agents Panel (the sessions column beside an open view), folded away by the Agents Panel
    /// toggle and Expand.
    pub(crate) agents_column: PanelMotion,
    pub(crate) command_pane: PanelMotion,
    /// The command pane's dock side the last frame, so a dock move resets instead of animating.
    command_pane_side: Option<crate::app::model::GpuiCommandPaneSide>,
    /// The project on screen the last frame. The view panel and the command pane belong to the
    /// project, so switching projects shows the new one's panels as they are rather than sliding.
    project_id: Option<String>,
    /// Whether the view panel showed the picker the last frame it was open. The picker is GPUI's
    /// own drawing, so a closing slide keeps it in the frame to fade it out; a view's native page
    /// is gone with the view.
    pub(crate) view_panel_showed_picker: bool,
    /// What the chats and terminals beside the panels are yet to get in width (below 0: to give)
    /// after this frame, and the width they share in it.
    pub(crate) agents_width_to_come: (f32, f32),
    was_animating: bool,
    /// The time the last frame showed.
    shown: Option<web_time::Instant>,
}

impl PanelMotions {
    /// Whether a panel was still sliding on the last frame drawn.
    pub(crate) fn animating(&self) -> bool {
        self.was_animating
    }

    /// The time this frame shows (`even_time`).
    fn next_time(&mut self, refresh: Option<std::time::Duration>) -> web_time::Instant {
        let real = web_time::Instant::now();
        let now = match (self.shown, refresh) {
            (Some(shown), Some(refresh)) if self.was_animating && !refresh.is_zero() => {
                let passed = match real.checked_duration_since(shown) {
                    Some(passed) => passed.as_secs_f64(),
                    None => -shown.duration_since(real).as_secs_f64(),
                };
                let step = even_time(0.0, passed, refresh.as_secs_f64());
                shown + std::time::Duration::from_secs_f64(step)
            }
            _ => real,
        };
        self.shown = Some(now);
        now
    }

    /// The next frame shows every panel where it belongs, without a slide: the window switched
    /// between Gx Air and Gx Max.
    pub(crate) fn settle(&mut self) {
        self.rail.reset();
        self.sidebar.reset();
        self.view_panel.reset();
        self.agents_column.reset();
        self.command_pane.reset();
        self.was_animating = true;
    }
}

impl GhostexGpuiApp {
    /// Samples every panel's spring for this frame and keeps frames coming while one runs. Called
    /// at the top of the root render, before anything reads a panel's size.
    pub(crate) fn sample_panel_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.panel_motion.next_time(window.refresh_interval(cx));
        let reduce_motion = cx.reduce_motion();
        let rail_width = self.sidebar_rail_width_at_rest();
        let motion = &mut self.panel_motion;
        motion.rail.catch_up(now);
        motion.rail.sample(
            rail_width > 0.0,
            crate::app::sidebar_rail::RAIL_WIDTH,
            0.0,
            reduce_motion,
            now,
        );
        motion.sidebar.catch_up(now);
        motion.view_panel.catch_up(now);
        motion.agents_column.catch_up(now);
        motion.command_pane.catch_up(now);

        if self.panel_motion.project_id != self.agents_workspace_project_id {
            self.panel_motion
                .project_id
                .clone_from(&self.agents_workspace_project_id);
            self.panel_motion.view_panel.reset();
            self.panel_motion.agents_column.reset();
            self.panel_motion.command_pane.reset();
        }

        let sidebar_open =
            crate::app::model::gpui_sidebar_chrome_visible(self.sidebar_layout_collapsed());
        self.sample_sidebar_motion(sidebar_open, reduce_motion, now, cx);

        if self.view_panel_maximized() {
            self.panel_motion.view_panel.reset();
        } else {
            // The panel in its own window is closed as far as the main window's layout goes.
            let open = self.view_panel_open() && !self.side_panel_popped_out();
            if open {
                self.panel_motion.view_panel_showed_picker = self.view_picker_open();
            }
            let extent = if open {
                self.workarea_split_widths_at_rest(window).1
            } else {
                0.0
            };
            self.panel_motion
                .view_panel
                .sample(open, extent, 0.0, reduce_motion, now);
        }

        // The Agents Panel folds only beside an open panel (a view or the picker); without one it is
        // the whole workarea.
        if self.view_panel_open() && !self.side_panel_popped_out() {
            let open = !self.view_panel_maximized();
            let extent = self.workarea_split_widths_at_rest(window).0;
            self.panel_motion
                .agents_column
                .sample(open, extent, 0.0, reduce_motion, now);
        } else {
            self.panel_motion.agents_column.reset();
        }

        let (side, open, extent, closed) = self.command_pane_motion_state(window);
        if self.panel_motion.command_pane_side != side {
            self.panel_motion.command_pane.reset();
            self.panel_motion.command_pane_side = side;
        }
        if side.is_some() {
            self.panel_motion
                .command_pane
                .sample(open, extent, closed, reduce_motion, now);
        }

        let animating = self.panel_motion.rail.frame().animating
            || self.panel_motion.sidebar.frame().animating
            || self.panel_motion.view_panel.frame().animating
            || self.panel_motion.agents_column.frame().animating
            || self.panel_motion.command_pane.frame().animating;
        let sidebar = self.panel_motion.sidebar.frame();
        let others = self.panel_motion.rail.frame().animating
            || self.panel_motion.view_panel.frame().animating
            || self.panel_motion.agents_column.frame().animating
            || self.panel_motion.command_pane.frame().animating;
        let slide = (sidebar.animating && !others).then_some(SidebarSlide {
            opening: sidebar.opening,
            done: if sidebar.opening {
                sidebar.opened
            } else {
                1.0 - sidebar.opened
            },
        });
        set_sidebar_slide(window, slide);
        VIEW_PANEL_SLIDING.store(
            self.panel_motion.view_panel.frame().animating,
            Ordering::Relaxed,
        );
        VIEW_PANEL_WOULD_SLIDE_OPEN.store(
            !self.view_panel_open() && !reduce_motion && !panel_motion_duration().is_zero(),
            Ordering::Relaxed,
        );
        crate::terminal_element::set_grid_resize_held(animating);
        let motion = &self.panel_motion;
        let docked_right = side == Some(crate::app::model::GpuiCommandPaneSide::Right);
        let command = motion.command_pane.frame().remaining;
        // The gap between the sidebar and the card comes and goes with the sidebar. Without it a chat
        // was laid out a few points too wide, and its text could wrap anew as the sidebar stopped.
        let gutter = self.work_area_gutter_at_rest() - self.work_area_gutter_now();
        let to_come = -(motion.rail.frame().remaining
            + motion.sidebar.frame().remaining
            + gutter
            + motion.view_panel.frame().remaining
            + if docked_right { command } else { 0.0 });
        let rest = self.workarea_split_widths_at_rest(window).0;
        self.panel_motion.agents_width_to_come = (to_come, rest - to_come);
        if animating {
            window.request_animation_frame();
        } else if self.panel_motion.was_animating {
            // Views whose bounds did not change on the settling frame are reused from the cache and
            // would keep a held terminal grid or a transparent page; one full refresh lets every
            // one of them take its final size.
            cx.defer_in(window, |_, window, _| window.refresh());
        }
        self.panel_motion.was_animating = animating;
    }
}

impl GhostexGpuiApp {
    /// The sidebar beside the islands runs on their clock (`Scene::side`), so its edge and the
    /// strip's are drawn from the same step; beside Classic's card it has its own.
    fn sample_sidebar_motion(
        &mut self,
        open: bool,
        reduce_motion: bool,
        now: web_time::Instant,
        cx: &mut Context<Self>,
    ) {
        let open_extent = self.sidebar_width + crate::app::consts::SIDEBAR_DIVIDER_WIDTH;
        let closed_extent = self.sidebar_closed_extent();
        if self.islands_on()
            && let Some(stage) = self.islands_stage_if_drawn()
        {
            let still = reduce_motion || panel_motion_duration().is_zero();
            let turns = self.panel_motion.sidebar.turns(open) && !still;
            let extent = if open { open_extent } else { closed_extent };
            let side = stage.update(cx, |stage, _| stage.sidebar_is(extent, turns));
            if !still && !self.islands_covered() {
                self.panel_motion
                    .sidebar
                    .follow(open, open_extent, closed_extent, side);
                return;
            }
        }
        self.panel_motion
            .sidebar
            .sample(open, open_extent, closed_extent, reduce_motion, now);
    }

    /// The command pane's dock side (none while it floats, which does not animate), whether it is
    /// open, its size open (its rail included), and the size it collapses to.
    fn command_pane_motion_state(
        &self,
        window: &Window,
    ) -> (
        Option<crate::app::model::GpuiCommandPaneSide>,
        bool,
        f32,
        f32,
    ) {
        use crate::app::consts::{
            COMMAND_PANE_SPLIT_HANDLE_THICKNESS, WORKSPACE_SPLIT_HANDLE_THICKNESS,
        };
        use crate::app::model::{CommandPaneWorkspaceLayoutPlan as Plan, GpuiCommandPaneSide};
        let side = self.command_pane_side;
        let (open, extent, closed) = match self.command_pane_layout_plan(window) {
            Plan::Pinned { panel_height } => {
                (true, panel_height + WORKSPACE_SPLIT_HANDLE_THICKNESS, 0.0)
            }
            Plan::PinnedRight { panel_width } => {
                (true, panel_width + COMMAND_PANE_SPLIT_HANDLE_THICKNESS, 0.0)
            }
            Plan::Collapsed { bottom_reservation } => (
                false,
                0.0,
                if side == GpuiCommandPaneSide::Bottom {
                    bottom_reservation.height
                } else {
                    0.0
                },
            ),
            Plan::Hidden => (false, 0.0, 0.0),
        };
        (Some(side), open, extent, closed)
    }

    /// This frame's command pane layout, from the same inputs its renderer and the header band use.
    pub(crate) fn command_pane_layout_plan(
        &self,
        window: &Window,
    ) -> crate::app::model::CommandPaneWorkspaceLayoutPlan {
        // Gx Air has no terminal panel; the pane keeps its mode for Gx Max.
        if self.gx_air_on() {
            return crate::app::model::CommandPaneWorkspaceLayoutPlan::Hidden;
        }
        let workspace_width = crate::app::model::command_pane_workspace_width(
            window,
            self.sidebar_extent_at_rest(),
            self.sidebar_rail_width_at_rest(),
        );
        crate::app::model::command_pane_workspace_layout_plan(
            self.command_pane.mode,
            self.command_pane.has_panel_sessions(),
            crate::app::model::command_pane_content_height(window),
            self.command_pane.height_ratio,
            self.command_pane_side,
            workspace_width,
            self.command_pane.width_ratio,
        )
    }
}
