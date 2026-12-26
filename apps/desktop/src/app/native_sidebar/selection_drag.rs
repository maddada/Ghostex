//! Dragging one of several selected session rows: all of them go (gx-core
//! sidebar_drag/selection_drop.rs has the user's decision and the rules).

use ghostex_gx_core::SelectionStay;
use gpui::{Context, Pixels, Window};
use serde_json::{Value, json};

use super::drag::SidebarDrag;
use super::model::NativeSidebarSession;
use crate::GhostexGpuiApp;

/// The drop command of a selection. `commands` are its rows' own.
pub(super) const SELECTION_COMMAND: &str = "moveSelection";

impl GhostexGpuiApp {
    /// The selected rows in the list's order when `session` is one of several, else none.
    pub(super) fn native_sidebar_drag_selection(
        &self,
        session: &NativeSidebarSession,
    ) -> std::rc::Rc<[String]> {
        let is_selected = |session: &NativeSidebarSession| {
            let selected = session.details.get("isMultiSelected");
            selected.and_then(Value::as_bool) == Some(true)
        };
        if !is_selected(session) {
            return [].into();
        }
        let selected = self.gx_store_selected_sidebar_rows();
        match selected.len() {
            0 | 1 => [].into(),
            _ => selected.into(),
        }
    }

    /// The drop of every row of `source`'s selection at one place, each as if it were alone.
    pub(super) fn native_sidebar_selection_command(
        &self,
        source: &SidebarDrag,
        command: impl Fn(&str) -> Option<Value>,
    ) -> Option<Value> {
        let commands: Vec<Value> = source
            .selection
            .iter()
            .map(|id| {
                // A row that has no drop there is named with the ones that stay.
                command(id).unwrap_or_else(|| json!({ "type": "none", "sessionId": id }))
            })
            .collect();
        Some(json!({ "type": SELECTION_COMMAND, "commands": commands }))
    }

    /// The selection's drop with the line it draws and what it says of the rows that stay.
    pub(super) fn with_native_sidebar_selection_landing(
        &mut self,
        mut command: Value,
    ) -> Option<Value> {
        // A row whose computer is out of reach goes nowhere, as alone.
        if let Some(commands) = command["commands"].as_array_mut() {
            for command in commands {
                let id = command["sessionId"].as_str().unwrap_or_default().to_owned();
                let target = command["targetSessionId"].as_str().map(str::to_owned);
                if self.is_native_sidebar_row_out_of_reach(&id)
                    || target.is_some_and(|id| self.is_native_sidebar_row_out_of_reach(&id))
                {
                    *command = json!({ "type": "none", "sessionId": id });
                }
            }
        }
        let drop = self.gx_store_plan_sidebar_selection_drop(command["commands"].as_array()?)?;
        if let Some(place) = &drop.place {
            let (place, landing) = self.native_sidebar_place_landing(place)?;
            command["place"] = place;
            if let Some(landing) = landing {
                command["landing"] = landing;
            }
        }
        if let Some(landing) = drop.landing.as_ref().filter(|_| drop.place.is_none()) {
            command["landing"] = Self::native_sidebar_row_landing(landing, &drop.messages);
        }
        command["stays"] = json!(stays_text(&drop.stays));
        Some(command)
    }

    /// Everything the drop does, in one frame, with one notice; the selection is done with.
    pub(super) fn finish_native_sidebar_selection_drop(
        &mut self,
        command: &Value,
        cx: &mut Context<Self>,
    ) {
        let drop = command["commands"]
            .as_array()
            .and_then(|commands| self.gx_store_plan_sidebar_selection_drop(commands));
        let Some(drop) = drop else {
            return;
        };
        let row = drop.moved.first().cloned().unwrap_or_default();
        let stays = stays_text(&drop.stays);
        self.without_sidebar_undo(|app| {
            for message in drop.messages {
                app.dispatch_native_sidebar_command(message, cx);
            }
        });
        match drop.place {
            Some(place) => {
                self.gx_store_put_chats(place, drop.moved.len(), drop.undo, stays, cx);
            }
            None => {
                if let Some(says) = drop.says {
                    self.selection_undo_record(drop.undo, None, says, stays, Some(row), cx);
                }
            }
        }
        self.clear_native_sidebar_selection(cx);
    }

    /// After a drop outside the list the selection is done with, when `row` was dragged for it.
    pub(crate) fn dropped_native_sidebar_selection(&mut self, row: &str, cx: &mut Context<Self>) {
        let selected = &self.gx_store.sidebar_ui.state().selected_session_ids;
        if selected.iter().any(|selected| selected == row) {
            self.clear_native_sidebar_selection(cx);
        }
    }

    fn clear_native_sidebar_selection(&mut self, cx: &mut Context<Self>) {
        self.dispatch_native_sidebar_ui(json!({"type": "selectSession", "mode": "clear"}), cx);
    }

    /// Escape lets go of what is dragged: nothing moves.
    pub(crate) fn cancel_native_sidebar_drag(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.keystroke.key != "escape"
            || self.native_sidebar.dragging.is_none()
            || !cx.stop_active_drag(window)
        {
            return false;
        }
        self.native_sidebar.drop_command = None;
        self.native_sidebar.drop_memo = None;
        self.native_sidebar.dragging = None;
        self.native_sidebar.drag_selection = Default::default();
        self.finish_workspace_tab_drag(cx);
        cx.notify();
        true
    }
}

/// One short line of which rows stay and why, `None` when all go.
fn stays_text(stays: &[(String, SelectionStay)]) -> Option<String> {
    let (_, why) = stays.first()?;
    // One line has room for one reason; the others are counted with it.
    let one = stays.len() == 1;
    let who = match stays {
        [(title, _)] => format!("“{title}” stays"),
        [(first, _), (second, _)] => format!("“{first}” and “{second}” stay"),
        [(first, _), rest @ ..] => format!("“{first}” and {} more stay", rest.len()),
        [] => return None,
    };
    let same = stays.iter().all(|(_, other)| other == why);
    Some(match why {
        _ if !same => format!("{who}: they can't go there"),
        SelectionStay::Coordinator if one => format!("{who} with its coordinator"),
        SelectionStay::Coordinator => format!("{who} with their coordinator"),
        SelectionStay::OtherComputer if one => format!("{who}: it's on another computer"),
        SelectionStay::OtherComputer => format!("{who}: they're on another computer"),
        SelectionStay::NotHere if one => format!("{who}: it can't go there"),
        SelectionStay::NotHere => format!("{who}: they can't go there"),
    })
}

/// How far down a header the pointer is, from 0 to 1.
pub(super) fn down_in(bounds: gpui::Bounds<Pixels>, y: Pixels) -> f32 {
    (y - bounds.top()) / bounds.size.height
}
