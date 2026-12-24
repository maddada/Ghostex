//! What only Ghostex Flow's lanes do with a drag (drag.rs, row_drag.rs): a lane on another lane
//! merges into it, a lane between two lanes moves there, a chat goes into the lane it is dropped on
//! or out to Ungrouped, a web page into a lane. A chat dropped in its own lane moves as it does in
//! a project. Escape puts it back.
//!
//! CDXC:Islands 2026-12-23 DECISION: User (Q18, "the final say about this UX"): "every single project becomes a lane to start then i can drag projects on top of other projects to merge their chats and make them into a lane". And (Q12) a chat in Ungrouped "has it's own lane until it's dragged into one of the lanes basically".

use ghostex_gx_core::flow_lanes::{
    FLOW_UNGROUPED_GROUP, FlowEdit, FlowSpaceRef, flow_lane_group_id, flow_lane_of_group,
};
use ghostex_gx_core::{OTHER_SPACE_ID, SessionKey};
use ghostex_i18n::{tr, tr_args};
use gpui::{Bounds, Pixels, Point, SharedString};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::state::lane_row_id;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::drag::SidebarDrag;

/// A lane's header being dragged.
pub(in crate::app::native_sidebar) const LANE_DRAG: &str = "flow-lane";
/// A web page's row.
pub(in crate::app::native_sidebar) const PAGE_DRAG: &str = "flow-page";
/// What `native_sidebar.drop_command` holds for a drop that changes the lanes.
const DROP: &str = "flowDrop";
/// How much of a lane's header, at its top and at its bottom, means the place beside it.
const EDGE: f32 = 0.25;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum FlowDrop {
    /// `lane` goes above `target`, or under it and its chats.
    Place {
        lane: String,
        target: String,
        below: bool,
    },
    Merge {
        lane: String,
        into: String,
    },
    Put {
        chat: String,
        lane: String,
    },
    TakeOut {
        chat: String,
    },
    PutPage {
        page: String,
        lane: String,
    },
}

impl GhostexGpuiApp {
    /// Something from the sidebar is over a row or a header of the lanes. Returns whether that is
    /// for the lanes to answer; a chat in its own lane is dropped like one in its project.
    pub(in crate::app::native_sidebar) fn aim_flow_drop(
        &mut self,
        source: &SidebarDrag,
        pointer: Point<Pixels>,
        bounds: Bounds<Pixels>,
        target_kind: &str,
        target_id: &str,
        group_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if self.native_sidebar.flow.escape.is_none() {
            self.escape_cancels_flow_drag(cx);
        }
        let groups = self.native_sidebar.listed().map(|listed| &listed.groups);
        let under = match target_kind {
            "group" | "session-group" => Some(target_id.to_string()),
            // The empty space under the list.
            "ungroup" => groups.and_then(|groups| Some(groups.last()?.group_id.clone())),
            _ => group_id.map(str::to_string),
        };
        let Some(under) = under else {
            return false;
        };
        let on_header = target_kind == "group";
        let down = (pointer.y - bounds.top()) / bounds.size.height;
        let drop = match source.kind {
            LANE_DRAG => self
                .flow_lane_drop(&source.id, &under, on_header.then_some(down))
                .filter(|drop| self.flow_drop_does_something(drop)),
            // A page is in Ungrouped already, so only a lane takes it.
            PAGE_DRAG => flow_lane_of_group(&under).map(|lane| FlowDrop::PutPage {
                page: source.id.clone(),
                lane: lane.to_string(),
            }),
            "session" => {
                let from = groups.and_then(|groups| {
                    let mut groups = groups.iter();
                    groups.find(|group| {
                        let mut rows = group.sessions.iter();
                        rows.any(|row| row.session_id == source.id)
                    })
                });
                if from.is_none_or(|from| from.group_id == under) {
                    *source.hint.borrow_mut() = None;
                    return false;
                }
                let key = SessionKey::parse_sidebar_session_id(&source.id);
                let place = key.and_then(|key| self.gx_store_flow_place(&key));
                place.map(|place| match flow_lane_of_group(&under) {
                    Some(lane) => FlowDrop::Put {
                        chat: place.chat.clone(),
                        lane: lane.to_string(),
                    },
                    None => FlowDrop::TakeOut {
                        chat: place.chat.clone(),
                    },
                })
            }
            _ => return false,
        };
        *source.hint.borrow_mut() = drop.as_ref().and_then(|drop| self.flow_drop_hint(drop));
        let command = drop.map(|drop| self.flow_drop_command(&drop));
        if self.native_sidebar.drop_command != command {
            self.native_sidebar.drop_command = command;
            self.notify_native_sidebar(cx);
        }
        true
    }

    /// What dropping `lane` on the group `under` does. `down` is how far down its header the pointer
    /// is, from 0 to 1, and `None` over what is under that.
    fn flow_lane_drop(&self, lane: &str, under: &str, down: Option<f32>) -> Option<FlowDrop> {
        let groups = &self.native_sidebar.listed()?.groups;
        let lanes = groups.iter();
        let lanes: Vec<&str> = lanes
            .filter_map(|group| flow_lane_of_group(&group.group_id))
            .collect();
        let place = |target: &str, below: bool| {
            let from = lanes.iter().position(|known| *known == lane)?;
            let to = lanes.iter().position(|known| *known == target)?;
            let stays = match below {
                true => to + 1 == from,
                false => from + 1 == to,
            };
            (from != to && !stays).then(|| FlowDrop::Place {
                lane: lane.to_string(),
                target: target.to_string(),
                below,
            })
        };
        // Below the lanes comes Ungrouped, whatever of it the pointer is on.
        let Some(target) = flow_lane_of_group(under) else {
            return place(lanes.last()?, true);
        };
        if target == lane {
            return None;
        }
        let mut groups = groups.iter();
        let folded = groups.any(|group| group.group_id == under && group.collapsed);
        match down {
            Some(down) if down < EDGE => place(target, false),
            Some(down) if folded && down > 1.0 - EDGE => place(target, true),
            _ => Some(FlowDrop::Merge {
                lane: lane.to_string(),
                into: target.to_string(),
            }),
        }
    }

    /// The drop with what the sidebar draws for it: the line of a project's place, or the header it
    /// goes into lit up.
    fn flow_drop_command(&self, drop: &FlowDrop) -> Value {
        let mut command = json!({ "type": DROP, "drop": drop });
        let into = match drop {
            FlowDrop::Place { target, below, .. } => {
                let target = flow_lane_group_id(target);
                let groups = self.native_sidebar.listed().map(|listed| &listed.groups);
                let ids = groups.into_iter().flatten().map(|group| &group.group_id);
                let ids: Vec<&String> = ids.collect();
                let at = ids.iter().position(|id| **id == target).unwrap_or(0);
                let at = at + usize::from(*below);
                let row = |id: Option<&&String>| id.map(|id| json!({ "kind": "group", "id": id }));
                command["landing"] = json!({
                    "after": row(at.checked_sub(1).and_then(|above| ids.get(above))),
                    "before": row(ids.get(at)),
                });
                return command;
            }
            FlowDrop::Merge { into: lane, .. }
            | FlowDrop::Put { lane, .. }
            | FlowDrop::PutPage { lane, .. } => flow_lane_group_id(lane),
            FlowDrop::TakeOut { .. } => FLOW_UNGROUPED_GROUP.to_string(),
        };
        command["toProject"] = json!({ "groupId": into });
        command
    }

    fn flow_drop_hint(&self, drop: &FlowDrop) -> Option<SharedString> {
        let list = self.gx_store_flow_list()?;
        let name = |lane: &str| Some(list.lane(lane)?.name.clone());
        Some(match drop {
            FlowDrop::Place { .. } => return None,
            FlowDrop::Merge { into, .. } => {
                tr_args("Merge into {lane}", &[("lane", &name(into)?)]).into()
            }
            FlowDrop::Put { lane, .. } | FlowDrop::PutPage { lane, .. } => {
                tr_args("Move to {lane}", &[("lane", &name(lane)?)]).into()
            }
            FlowDrop::TakeOut { .. } => tr("Move to Ungrouped").into(),
        })
    }

    /// A place among the lanes of another Space is none: that would move the lane there unasked.
    fn flow_drop_does_something(&self, drop: &FlowDrop) -> bool {
        let FlowDrop::Place { lane, target, .. } = drop else {
            return true;
        };
        self.gx_store_flow_list().is_some_and(|list| {
            list.spaces.iter().any(|space| {
                let has = |id: &str| space.lanes.iter().any(|known| known.id == id);
                has(lane) && has(target)
            })
        })
    }

    fn escape_cancels_flow_drag(&mut self, cx: &mut gpui::Context<Self>) {
        let app = cx.weak_entity();
        self.native_sidebar.flow.escape =
            Some(cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key != "escape" || !cx.has_active_drag() {
                    return;
                }
                cx.stop_propagation();
                cx.stop_active_drag(window);
                let _ = app.update(cx, |app, cx| {
                    app.native_sidebar.drop_command = None;
                    app.native_sidebar.dragging = None;
                    app.native_sidebar.flow.escape = None;
                    app.finish_workspace_tab_drag(cx);
                    cx.notify();
                });
            }));
    }

    /// A lane over a Space's tile.
    pub(in crate::app::native_sidebar) fn aim_flow_lane_at_space(
        &mut self,
        source: &SidebarDrag,
        space_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let spaces = self.gx_store_flow_spaces();
        let tile = spaces.iter().map(|tile| &tile.space);
        let tile = tile.into_iter().find(|space| space.id == space_id);
        // Before two computers have synced, one Space has an id on each.
        let there = self
            .gx_store_flow_space_of(&source.id)
            .is_none_or(|space| match tile {
                Some(tile) => {
                    space.id == tile.id || space.name.trim().eq_ignore_ascii_case(tile.name.trim())
                }
                None => space_id != OTHER_SPACE_ID || space.id.is_empty(),
            });
        let command = (!there).then(|| {
            json!({
                "type": "moveToSpace",
                "spaceId": space_id,
                "changesSpace": true,
                "flowLane": source.id,
            })
        });
        *source.hint.borrow_mut() = None;
        if self.native_sidebar.drop_command != command {
            self.native_sidebar.drop_command = command;
            self.notify_native_sidebar(cx);
        }
    }

    /// Does what the drag shows. Returns whether the drop was this list's.
    pub(in crate::app::native_sidebar) fn finish_flow_drop(
        &mut self,
        command: &Value,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if let Some(lane) = command["flowLane"].as_str() {
            let space = command["spaceId"].as_str().unwrap_or_default();
            self.move_flow_lane_to_space(lane, space, cx);
            return true;
        }
        if command["type"] != DROP {
            return false;
        }
        let Some(list) = self.gx_store_flow_list() else {
            return true;
        };
        let (edit, beside) = match serde_json::from_value(command["drop"].clone()) {
            Ok(FlowDrop::Place {
                lane,
                target,
                below,
            }) => (list.place_lane(&lane, &target, below), lane_row_id(&lane)),
            Ok(FlowDrop::Merge { lane, into }) => {
                let beside = lane_row_id(&into);
                (Some(FlowEdit::Merge { lane, into }), beside)
            }
            Ok(FlowDrop::Put { chat, lane }) => {
                self.move_flow_chat(&chat, Some(&lane), cx);
                return true;
            }
            Ok(FlowDrop::TakeOut { chat }) => {
                self.move_flow_chat(&chat, None, cx);
                return true;
            }
            Ok(FlowDrop::PutPage { page, lane }) => {
                self.move_flow_page(&page, &lane, cx);
                return true;
            }
            Err(_) => return true,
        };
        if let Some(edit) = edit {
            self.gx_store_edit_flow_lanes_with_undo(vec![edit], Some(beside), cx);
        }
        true
    }

    pub(super) fn move_flow_lane_to_space(
        &mut self,
        lane: &str,
        space_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let spaces = self.gx_store_flow_spaces();
        let space = spaces.into_iter().map(|tile| tile.space);
        let space = space.into_iter().find(|space| space.id == space_id);
        if space.is_none() && space_id != OTHER_SPACE_ID {
            return;
        }
        let edit = FlowEdit::Space {
            lane: lane.to_string(),
            space: space.unwrap_or_else(FlowSpaceRef::default),
        };
        self.gx_store_edit_flow_lanes_with_undo(vec![edit], Some(lane_row_id(lane)), cx);
    }
}
