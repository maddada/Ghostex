//! What the closed sidebar leaves beside the rail: a narrow column (native_sidebar/narrow_column.rs)
//! or nothing, and what the work area then does about the macOS lights.
//!
//! CDXC:Sidebar 2026-12-24 DECISION:
//! User, on what a closed sidebar leaves: "The lanes stay", and of Classic, whose work area then starts further right: "i think this should be a setting honestly and user can pick whether to keep things shown or just fully hide the sidebar (which would revert to how we're showing the sidebar in classic now basically." With the column the work area starts past the lights and has nothing to step around; without it the work area starts at the rail and steps around them (`work_area_card_notch`), in both layouts. Of Flow, whose islands and Inbox then left an empty strip beside the rail: "please make it like classic's sidebar when collapsed" (islands/inbox.rs, islands/element.rs). "pls make the one that hides it fully the default option. i'll play with both and decide which to keep. think we dont need both": hidden until the user picks the column, in both layouts.

use std::sync::atomic::{AtomicBool, Ordering};

use ghostex_gx_core::sidebar_rail::RAIL_COMMAND_TYPE;
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::{WORK_AREA_FRAME_BORDER, WORK_AREA_FRAME_MARGIN, mac_lights_tab_right};

/// The setting: "column" or "hidden", which is the default.
const SETTING: &str = "sidebarWhenClosed";

/// As wide as takes the work area past the macOS lights, and the same where there are none.
const COLUMN_WIDTH: f32 = 37.0;

/// The frame's gutter beside the sidebar or the column: the divider's 1pt counts toward it.
const GUTTER: f32 = WORK_AREA_FRAME_MARGIN - crate::app::consts::SIDEBAR_DIVIDER_WIDTH;

/// What the window drawn last does, to notice a change of it.
static LEAVES_COLUMN: AtomicBool = AtomicBool::new(false);

impl GhostexGpuiApp {
    /// Whether closing the sidebar leaves the narrow column.
    pub(crate) fn sidebar_closes_to_column(&self) -> bool {
        // Classic's too narrow window takes the sidebar away to make room, and Claude's page has a
        // sidebar of its own.
        if !self.islands_on() && (self.sidebar_hidden_for_narrow_window || self.claude_on()) {
            return false;
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        settings.object().get(SETTING).and_then(Value::as_str) == Some("column")
    }

    /// Called with every draw of the window: the setting and the layout can both change it.
    pub(crate) fn note_sidebar_leaves_column(&mut self, cx: &mut gpui::Context<Self>) {
        let column = self.sidebar_closes_to_column();
        if LEAVES_COLUMN.swap(column, Ordering::Relaxed) != column {
            self.gx_store_update_narrow_column(&Default::default(), cx);
        }
    }

    pub(crate) fn set_sidebar_when_closed(&mut self, choice: &str, cx: &mut gpui::Context<Self>) {
        self.handle_gpui_app_modal_update_settings_patch_message(
            &json!({
                "type": "updateSettingsPatch",
                "source": "sidebar:toggleMenu",
                "patch": { SETTING: choice },
            }),
            cx,
        );
        cx.notify();
    }

    /// The menu of Toggle sidebar: what closing the sidebar leaves, as in Settings > Sidebar.
    pub(crate) fn sidebar_toggle_menu(&self) -> Value {
        let column = self.sidebar_closes_to_column();
        let row = |label: &str, value: &str, checked: bool| {
            json!({
                "label": label,
                "checked": checked,
                "current": checked,
                "disabled": false,
                "command": { "type": RAIL_COMMAND_TYPE, "op": "whenClosed", "choice": value },
            })
        };
        json!([
            { "label": "When the sidebar is closed", "heading": true, "checked": false, "disabled": false },
            row("Keep a narrow column", "column", column),
            row("Hide it fully", "hidden", !column),
        ])
    }

    /// The column is in the window: the sidebar is closed and leaves it.
    pub(crate) fn sidebar_column_shown(&self) -> bool {
        self.sidebar_layout_collapsed() && self.sidebar_closes_to_column()
    }

    /// How wide the closed sidebar is.
    pub(crate) fn sidebar_closed_extent(&self) -> f32 {
        if !self.sidebar_closes_to_column() {
            0.0
        } else if self.window_lights_in_rail() {
            (mac_lights_tab_right() - self.sidebar_rail_width_at_rest() - GUTTER).max(COLUMN_WIDTH)
        } else {
            COLUMN_WIDTH
        }
    }

    /// The sidebar's width once nothing moves, with its divider.
    pub(crate) fn sidebar_extent_at_rest(&self) -> f32 {
        if self.sidebar_layout_collapsed() {
            self.sidebar_closed_extent()
        } else {
            self.sidebar_width + crate::app::consts::SIDEBAR_DIVIDER_WIDTH
        }
    }

    /// The gutter between the sidebar and the work area in this frame. Nothing is left of it beside
    /// the rail, and it goes there with the sidebar, so the work area's edge is on one spring.
    pub(crate) fn work_area_gutter_now(&self) -> f32 {
        let sidebar = self.panel_motion.sidebar.frame();
        if self.sidebar_closes_to_column() {
            GUTTER
        } else if sidebar.animating {
            let hidden = self.work_area_gutter_without_sidebar(self.sidebar_rail_width());
            hidden + (GUTTER - hidden) * sidebar.opened
        } else {
            self.work_area_frame_left_gutter(!self.sidebar_layout_collapsed())
        }
    }

    /// The same once nothing moves.
    pub(crate) fn work_area_gutter_at_rest(&self) -> f32 {
        if !self.sidebar_layout_collapsed() || self.sidebar_closes_to_column() {
            GUTTER
        } else {
            self.work_area_gutter_without_sidebar(self.sidebar_rail_width_at_rest())
        }
    }

    /// How much further left the islands come to rest than `left` of the sidebar's edge, where they
    /// are in this frame.
    pub(crate) fn work_area_edge_to_come(&self, left: f32) -> f32 {
        let sidebar = self.panel_motion.sidebar.frame();
        let rail = self.panel_motion.rail.frame();
        if !sidebar.animating && !rail.animating {
            return 0.0;
        }
        left - self.work_area_gutter_at_rest() - sidebar.remaining - rail.remaining
    }

    /// The step the work area card's top-left corner takes around the macOS lights where the rail
    /// holds them, or `None` while its edge is past them. The rail's glass reaches under the lights
    /// there as a tab (CDXC:Titlebar 2026-12-07 DECISION in app/element/work_area_frame.rs). It runs
    /// from the rail's edge to just short of the header's first button (`sidebar_toggle_leading_x`)
    /// and down the header's height, so the lights sit in its middle.
    ///
    /// While the sidebar slides the step's far edge keeps its window x, so it grows as the card
    /// comes left under the lights and shrinks as it leaves, and the green light never sits on the
    /// card.
    pub(crate) fn work_area_card_notch(&self) -> Option<crate::app::element::WorkAreaCardNotch> {
        if !self.window_lights_in_rail() {
            return None;
        }
        let sidebar = self.panel_motion.sidebar.frame().extent;
        let width = self.work_area_card_notch_full_width() - sidebar - self.work_area_gutter_now();
        // Narrower than the card's border it has nothing to step around (the header's band
        // spacer takes the border off it, render/workarea_header/band.rs).
        (width > WORK_AREA_FRAME_BORDER).then(|| crate::app::element::WorkAreaCardNotch {
            width,
            ..super::window_lights_tab(self.sidebar_rail_width(), WORK_AREA_FRAME_MARGIN)
        })
    }

    /// The step's width beside the rail alone.
    pub(crate) fn work_area_card_notch_full_width(&self) -> f32 {
        super::window_lights_tab(self.sidebar_rail_width(), WORK_AREA_FRAME_MARGIN).width
    }
}
