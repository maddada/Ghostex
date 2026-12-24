//! Which chat is Flow's own. Each computer has its own one, saved in the document so that every
//! client, and the other computers, know it without asking.

use std::cmp::Reverse;
use std::sync::Arc;

use ghostex_gx_protocol::{LifecycleState, PresentationSession};
use serde_json::json;

use crate::keys::{MachineId, SessionKey};
use crate::presentation_store::PresentationStore;
use crate::sidebar_view::rows::{session_row, RowContext};
use crate::sidebar_view::tags::TagCatalog;
use crate::sidebar_view::{FoldedStatus, SidebarInputs};
use crate::unified_sidebar::{came_back_ms, unified_status};

use super::super::document::FlowDocument;
use super::super::keys::{flow_chat_ref, key, FLOW_CHAT, FLOW_UNGROUPED};
use super::super::list::{FlowChat, FlowList};
use super::super::sidebar::status_of;

impl FlowDocument {
    /// The chat with Flow on the computer `server_id`, by [`super::super::flow_chat_ref`].
    pub fn flow_chat(&self, server_id: &str) -> Option<&str> {
        self.text(FLOW_CHAT, server_id)
    }

    /// Each computer's chat with Flow, by its server id.
    pub fn flow_chats(&self) -> impl Iterator<Item = (&str, &str)> {
        self.of_kind(FLOW_CHAT)
            .filter_map(|(server_id, chat)| Some((server_id, chat.as_str()?)))
    }

    /// Whether `chat` is the chat with Flow on any computer.
    pub fn is_flow_chat(&self, chat: &str) -> bool {
        self.flow_chats().any(|(_, known)| known == chat)
    }

    pub fn set_flow_chat(&mut self, server_id: &str, chat: Option<&str>) {
        self.set(&key(FLOW_CHAT, server_id), chat.map(|chat| json!(chat)));
    }
}

impl FlowList {
    /// This computer's chats with Flow, the current one first. They are in no lane and in no list
    /// of chats ([`FlowList::chats`]): the sidebar has a row for them.
    pub fn flow_chats(&self) -> impl Iterator<Item = &FlowChat> {
        self.flow.iter().chain(&self.flow_earlier)
    }

    /// Whether `chat` is one of them.
    pub fn is_flow_chat(&self, chat: &str) -> bool {
        self.flow_chats().any(|known| known.id == chat)
    }

    /// What the row for them shows: how the current one is doing.
    pub fn flow_status(&self) -> FoldedStatus {
        status_of(self.flow.iter())
    }

    /// Fills them in. Ghostex Classic's lists, which the rest of this list is made of, leave them
    /// out ([`PresentationSession::is_flow_chat`]).
    pub(in super::super) fn add_flow_chats(
        &mut self,
        store: &PresentationStore,
        inputs: &SidebarInputs,
        document: &FlowDocument,
    ) {
        let Some(loaded) = store.loaded(&MachineId::Local) else {
            return;
        };
        let is_one = |session: &&PresentationSession| {
            let live = matches!(
                session.lifecycle_state,
                LifecycleState::Running | LifecycleState::Sleeping
            );
            session.is_flow_chat && live
        };
        let catalog = TagCatalog::default();
        let side_chat_needs = Default::default();
        let context = RowContext {
            catalog: &catalog,
            debugging_mode: inputs.settings.debugging_mode,
            always_show_state_tooltip: false,
            session_notes: inputs.settings.session_notes_enabled,
            session_tags: false,
            show_coordinator_links: false,
            side_chat_needs: &side_chat_needs,
            store,
        };
        let mut chats: Vec<FlowChat> = loaded
            .server_sessions()
            .filter(is_one)
            .filter_map(|known| {
                let key = SessionKey::local(known.project_id.as_str(), known.session_id.as_str());
                let session = store.session(&key)?;
                let id = flow_chat_ref(&loaded.server_id, &known.project_id, &known.session_id);
                let row = session_row(key, &session, None, None, &context);
                Some(FlowChat {
                    id,
                    title: row.display_title.clone(),
                    home: FLOW_UNGROUPED.to_string(),
                    status: unified_status(&row),
                    last_used_ms: came_back_ms(&row),
                    row: Some(Arc::new(row)),
                    ..FlowChat::default()
                })
            })
            .collect();
        chats.sort_by_key(|chat| Reverse(chat.last_used_ms));
        let current = document.flow_chat(&loaded.server_id);
        let current = chats
            .iter()
            .position(|chat| Some(chat.id.as_str()) == current);
        self.flow = current.map(|at| chats.remove(at));
        self.flow_earlier = chats;
    }
}
