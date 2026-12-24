//! A chat held over a Space's tile opens that Space, so it can be dropped on a project or a lane
//! there.
//!
//! CDXC:Spaces 2026-12-24 DECISION: The pages the user approved with Home and a chat's own lane: "Hold it over an icon until that Space opens, then drop it". A project or a lane needs no holding: dropped on the icon it moves to that Space.

use std::time::Duration;

use gpui::Context;

use super::drag::SidebarDrag;
use crate::GhostexGpuiApp;

/// Long enough to cross the row on the way somewhere else without opening every Space.
const HOLD: Duration = Duration::from_millis(500);

/// The tile a chat is held over.
pub(crate) struct SpaceHold {
    space: String,
    _opens: gpui::Task<()>,
}

impl GhostexGpuiApp {
    /// A chat is dragged while the pointer is `inside` the tile of `space`, or not.
    pub(super) fn hold_over_space(
        &mut self,
        source: &SidebarDrag,
        space: &str,
        inside: bool,
        cx: &mut Context<Self>,
    ) {
        let held = self.native_sidebar.space_hold.as_ref();
        let is_held = held.is_some_and(|held| held.space == space);
        if is_held == inside {
            return;
        }
        if !inside {
            self.native_sidebar.space_hold = None;
            cx.notify();
            return;
        }
        if !self.opens_held_space(source) {
            return;
        }
        let opens = cx.spawn(async move |app, cx| {
            cx.background_executor().timer(HOLD).await;
            let _ = app.update(cx, |app, cx| {
                let held = app.native_sidebar.space_hold.as_ref();
                let space = held.map(|held| held.space.clone());
                if let Some(space) = space.filter(|_| cx.has_active_drag()) {
                    app.select_native_space(&space, cx);
                    cx.notify();
                }
            });
        });
        self.native_sidebar.space_hold = Some(SpaceHold {
            space: space.to_string(),
            _opens: opens,
        });
        cx.notify();
    }

    /// Whether `source` is a chat, or the lane that is just one.
    fn opens_held_space(&self, source: &SidebarDrag) -> bool {
        #[cfg(not(ghostex_web))]
        if source.kind == super::flow::LANE_DRAG {
            return self.gx_store_flow_lane_is_own(&source.id);
        }
        source.kind == "session" && !source.panes_only
    }

    /// Whether the tile of `space` lights up because a chat is held over it.
    pub(super) fn is_held_over_space(&self, space: &str) -> bool {
        let held = self.native_sidebar.space_hold.as_ref();
        held.is_some_and(|held| held.space == space)
    }
}
