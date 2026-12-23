//! What a joined chat's row keeps (`runtimeSettings.joinedChat`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `runtimeSettings` key.
pub(crate) const JOINED_CHAT_KEY: &str = "joinedChat";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct JoinedChat {
    /// The saved history file, and how much of it is this chat's. The file is append-only and a
    /// fork names the same one, so bytes past this length belong to someone else.
    pub(crate) history: String,
    pub(crate) history_bytes: u64,
    /// The turns in it, as an export counts them.
    pub(crate) turns: usize,
    /// The agent that said the last of it.
    pub(crate) last_agent_id: String,
    /// The id of its last row, the divider the current agent's part starts under. Empty when the
    /// chat went back to the agent that said the last of it before anyone else answered.
    pub(crate) divider: String,
    /// When that divider was drawn (epoch ms). Nothing the current agent wrote sorts before it.
    pub(crate) since: i64,
    /// Where the current agent's part starts in its own transcript, when it resumed a conversation
    /// it already had here: everything before is in the history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) start: Option<PartStart>,
    /// What the agent still has to be told with the user's next message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) lead_in: Option<LeadIn>,
    /// The agent conversation the chat's note and stashed prompts are still filed under, until the
    /// new agent's conversation has an id to file them under.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) notes_from: Option<String>,
    /// The agents that had this chat before, so switching back resumes their conversation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) parts: Vec<Part>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct PartStart {
    pub(crate) path: String,
    pub(crate) offset: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct LeadIn {
    /// The text that goes before the user's words.
    pub(crate) text: String,
    /// When it last went out (epoch ms); a second quick message does not repeat it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sent_at: Option<i64>,
}

/// An agent that had the chat before, as its row was.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Part {
    pub(crate) agent_id: String,
    pub(crate) agent_session_id: String,
    pub(crate) agent_session_path: String,
    /// The user's messages in the history when it left, so it is given only the later ones.
    pub(crate) turns: usize,
    /// The agent's own runtime and launch settings, put back when it returns.
    pub(crate) runtime_settings: Map<String, Value>,
    pub(crate) launch_settings: Map<String, Value>,
}

impl JoinedChat {
    pub(crate) fn of_session(session: &Value) -> Option<Self> {
        let value = session
            .get("runtimeSettings")?
            .get(JOINED_CHAT_KEY)
            .filter(|value| value.is_object())?;
        serde_json::from_value::<Self>(value.clone())
            .ok()
            .filter(|joined| !joined.history.is_empty())
    }

    pub(crate) fn write_to(&self, runtime_settings: &mut Map<String, Value>) {
        if let Ok(value) = serde_json::to_value(self) {
            runtime_settings.insert(JOINED_CHAT_KEY.to_string(), value);
        }
    }

    /// The record of a fork of this chat: the same history, and nothing only one of the two may
    /// have (the note, and the earlier agents' conversations, which switching back resumes).
    pub(crate) fn for_fork(&self) -> Self {
        Self {
            notes_from: None,
            parts: Vec::new(),
            lead_in: self
                .lead_in
                .clone()
                .filter(|lead_in| lead_in.sent_at.is_none()),
            ..self.clone()
        }
    }

    /// The conversation this chat's note and stashed prompts are filed under.
    pub(crate) fn notes_key(session: &Value) -> Option<String> {
        crate::server::read_runtime_text(session, "agentSessionId")
            .or_else(|| Self::of_session(session)?.notes_from)
    }

    pub(crate) fn part(&self, agent_id: &str) -> Option<&Part> {
        self.parts
            .iter()
            .find(|part| part.agent_id.eq_ignore_ascii_case(agent_id))
    }
}
