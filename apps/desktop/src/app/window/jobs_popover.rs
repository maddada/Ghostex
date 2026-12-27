//! The jobs popover's window content: the app's jobs (app/background_jobs/) drawn by
//! jobs_popover_view.rs, with Cancel, Retry and Dismiss sent back to the app. The window takes
//! the popover's own height as jobs come and go.

use std::rc::Rc;

use gpui::{IntoElement, ParentElement as _, Render, Styled as _, Window, div, px};
use gpui_component::ElementExt as _;

use super::jobs_popover_view::{
    self as view, JOBS_POPOVER_WIDTH, JobRow, JobsAction, JobsHandler, JobsModel,
};
use crate::app::core::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::window_glass::*;
use crate::app::window::titlebar_panels::*;

/// The tallest the popover grows before its window stops following it.
pub(crate) const JOBS_POPOVER_MAX_HEIGHT: f32 = 520.0;

/// The first frame's height for `jobs` rows; the panel then sizes its window to what it drew.
pub(crate) fn jobs_popover_height(jobs: usize) -> f32 {
    (38.0 + 96.0 * jobs.max(1) as f32).min(JOBS_POPOVER_MAX_HEIGHT)
}

pub(crate) struct JobsPopoverPanel {
    main_app: gpui::WeakEntity<GhostexGpuiApp>,
    /// The app's jobs as last handed over (`GhostexGpuiApp::background_jobs_changed`).
    ///
    /// CDXC:BackgroundJobs 2026-12-01 WHY:
    /// Issue #972: clicking the header's "Clone failed" button crashed the app. gpui draws a new
    /// window once inside `open_window`, and the popover is opened from the app's own click
    /// handler, so reading the app from `render` hit it while it was still being updated. The
    /// panel draws this copy instead and never reads the app while it renders.
    rows: Vec<JobRow>,
    /// Held until its window has the popover's height, then shown (CDXC:AppModal 2026-11-13 in
    /// popup_frame.rs).
    hold: crate::app::window::popup_frame::PopupHoldState,
}

impl JobsPopoverPanel {
    pub(crate) fn new(main_app: gpui::WeakEntity<GhostexGpuiApp>, rows: Vec<JobRow>) -> Self {
        Self {
            main_app,
            rows,
            hold: Default::default(),
        }
    }

    /// The jobs moved: draw these from the next frame on.
    pub(crate) fn set_rows(&mut self, rows: Vec<JobRow>, cx: &mut gpui::Context<Self>) {
        self.rows = rows;
        cx.notify();
    }

    /// CDXC:BackgroundJobs 2026-12-09 WHY:
    /// Issue #1465: Retry on a failed clone crashed the app. The app hands the panel its new rows
    /// (`background_jobs_changed`) on every job move, so calling it from inside the panel's own
    /// click update re-entered the panel. The action runs once the panel's update has ended.
    fn act(&mut self, action: JobsAction, cx: &mut gpui::Context<Self>) {
        let main_app = self.main_app.clone();
        cx.defer(move |cx| {
            let _ = main_app.update(cx, |app, cx| match action {
                JobsAction::Cancel(id) => app.background_job_cancel(id, cx),
                JobsAction::Retry(id) => app.background_job_retry(id, cx),
                JobsAction::Dismiss(id) => app.background_job_dismiss(id, cx),
                JobsAction::RunInTerminal(id) => app.background_job_run_in_terminal(id, cx),
            });
        });
    }
}

impl Render for JobsPopoverPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let rows = self.rows.clone();
        let light = chrome_uses_light_appearance();
        let glass = window_glass_active();
        let model = JobsModel {
            rows,
            light,
            glass,
            // The header dropdowns' own surface, as the Share popover takes it (collab_share.rs).
            surface: Some(popup_menu_frame()),
        };
        let on: JobsHandler<Self> =
            Rc::new(|panel: &mut Self, action, _window, cx| panel.act(action, cx));
        let popover = view::render_jobs_popover(&model, &on, cx);
        let hold = self.hold.clone();
        let main_app = self.main_app.clone();
        let measured = div().w(px(JOBS_POPOVER_WIDTH)).child(popover).on_prepaint(
            move |bounds, window, cx| {
                let height = bounds
                    .size
                    .height
                    .as_f32()
                    .clamp(60.0, JOBS_POPOVER_MAX_HEIGHT);
                let reveal_app = main_app.clone();
                crate::app::window::popup_frame::fit_popup_window_to_content(
                    height,
                    true,
                    &hold,
                    &main_app,
                    window,
                    cx,
                    move |cx| {
                        let _ = reveal_app.update(cx, |app, cx| {
                            app.reveal_titlebar_popup(GpuiTitlebarPopupKind::Jobs, cx)
                        });
                    },
                );
            },
        );
        crate::app::window::popup_frame::popup_open_frame_held(
            div().size_full(),
            measured,
            self.hold.get() == crate::app::window::popup_frame::PopupHold::Held,
            false,
            cx.reduce_motion(),
        )
    }
}
