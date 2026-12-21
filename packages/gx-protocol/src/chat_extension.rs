//! Chat extensions: what script extensions add to the chat (actions in the chat box, HTML slots
//! above it), as gxserver pushes it to every client, and the shapes of a click and its answer.
//!
//! A script extension (`"kind": "script"` in its manifest) is a folder with a JavaScript entry that
//! gxserver runs in its own QuickJS engine (`server/src/extensions/script/`). It never draws: it
//! describes actions and slots, and each client draws them. An action is a native row in the chat
//! box's extension menu; a slot is a small HTML page drawn above the chat box (a windowless
//! Chromium page on the desktop, a WebView on the phone).
//!
//! CDXC:Extensions 2026-12-09 DECISION:
//! User (Iris page answers, #1335): park Iris, build the other requests (Prompt Enhancer as chat box actions, follow-ups, Auto List as a built-in setting), and add "1 more extension type ... adding any visual you want above the chat based on certain hooks and quick js ... the visuals for that need to be in html and use quickjs", rendered through windowless Chromium. Extension JavaScript runs only in gxserver's QuickJS, never in the desktop app.
//!
//! SEE-ALSO: packages/shared/ghostex-extensions.ts (the TypeScript mirror),
//! server/src/extensions/script/ (the engine and routes), packages/gx-chat-core/src/extras/chat_extensions.rs
//! (the chat's model), apps/desktop/src/app/native_chat/chat_extensions.rs and
//! apps/mobile/app/src/chat/native/extensions/ (the renderers).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// The event gxserver sends when any chat extension's actions or slots change.
pub const CHAT_EXTENSIONS_CHANGED_EVENT_TYPE: &str = "chatExtensionsChanged";

/// The `chatExtensions` field of the presentation snapshot: every enabled script extension that
/// adds something to the chat, by extension id. Absent while none is on, and on older daemons.
/// Read entry by entry: an entry this client cannot parse is left out, never failing the snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ChatExtensions(pub BTreeMap<String, ChatExtensionEntry>);

impl<'de> Deserialize<'de> for ChatExtensions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        let Value::Object(entries) = raw else {
            return Ok(Self::default());
        };
        Ok(Self(
            entries
                .into_iter()
                .filter_map(|(id, entry)| {
                    serde_json::from_value::<ChatExtensionEntry>(entry)
                        .ok()
                        .map(|entry| (id, entry))
                })
                .collect(),
        ))
    }
}

/// One script extension's chat contributions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionEntry {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Rows of the chat box's extension menu, in order. The same for every chat.
    #[serde(default)]
    pub actions: Vec<ChatExtensionAction>,
    /// The slots drawn above the chat box, by session ref `<projectId>:<sessionId>`. A session with
    /// no entry shows none of this extension's slots.
    #[serde(default)]
    pub slots: BTreeMap<String, Vec<ChatExtensionSlot>>,
}

/// One action: a row in the chat box's extension menu (and a key, when it has one).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionAction {
    pub id: String,
    pub title: String,
    /// A Lucide icon name; renderers fall back to the extension's icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// A shortcut such as `mod+e` (desktop only; `mod` is Cmd on macOS, Ctrl elsewhere).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Shown only while the draft has text.
    #[serde(default)]
    pub needs_draft: bool,
}

/// One HTML slot above the chat box of one session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionSlot {
    pub id: String,
    /// What the slot is, for its accessibility label and the phone's hide menu.
    pub title: String,
    /// Height in points, 24 to 320.
    pub height: u32,
    /// Bumped whenever the slot's HTML changes; a client reloads the page when it moves.
    pub revision: u64,
    /// The page to load, relative to gxserver's origin, with its page token in the query
    /// (`/api/ext/v1/chat/slot?extension=…&session=…&slot=…&token=…`). The token scopes the page to
    /// this extension's slot calls only.
    pub path: String,
}

/// The chat box's draft as the clicking client sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionDraft {
    pub text: String,
    /// The caret, in UTF-16 code units (what both text fields report).
    pub caret: u64,
    /// The client's draft revision: bumped on every edit. A `replaceDraft` answer carries it back,
    /// and the client applies it only while the revision is unchanged (otherwise it asks first).
    pub revision: u64,
}

/// `POST /api/ext/v1/chat/action`: a click on an action row (or its key).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionActionRequest {
    pub extension: String,
    pub action: String,
    /// `<projectId>:<sessionId>`.
    pub session: String,
    pub draft: ChatExtensionDraft,
}

/// `POST /api/ext/v1/chat/slotMessage`: a message a slot page sent (`ghostex.send(data)`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionSlotMessageRequest {
    pub extension: String,
    pub slot: String,
    pub session: String,
    #[serde(default)]
    pub data: Value,
    pub draft: ChatExtensionDraft,
}

/// The answer to an action or a slot message, once the extension's handler finished (at most 30s).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionResponse {
    pub ok: bool,
    #[serde(default)]
    pub effects: Vec<ChatExtensionEffect>,
    /// Why it failed, in a plain sentence, when `ok` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// What the clicking client does with the chat box. Unknown effects are skipped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ChatExtensionEffect {
    /// Replace the whole draft. Undoable; refused (the client asks) when the draft's revision moved.
    #[serde(rename_all = "camelCase")]
    ReplaceDraft { text: String, revision: u64 },
    /// Insert at the caret.
    InsertDraft { text: String },
    /// A toast; `undo` adds an Undo button that puts the draft back as it was before this answer.
    #[serde(rename_all = "camelCase")]
    Toast {
        text: String,
        #[serde(default)]
        undo: bool,
    },
    #[serde(other)]
    Unknown,
}

/// The `chatExtensionsChanged` event's frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatExtensionsChangedFrame {
    #[serde(flatten)]
    pub header: crate::event::EventHeader,
    pub chat_extensions: ChatExtensions,
}
