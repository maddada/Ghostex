//! What only Ghostex Flow's lanes do with a drag (drag.rs, row_drag.rs): a lane on another lane
//! merges into it, a lane between two lanes moves there, a chat goes into the lane it is dropped on
//! or out of all lanes, and between two lanes it gets one of its own; a web page goes into a lane. A
//! chat dropped in the lane it is in moves as it does in a project. Escape puts it back.
//!
//! CDXC:Islands 2026-12-23 DECISION: User (Q18, "the final say about this UX"): "every single project becomes a lane to start then i can drag projects on top of other projects to merge their chats and make them into a lane". And (Q12) a chat in Ungrouped "has it's own lane until it's dragged into one of the lanes basically".
//!
//! CDXC:Islands 2026-12-24 DECISION: User: "things should be fluid and i can drag sessions to other lanes. for example i would 100% drag ghostex flow session to be it's own lane". The page they approved says where: "The edge of a lane counts as between, and so does the empty space under the list. Nothing in the list shifts when you start a drag, as you asked on 4 October."

use ghostex_gx_core::flow_lanes::{
    FLOW_GHOSTEX_AI_GROUP, FLOW_UNGROUPED_GROUP, FlowEdit, FlowSpaceRef, flow_lane_group_id,
    flow_lane_of_group,
};
use ghostex_gx_core::{OTHER_SPACE_ID, SessionKey};
use ghostex_i18n::{tr, tr_args};
use gpui::{Bounds, Pixels, Point, SharedString};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::state::lane_row_id;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::drag::{GROUP_GAP, SidebarDrag};

/// A lane's header being dragged.
pub(in crate::app::native_sidebar) const LANE_DRAG: &str = "flow-lane";
/// A web page's row.
pub(in crate::app::native_sidebar) const PAGE_DRAG: &str = "flow-page";
/// What `native_sidebar.drop_command` holds for a drop that changes the lanes.
const DROP: &str = "flowDrop";
/// How much of a lane's header, at its top and at its bottom, means the place beside it.
const EDGE: f32 = 0.25;

/// What of a group the pointer is on.
#[derive(Clone, Copy)]
enum Over {
    /// How far down the header, from 0 to 1.
    Header(f32),
    Chats,
    /// The space under its last row.
    Gap,
    /// The empty space under the list.
    Nothing,
}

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
    /// `chat` gets a lane of its own above (or below) the lane in `beside`; in a Space without
    /// lanes there is none.
    Own {
        chat: String,
        beside: Option<(String, bool)>,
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
        let on = match target_kind {
            "group" => {
                let down = (pointer.y - bounds.top()) / bounds.size.height;
                Some((target_id.to_string(), Over::Header(down)))
            }
            "session-group" => Some((target_id.to_string(), Over::Chats)),
            // At Home there is nothing between the groups.
            GROUP_GAP if flow_lane_of_group(target_id).is_none() => return true,
            GROUP_GAP => Some((target_id.to_string(), Over::Gap)),
            "ungroup" => {
                let last = groups.and_then(|groups| groups.last());
                let last = last.map(|last| last.group_id.clone()).unwrap_or_default();
                Some((last, Over::Nothing))
            }
            _ => group_id.map(|group| (group.to_string(), Over::Chats)),
        };
        let Some((under, over)) = on else {
            return false;
        };
        let drop = match source.kind {
            LANE_DRAG => self
                .flow_lane_drop(&source.id, &under, over)
                .filter(|drop| self.flow_drop_does_something(drop)),
            // A page is in no lane already, so only a lane takes it.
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
                let between = self.flow_edge(&under, over);
                if between.is_none() && from.is_some_and(|from| from.group_id == under) {
                    *source.hint.borrow_mut() = None;
                    return false;
                }
                let key = SessionKey::parse_sidebar_session_id(&source.id);
                let place = key.and_then(|key| self.gx_store_flow_place(&key));
                let chat = place.map(|place| place.chat.clone());
                chat.and_then(|chat| self.flow_chat_drop(chat, &under, between))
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

    /// The lanes the sidebar lists, from top to bottom.
    fn flow_lanes_drawn(&self) -> Vec<&str> {
        let groups = self.native_sidebar.listed().map(|listed| &listed.groups);
        let groups = groups.into_iter().flatten();
        groups
            .filter_map(|group| flow_lane_of_group(&group.group_id))
            .collect()
    }

    /// The place between two lanes the pointer is at, by the lane beside it and whether that is the
    /// one above. The inner `None` is a Space without lanes; `None` is no such place.
    fn flow_edge(&self, under: &str, over: Over) -> Option<Option<(String, bool)>> {
        if matches!(over, Over::Nothing) {
            let last = self.flow_lanes_drawn().last().map(|lane| lane.to_string());
            // There are no lanes at Home, so what is dropped there is in none.
            let is_home = self.gx_store_flow_scope().is_home();
            return (!is_home).then(|| last.map(|last| (last, true)));
        }
        let lane = flow_lane_of_group(under)?;
        let down = match over {
            Over::Gap => return Some(Some((lane.to_string(), true))),
            Over::Header(down) => down,
            _ => return None,
        };
        let mut groups = self.native_sidebar.listed()?.groups.iter();
        let folded = groups.any(|group| group.group_id == under && group.collapsed);
        if down < EDGE {
            return Some(Some((lane.to_string(), false)));
        }
        (folded && down > 1.0 - EDGE).then(|| Some((lane.to_string(), true)))
    }

    /// Whether `lane`, which is drawn, stands beside `target` on that side already.
    fn flow_lane_is_beside(&self, lane: &str, target: &str, below: bool) -> bool {
        let lanes = self.flow_lanes_drawn();
        let at = |lane: &str| lanes.iter().position(|known| *known == lane);
        let Some((from, to)) = at(lane).zip(at(target)) else {
            return false;
        };
        from == to
            || match below {
                true => to + 1 == from,
                false => from + 1 == to,
            }
    }

    /// What dropping a chat on the group `under` does, or `between` lanes.
    fn flow_chat_drop(
        &self,
        chat: String,
        under: &str,
        between: Option<Option<(String, bool)>>,
    ) -> Option<FlowDrop> {
        let list = self.gx_store_flow_list()?;
        // Ghostex AI is always at Home, and nothing else goes with it.
        if under == FLOW_GHOSTEX_AI_GROUP || list.ghostex_ai.iter().any(|known| known.id == chat) {
            return None;
        }
        if let Some(beside) = between {
            let own = list.lanes().find(|lane| lane.is_own_of(&chat));
            let stays = own
                .zip(beside.as_ref())
                .is_some_and(|(own, (target, below))| {
                    self.flow_lane_is_beside(&own.id, target, *below)
                });
            return (!stays).then_some(FlowDrop::Own { chat, beside });
        }
        let chats = list.chats();
        let (now, _) = chats.iter().find(|(_, known)| known.id == chat)?;
        match flow_lane_of_group(under) {
            Some(lane) if now.is_some_and(|now| now.id == lane) => None,
            Some(lane) => Some(FlowDrop::Put {
                chat,
                lane: lane.to_string(),
            }),
            None => now.is_some().then_some(FlowDrop::TakeOut { chat }),
        }
    }

    /// What dropping `lane` on the group `under` does.
    fn flow_lane_drop(&self, lane: &str, under: &str, over: Over) -> Option<FlowDrop> {
        let list = self.gx_store_flow_list()?;
        let dragged = list.lane(lane)?;
        // A lane that is one chat is dropped like that chat.
        if let Some(chat) = dragged.coordinator.as_ref().filter(|_| dragged.own) {
            return self.flow_chat_drop(chat.id.clone(), under, self.flow_edge(under, over));
        }
        let place = |target: &str, below: bool| {
            (!self.flow_lane_is_beside(lane, target, below)).then(|| FlowDrop::Place {
                lane: lane.to_string(),
                target: target.to_string(),
                below,
            })
        };
        if let Some(between) = self.flow_edge(under, over) {
            let (target, below) = between?;
            return place(&target, below);
        }
        // What Home has stands over the lanes.
        let Some(target) = flow_lane_of_group(under) else {
            return place(self.flow_lanes_drawn().first()?, false);
        };
        // A lane is no project, so it can't become part of one chat.
        let takes = target != lane && list.lane(target).is_some_and(|into| !into.own);
        takes.then(|| FlowDrop::Merge {
            lane: lane.to_string(),
            into: target.to_string(),
        })
    }

    /// The drop with what the sidebar draws for it: the line of a project's place, or the header it
    /// goes into lit up.
    fn flow_drop_command(&self, drop: &FlowDrop) -> Value {
        let mut command = json!({ "type": DROP, "drop": drop });
        let into = match drop {
            // There is no lane yet to draw a line beside; the words under the row say it.
            FlowDrop::Own { beside: None, .. } => return command,
            FlowDrop::Place { target, below, .. }
            | FlowDrop::Own {
                beside: Some((target, below)),
                ..
            } => {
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
        command["place"] = json!({ "groupId": into });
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
            FlowDrop::Own { chat, .. } => {
                // One that has its own lane already only moves with it.
                let has_own = list.lanes().any(|lane| lane.is_own_of(chat));
                return (!has_own).then(|| tr("Its own lane").into());
            }
            FlowDrop::TakeOut { .. } => {
                tr_args("Move to {lane}", &[("lane", tr("No project"))]).into()
            }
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
            Ok(FlowDrop::Own { chat, beside }) => {
                let beside = beside.as_ref();
                self.give_flow_chat_own_lane(
                    &chat,
                    beside.map(|(lane, below)| (lane.as_str(), *below)),
                    true,
                    cx,
                );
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
