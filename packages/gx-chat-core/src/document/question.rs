//! The two question surfaces: the card the agent blocks on, and the async questions a working
//! agent collects answers for without stopping.

use serde::{Deserialize, Serialize};

/// The blocking question card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionCard {
    pub visible: bool,
    /// Which question of the set the card is showing.
    pub question_index: u32,
    pub controls: QuestionControls,
    pub drafts: Vec<QuestionDraft>,
    /// The answer is in flight.
    pub answering: bool,
    /// Answering, or moving between questions: either way the controls are held.
    pub busy: bool,
    /// The saved answers are still being read back.
    pub loading: bool,
    /// A question that asks for the user's permission: its card has the approvals' red shield and
    /// "Needs your approval" over what it asks for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub permission: bool,
    /// An approval card's question, worded for its tool ("Allow this edit?"); empty for a question.
    #[serde(default)]
    pub approval_ask: String,
    /// An approval card's title in plain words ("Claude Code wants to run a command").
    #[serde(default)]
    pub approval_title: String,
    /// The muted line under it: the tool, and the folder it runs in when known.
    #[serde(default)]
    pub approval_detail: String,
    /// Optional brief note explaining why an approval still reached the user (e.g. in Full access
    /// when the agent only offered a saved allow option).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub approval_reason: String,
    /// Which level asked, "Stop asking in this chat" and its notice (`questions/approval_why.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_why: Option<serde_json::Value>,
    /// The request in plain words with its command folded (`questions/plain_step.rs`); `approval_title`
    /// then asks the decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_step: Option<serde_json::Value>,
    /// Processed approval display spans (hidden/bidi/control/escape markers + start/end shortening
    /// for long commands), while `prompt.summary` keeps the exact original text for copy and RPCs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_display: Option<crate::questions::approval_text::ApprovalCardDisplay>,
    /// The answer went out while gxserver was away and goes again once it is back
    /// (`questions::unreachable_retry`); the card says it is reconnecting.
    #[serde(default)]
    pub reconnecting: bool,
    /// Autopilot's line at the bottom of the card, `{ text, leave }` (`extras/autopilot_card.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopilot: Option<serde_json::Value>,
    /// The real text of the words Broadcast mode masks (`realApprovalDetail`, `realApprovalReason`
    /// and the like, `transcript::screen_mask::real_twin_key`), for a selection's copy.
    #[serde(flatten, default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub real: serde_json::Map<String, serde_json::Value>,
}

/// The card's primary button.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionControls {
    pub has_answer: bool,
    pub disabled: bool,
    pub label: String,
}

/// One question's saved answer: the chosen options plus free text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionDraft {
    pub indices: Vec<u32>,
    pub other: String,
    /// Legacy flag from saved drafts/answers where "Other" was picked explicitly; `other` holds
    /// the typed answer text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_picked: bool,
    /// A question form's question was skipped (left blank when the form was sent): it is sent as `"skipped"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
}

/// The async question strip a working agent shows above the composer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AsyncQuestions {
    /// The question the strip is showing, absent when nothing is pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<PendingAsyncQuestion>,
    pub draft: QuestionDraft,
    pub index: u32,
    pub count: u32,
    /// The answer text as it will be sent.
    pub answer: String,
    pub disabled: bool,
    pub can_send: bool,
    pub working: bool,
    pub collapsed: bool,
    pub submitting: bool,
    pub loading: bool,
    pub error: String,
    pub previous_disabled: bool,
    pub next_disabled: bool,
    pub selected: Vec<u32>,
    /// The key the Previous button moves to, absent on the first question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_key: Option<String>,
    /// The key the Next button moves to, absent on the last question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_key: Option<String>,
}

/// One question the async strip is waiting on, as the renderer draws it.
///
/// `options` keeps its absent-versus-empty distinction, because a question with no options is a
/// free-text answer while an empty list would draw an empty picker.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingAsyncQuestion {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    /// `<message id>:<index within that message>`.
    pub key: String,
}
