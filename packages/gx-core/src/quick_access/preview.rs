//! The preview at the right of the search: the messages of the chat the selected row names.
//!
//! CDXC:QuickAccess 2026-12-25 DECISION:
//! User: "i want hitting space to show preview on the right for conversations messages or conversation title match (if conversation title matches then we can Show the bottom of that chat basically". A message row shows that message in its chat, a chat row the end of the chat; it stays on and follows the selection until Space or a new search.

use serde_json::{json, Value};

use super::controller::{QuickAccessContext, QuickAccessController, QuickAccessEffect};
use super::names::{machine_of, parse_history_id};
use super::search::for_machine;
use super::search_rows::{FoundChat, FOUND};
use super::text::time_since;
use super::wire::{QuickAccessPreview, QuickAccessPreviewMessage};
use crate::keys::SessionKey;

/// Answers kept, so moving back up the list asks nothing again.
const KEPT: usize = 24;

/// The chat and message a row's preview shows.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    session: SessionKey,
    message_id: String,
    /// The typed words to mark, for a message only.
    query: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PreviewState {
    pub(crate) on: bool,
    answers: Vec<(Target, Value)>,
    running: Option<(String, Target)>,
    /// What is on screen; it stays until the next one is read.
    shown: Option<QuickAccessPreview>,
}

impl QuickAccessController {
    /// The part of a row's key that names a chat (`open:…`, `closed:…`) and the message it was
    /// found by.
    pub(crate) fn chat_of_row(key: &str) -> Option<(&str, &str)> {
        let key = key.strip_prefix(FOUND).unwrap_or(key);
        let (message_id, chat) = match key.strip_prefix("msg:") {
            Some(rest) => rest.split_once('\u{1f}')?,
            None => ("", key),
        };
        (chat.starts_with("open:") || chat.starts_with("closed:")).then_some((message_id, chat))
    }

    fn preview_target(&self) -> Option<Target> {
        self.preview_of_row(&self.selected_key)
    }

    fn preview_of_row(&self, key: &str) -> Option<Target> {
        let (message_id, chat) = Self::chat_of_row(key)?;
        let session = match chat.split_once(':')? {
            ("open", id) => SessionKey::parse_sidebar_session_id(id)?,
            (_, history_id) => parse_history_id(history_id)?,
        };
        Some(Target {
            session,
            message_id: message_id.to_string(),
            query: if message_id.is_empty() {
                String::new()
            } else {
                self.query.trim().to_string()
            },
        })
    }

    /// Whether the selected row has a preview to turn on.
    pub(crate) fn can_preview(&self, key: &str) -> bool {
        Self::chat_of_row(key).is_some()
    }

    /// Asks for the selected chat's messages, one request at a time: the row the selection rests
    /// on when an answer lands is the next one asked for. Then for the rows below and above it, so
    /// the next arrow key shows its preview in the same frame as the highlight. Only this
    /// computer's rows are read ahead: a slow one must not hold up the row that is selected.
    pub(crate) fn request_preview(
        &mut self,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        if !self.search.preview.on || self.search.preview.running.is_some() {
            return;
        }
        let ahead = self
            .search
            .rows_beside(&self.selected_key)
            .into_iter()
            .flatten()
            .filter_map(|key| self.preview_of_row(key))
            .filter(|target| machine_of(&target.session).is_empty());
        let answers = &self.search.preview.answers;
        let Some(target) = self
            .preview_target()
            .into_iter()
            .chain(ahead)
            .find(|target| !answers.iter().any(|(known, _)| known == target))
        else {
            return;
        };
        let request_id = self.next_request_id("chat-preview", context.clock);
        let mut message = json!({
            "projectId": target.session.project_id,
            "sessionId": target.session.session_id,
            "query": target.query,
            "requestId": request_id,
            "type": "requestChatPreview",
        });
        if !target.message_id.is_empty() {
            message["messageId"] = json!(target.message_id);
        }
        effects.push(QuickAccessEffect::Post(for_machine(
            message,
            &machine_of(&target.session),
        )));
        self.search.preview.running = Some((request_id, target));
    }

    /// `chatPreviewResult`. Whether it changes what is on screen.
    pub(crate) fn receive_preview(
        &mut self,
        message: &Value,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) -> bool {
        let selected = self.preview_target();
        let state = &mut self.search.preview;
        let Some((_, target)) = state
            .running
            .take_if(|(id, _)| Some(id.as_str()) == message["requestId"].as_str())
        else {
            return false;
        };
        if state.answers.len() >= KEPT {
            state.answers.remove(0);
        }
        let shows = selected.as_ref() == Some(&target);
        state.answers.push((target, message.clone()));
        if !shows {
            self.request_preview(context, effects);
        }
        shows
    }

    /// The preview to paint now.
    pub(crate) fn preview(
        &mut self,
        context: &QuickAccessContext<'_>,
    ) -> Option<QuickAccessPreview> {
        if !self.search.preview.on {
            self.search.preview.shown = None;
            return None;
        }
        let now_ms = context.clock.now_ms();
        let fresh = match self.preview_target() {
            None => Some(QuickAccessPreview {
                note: "Select a chat or a message to see it here.".to_string(),
                ..QuickAccessPreview::default()
            }),
            Some(target) => self
                .search
                .preview
                .answers
                .iter()
                .find(|(known, _)| *known == target)
                .map(|(_, answer)| {
                    let chat = Self::chat_of_row(&self.selected_key)
                        .and_then(|(_, key)| self.find_chat(key, context.data));
                    paint(&self.selected_key, answer, chat, context, now_ms)
                }),
        };
        if fresh.is_some() {
            self.search.preview.shown = fresh;
        }
        Some(
            self.search
                .preview
                .shown
                .clone()
                .unwrap_or_else(|| QuickAccessPreview {
                    loading: true,
                    ..QuickAccessPreview::default()
                }),
        )
    }
}

fn paint(
    key: &str,
    answer: &Value,
    chat: Option<FoundChat<'_>>,
    context: &QuickAccessContext<'_>,
    now_ms: i64,
) -> QuickAccessPreview {
    let agent = chat.as_ref().map_or("Agent", FoundChat::agent_name);
    let messages: Vec<QuickAccessPreviewMessage> = answer["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|message| {
            let user = message["role"].as_str() == Some("user");
            let text = message["text"].as_str().unwrap_or("").to_string();
            QuickAccessPreviewMessage {
                who: if user { "You" } else { agent }.to_string(),
                user,
                highlights: message["highlights"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|range| {
                        let start = range.get(0)?.as_u64()? as usize;
                        let end = range.get(1)?.as_u64()? as usize;
                        text.get(start..end).map(|_| [start, end])
                    })
                    .collect(),
                text,
                time: message["atMs"]
                    .as_i64()
                    .map(|at| time_since(at, now_ms))
                    .unwrap_or_default(),
                found: message["found"] == Value::Bool(true),
            }
        })
        .collect();
    QuickAccessPreview {
        key: key.to_string(),
        title: chat.as_ref().map(FoundChat::title).unwrap_or_default(),
        detail: chat
            .as_ref()
            .map(|chat| chat.detail(context.data))
            .unwrap_or_default(),
        loading: false,
        note: if !messages.is_empty() {
            String::new()
        } else if answer["error"].is_string() {
            "This chat's messages could not be read.".to_string()
        } else {
            "No messages to show yet.".to_string()
        },
        earlier: answer["earlier"] == Value::Bool(true),
        later: answer["later"] == Value::Bool(true),
        messages,
    }
}
