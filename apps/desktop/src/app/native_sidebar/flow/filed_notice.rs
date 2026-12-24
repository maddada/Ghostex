//! Flow put a chat in a lane by itself: one quiet notice beside that lane, with Undo. What it
//! files within a minute is one notice, and its Undo takes all of it back.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! Cmd+Z leaves this one alone, unlike the notice after something the user did (undo.rs): they didn't do it, so the key would undo something they may not have seen.

use std::rc::Rc;

use ghostex_gx_core::flow_lanes::FlowFiled;
use serde_json::json;

use super::state::lane_row_id;
use crate::GhostexGpuiApp;
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast,
};

const TOAST_ID: &str = "flow-filed";
/// Longer than the user's own Undo: nobody was waiting for this one.
const SHOWN_MS: u64 = 10_000;

impl GhostexGpuiApp {
    /// `filed` has everything of the last minute that still stands, the last one first.
    pub(crate) fn show_flow_filed(&mut self, filed: Vec<FlowFiled>, cx: &mut gpui::Context<Self>) {
        let (Some(list), Some(last)) = (self.gx_store_flow_list(), filed.first()) else {
            return;
        };
        let Some(lane) = list.lane(&last.lane) else {
            return;
        };
        let one_lane = filed.iter().all(|other| other.lane == last.lane);
        let to = match one_lane {
            true => crate::app::screenshot_mode::masked_string(&lane.name),
            false => "lanes".to_string(),
        };
        let title = match filed.len() {
            1 => format!("Flow put a chat in {to}"),
            chats => format!("Flow put {chats} chats in {to}"),
        };
        let chats = list.chats();
        let known = chats.iter().find(|(_, chat)| chat.id == last.chat);
        let description = known
            .filter(|_| filed.len() == 1)
            .map(|(_, chat)| crate::app::screenshot_mode::masked_string(&chat.title));
        self.app_toast_rows
            .insert(TOAST_ID.to_string(), lane_row_id(&lane.id));
        let undo: Vec<String> = filed.iter().map(|filed| filed.edit.clone()).collect();
        let app = cx.weak_entity();
        let run: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx: &mut gpui::App| {
            let _ = app.update(cx, |app, cx| {
                app.gx_store_undo_flow_changes(undo.clone(), cx);
                app.remove_gpui_app_toast(TOAST_ID, cx);
            });
        });
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: TOAST_ID.to_string(),
                level: GpuiAppToastLevel::Info,
                title,
                description,
                copy_text: None,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                    chat: gpui::WeakEntity::new_invalid(),
                    command: json!({ "flowFiled": last.edit }),
                    label: None,
                    run: Some(run),
                }))),
                loading: false,
                persistent: false,
                duration_ms: SHOWN_MS,
                epoch: 0,
            },
            cx,
        );
    }
}
