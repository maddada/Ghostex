//! Cached GPUI view for the workarea header band, so chat scroll ticks, composer animations,
//! caret blinks, and 30 FPS indicator pulses replay the header from GPUI's retained cache instead of
//! rebuilding and laying out every header control and tab strip item on every frame.

use gpui::{
    AnyElement, AppContext as _, Context, IntoElement, Render, Styled as _, WeakEntity, Window,
    div, px,
};

use crate::GhostexGpuiApp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WorkareaHeaderKey {
    settings_rev: u64,
    theme_roles_rev: u64,
    fullscreen: bool,
    window_active: bool,
    hosts_tab_strip: bool,
    maximized: bool,
    action_cooldown: bool,
    notch_bits: Option<(u32, u32)>,
    trailing_reserve_bits: u32,
}

/// Leaf view holding the workarea header band (header row, optional split handle, optional view
/// tab strip, and right-dock reserve). Mounted via `AnyView::cached(...)` so frames triggered only
/// by child views (chat scroll, composer tween, caret blink, indicator overlay) skip rebuilding
/// the header completely.
pub(super) struct WorkareaHeaderHost {
    app: WeakEntity<GhostexGpuiApp>,
}

impl Render for WorkareaHeaderHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.app.upgrade() {
            Some(app) => app.update(cx, |app, cx| {
                app.render_workarea_header_body(window, cx)
                    .into_any_element()
            }),
            None => div().into_any_element(),
        }
    }
}

impl GhostexGpuiApp {
    /// Cached workarea header band mounted at the top of the workspace column.
    pub(crate) fn render_workarea_header(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hosts_tab_strip = self.workarea_header_hosts_view_tab_strip();
        let maximized = self.view_panel_maximized();
        let band_height = self.workarea_header_band_height();
        let trailing_reserve = self.workarea_header_trailing_dock_reserve(window);
        let notch_bits = self
            .work_area_card_notch()
            .map(|notch| (notch.width.to_bits(), notch.height.to_bits()));
        let key = WorkareaHeaderKey {
            settings_rev: crate::shared_settings::shared_sidebar_settings_snapshot().revision(),
            theme_roles_rev: crate::app::helpers::theme_roles_revision(),
            fullscreen: window.is_fullscreen(),
            window_active: window.is_window_active(),
            hosts_tab_strip,
            maximized,
            action_cooldown: self.titlebar_quick_action_button_on_cooldown(),
            notch_bits,
            trailing_reserve_bits: trailing_reserve.to_bits(),
        };
        let is_git_busy = self
            .titlebar_git_menu_state
            .as_ref()
            .is_some_and(|state| state.is_busy);
        let force_redraw = self.panel_motion.animating()
            || is_git_busy
            || self.pending_titlebar_popup_open.is_some();

        let app = cx.weak_entity();
        let host = self
            .header_pins
            .host
            .get_or_insert_with(|| cx.new(|_| WorkareaHeaderHost { app }))
            .clone();
        if window.view_was_notified(cx.entity_id())
            || force_redraw
            || self.header_pins.host_key.get() != Some(key)
        {
            self.header_pins.host_key.set(Some(key));
            window.render_view_this_frame(host.entity_id());
        }
        gpui::AnyView::from(host)
            .cached(
                gpui::StyleRefinement::default()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(band_height)),
            )
            .into_any_element()
    }
}
