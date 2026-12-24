//! Dragging in the list. A lane on another lane merges into it, a lane between two lanes moves
//! there, a chat goes into the lane it is dropped on or out to Ungrouped, a web page into a lane.
//! Escape puts it back.
//!
//! CDXC:Islands 2026-12-23 DECISION: User (Q18, "the final say about this UX"): "every single project becomes a lane to start then i can drag projects on top of other projects to merge their chats and make them into a lane". And (Q12) a chat in Ungrouped "has it's own lane until it's dragged into one of the lanes basically".

use std::ops::Range;

use ghostex_gx_core::OTHER_SPACE_ID;
use ghostex_gx_core::flow_lanes::{FlowEdit, FlowFold, FlowLaneRow, FlowRow, FlowSpaceRef};
use ghostex_i18n::{tr, tr_args};
use gpui::{Bounds, DragMoveEvent, Pixels, Point, SharedString};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::state::{FlowView, lane_row_id};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::drag::SidebarDrag;

/// A lane's row being dragged.
pub(in crate::app::native_sidebar) const LANE_DRAG: &str = "flow-lane";
/// A web page's.
pub(in crate::app::native_sidebar) const PAGE_DRAG: &str = "flow-page";
/// What `native_sidebar.drop_command` holds for this list.
const DROP: &str = "flowDrop";
/// How much of a lane's row, at its top and at its bottom, means the place beside it.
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

/// A row on screen, with the gap under it.
pub(crate) struct LaidRow {
    pub(super) index: usize,
    pub(super) top: Pixels,
    pub(super) bottom: Pixels,
}

/// The rows that light up for a drop, and where its line goes.
#[derive(Default)]
pub(super) struct DropMarks {
    pub(super) lit: Option<Range<usize>>,
    /// Above this row; the end of the list for one past the last.
    pub(super) line: Option<usize>,
}

impl FlowView {
    fn lanes(&self) -> impl Iterator<Item = (usize, &FlowLaneRow)> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| match row {
                FlowRow::Lane(lane) => Some((index, lane)),
                _ => None,
            })
    }

    fn lane(&self, id: &str) -> Option<(usize, &FlowLaneRow)> {
        self.lanes().find(|(_, lane)| lane.id == id)
    }

    /// A lane's row and its chats, or Ungrouped and all of it.
    fn part_at(&self, index: usize) -> Range<usize> {
        let starts = |row: &FlowRow| match row {
            FlowRow::Lane(_) | FlowRow::Nothing => true,
            FlowRow::Heading(heading) => heading.fold == FlowFold::Ungrouped,
            _ => false,
        };
        let rows = &self.rows;
        let start = (0..=index).rev().find(|at| starts(&rows[*at]));
        let start = start.unwrap_or(index);
        let end = (start + 1..rows.len()).find(|at| starts(&rows[*at]));
        start..end.unwrap_or(rows.len())
    }

    pub(super) fn drop_marks(&self, drop: Option<&FlowDrop>) -> DropMarks {
        let Some(drop) = drop else {
            return DropMarks::default();
        };
        let part = |lane: &str| Some(self.part_at(self.lane(lane)?.0));
        match drop {
            FlowDrop::Place { target, below, .. } => DropMarks {
                lit: None,
                line: part(target).map(|part| if *below { part.end } else { part.start }),
            },
            FlowDrop::Merge { into: lane, .. }
            | FlowDrop::Put { lane, .. }
            | FlowDrop::PutPage { lane, .. } => DropMarks {
                lit: part(lane),
                line: None,
            },
            FlowDrop::TakeOut { .. } => DropMarks {
                lit: self
                    .rows
                    .iter()
                    .position(|row| {
                        matches!(row, FlowRow::Heading(heading) if heading.fold == FlowFold::Ungrouped)
                    })
                    .map(|index| self.part_at(index)),
                line: None,
            },
        }
    }

    /// What dropping lane `source` on row `index` does; `part` is how far down the row the pointer
    /// is, from 0 to 1.
    fn lane_drop(&self, source: &str, index: usize, part: f32) -> Option<FlowDrop> {
        let place = |target: &str, below: bool| {
            let order: Vec<&str> = self.lanes().map(|(_, lane)| lane.id.as_str()).collect();
            let from = order.iter().position(|lane| *lane == source)?;
            let to = order.iter().position(|lane| *lane == target)?;
            let stays = if below {
                to + 1 == from
            } else {
                from + 1 == to
            };
            (from != to && !stays).then(|| FlowDrop::Place {
                lane: source.to_string(),
                target: target.to_string(),
                below,
            })
        };
        let own = self.part_at(index);
        match &self.rows[own.start] {
            FlowRow::Lane(target) if target.id == source => None,
            FlowRow::Lane(target) => {
                let last = index + 1 == own.end;
                if index == own.start && part < EDGE {
                    place(&target.id, false)
                } else if last && part > 1.0 - EDGE {
                    place(&target.id, true)
                } else {
                    Some(FlowDrop::Merge {
                        lane: source.to_string(),
                        into: target.id.clone(),
                    })
                }
            }
            _ => {
                let (_, last) = self.lanes().last()?;
                place(&last.id, true)
            }
        }
    }

    fn chat_drop(&self, source_row: &str, index: usize) -> Option<FlowDrop> {
        let (chat, lane) = self.rows.iter().find_map(|row| match row {
            FlowRow::Chat(chat) if chat.chat.row.sidebar_session_id == source_row => {
                Some((chat.chat.id.clone(), chat.lane.as_deref()))
            }
            _ => None,
        })?;
        match &self.rows[self.part_at(index).start] {
            FlowRow::Lane(target) => (lane != Some(target.id.as_str())).then(|| FlowDrop::Put {
                chat,
                lane: target.id.clone(),
            }),
            FlowRow::Heading(_) => lane.is_some().then_some(FlowDrop::TakeOut { chat }),
            _ => None,
        }
    }

    /// A page is in Ungrouped already, so only a lane takes it.
    fn page_drop(&self, page: &str, index: usize) -> Option<FlowDrop> {
        match &self.rows[self.part_at(index).start] {
            FlowRow::Lane(target) => Some(FlowDrop::PutPage {
                page: page.to_string(),
                lane: target.id.clone(),
            }),
            _ => None,
        }
    }

    fn hint(&self, drop: &FlowDrop) -> Option<SharedString> {
        let name = |lane: &str| Some(self.lane(lane)?.1.name.clone());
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
}

impl GhostexGpuiApp {
    pub(super) fn flow_drop(&self) -> Option<FlowDrop> {
        let command = self.native_sidebar.drop_command.as_ref()?;
        (command["type"] == DROP)
            .then(|| serde_json::from_value(command["drop"].clone()).ok())
            .flatten()
    }

    /// The pointer moved with something from the sidebar. `event.bounds` is the list.
    pub(super) fn move_flow_drag(
        &mut self,
        event: &DragMoveEvent<SidebarDrag>,
        cx: &mut gpui::Context<Self>,
    ) {
        let source = event.drag(cx).clone();
        if self.native_sidebar.flow.escape.is_none() {
            self.escape_cancels_flow_drag(cx);
        }
        self.aim_flow_drag(&source, event.event.position, event.bounds, cx);
    }

    pub(super) fn aim_flow_drag(
        &mut self,
        source: &SidebarDrag,
        pointer: Point<Pixels>,
        list: Bounds<Pixels>,
        cx: &mut gpui::Context<Self>,
    ) {
        let inside =
            list.contains(&pointer) && self.native_sidebar.scroll.bounds().contains(&pointer);
        let drop = inside.then(|| self.flow_drop_at(source, pointer)).flatten();
        let view = self.native_sidebar.flow.view.as_ref();
        let hint = view.zip(drop.as_ref());
        *source.hint.borrow_mut() = hint.and_then(|(view, drop)| view.hint(drop));
        let command = drop.map(|drop| json!({ "type": DROP, "drop": drop }));
        let known = &mut self.native_sidebar.drop_command;
        // Over a Space's tile its own drop stands.
        if !inside && known.as_ref().is_some_and(|known| known["type"] != DROP) {
            return;
        }
        if *known != command {
            *known = command;
            self.notify_native_sidebar(cx);
        }
    }

    fn flow_drop_at(&self, source: &SidebarDrag, pointer: Point<Pixels>) -> Option<FlowDrop> {
        let flow = &self.native_sidebar.flow;
        let view = flow.view.as_ref()?;
        let laid = flow.laid.borrow();
        let row = laid
            .iter()
            .find(|row| row.top <= pointer.y && pointer.y < row.bottom)
            .filter(|row| row.index < view.rows.len())?;
        match source.kind {
            LANE_DRAG => {
                let drop = view.lane_drop(
                    &source.id,
                    row.index,
                    (pointer.y - row.top) / (row.bottom - row.top),
                )?;
                self.flow_drop_does_something(&drop).then_some(drop)
            }
            "session" => view.chat_drop(&source.id, row.index),
            PAGE_DRAG => view.page_drop(&source.id, row.index),
            _ => None,
        }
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
