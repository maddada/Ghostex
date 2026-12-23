//! The real text of a message this session's agent sent, when its command does not spell it out (a
//! file joined from two others, a variable a program filled): gxserver delivered the message, so the
//! chat asks it for the text (`readSentAgentMessages`) and the card shows that.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User, of a "Message to …" card that only said its text was set by a script: "wtf is this? why can't i see it?". From the choices he picked "Show what was really sent": Ghostex delivers the message, so the card asks it for the text instead of reading the command. Only a text that surely belongs to that send is shown; otherwise the card says in plain words why there is none and links to the other chat. Messages sent before this show their text too while the other chat still has it.
//! SEE-ALSO: server/src/server/sent_agent_messages.rs finds the text; sent_message_script.rs says which sends need it; sent_message.rs `complete` writes it on the card.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use crate::transcript::line_breaks::agent_line_breaks;
use crate::transcript::markdown_links::markdown_references;
use crate::transcript::native_markdown::native_markdown;
use crate::transcript::screen_mask::{mask_model, real_twin_key};
use crate::transcript::sent_message::SentFacts;
use crate::wire::RpcOutcome;

/// Sends named in one read; the rest go in the next, newest first.
const BATCH: usize = 8;
/// A text not there yet (the message waits, its computer is off) is asked for again after this
/// long, four times longer after each try.
const RETRY_MS: f64 = 15_000.0;
const RETRY_MAX_MS: f64 = 30.0 * 60_000.0;
const TRIES: u32 = 12;

/// What gxserver said about one send's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SentText {
    Text(Arc<str>),
    /// The message has not reached the other chat.
    Waiting,
    /// The other chat's computer is not connected.
    Offline,
    /// No text there surely belongs to this send.
    Missing,
}

pub type FoundTexts = BTreeMap<String, SentText>;

/// One send whose text only gxserver knows, as its card names it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextAsk {
    pub key: String,
    /// The recipient's reference, empty when nothing names it.
    pub to: String,
    /// The send's own output named the recipient, so it is not a guess by title.
    pub named: bool,
    /// `send`, `create` or `start`.
    pub kind: String,
    pub title: String,
    pub send_request_id: String,
    pub status: String,
    pub called_at: Option<i64>,
    pub answered_at: Option<i64>,
    /// How far in time the nearest other send to the same chat ran, 0 when they ran at once: how
    /// close is too close to tell them apart by time is gxserver's to say.
    pub nearest_ms: Option<i64>,
}

impl TextAsk {
    /// The send a recipient of a card stands for; `None` when its text needs no asking.
    fn of(recipient: &Value) -> Option<Self> {
        let text = |key: &str| recipient[key].as_str().unwrap_or_default().to_string();
        let key = text("textKey");
        if key.is_empty() || recipient["failed"] == true {
            return None;
        }
        let reference = [text("globalRef"), text("target")]
            .into_iter()
            .find(|reference| ghostex_gx_protocol::parse_global_session_ref(reference).is_some())
            .unwrap_or_default();
        Some(TextAsk {
            key,
            to: reference,
            named: recipient["textNamed"] == true,
            kind: text("textKind"),
            title: text("sessionTitle"),
            send_request_id: text("sendRequestId"),
            status: text("status"),
            called_at: recipient["calledAt"].as_i64(),
            answered_at: recipient["answeredAt"].as_i64(),
            nearest_ms: None,
        })
    }

    /// Whether gxserver has anything to go by.
    fn askable(&self) -> bool {
        self.called_at.is_some()
            && self.answered_at.is_some()
            && (!self.to.is_empty() || self.kind == "start")
    }

    /// The time between this send and another to the same chat; `None` for one to another chat.
    fn gap(&self, other: &Run) -> Option<i64> {
        // A send never lands in a chat another one is only creating.
        let same_chat = other.starts == (self.kind != "send")
            && (other.to.is_empty() || self.to.is_empty() || other.to == self.to);
        same_chat.then(|| {
            let after = |from: Option<i64>, to: Option<i64>| Some((to? - from?).max(0));
            // A time that is not known may be any.
            after(self.answered_at, other.called)
                .unwrap_or(0)
                .max(after(other.answered, self.called_at).unwrap_or(0))
        })
    }
}

/// When one send ran and to whom, to see which ran beside each other.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    /// The tool call and the send's place in it, or the card's place for a send that needs no ask.
    key: String,
    to: String,
    /// It created the chat it went to.
    starts: bool,
    called: Option<i64>,
    answered: Option<i64>,
}

/// The sends one pass over some rows met.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AskLog {
    asks: Vec<TextAsk>,
    runs: Vec<Run>,
}

impl AskLog {
    pub(crate) fn note(&mut self, recipient: &Value) {
        let text = |key: &str| recipient[key].as_str().unwrap_or_default().to_string();
        let key = text("sendKey");
        if key.is_empty() || recipient["failed"] == true {
            return;
        }
        if !self.runs.iter().any(|run| run.key == key) {
            let to = match text("globalRef") {
                reference if reference.is_empty() => text("target"),
                reference => reference,
            };
            self.runs.push(Run {
                key: key.clone(),
                to,
                starts: recipient["sendStarts"] == true,
                called: recipient["calledAt"].as_i64(),
                answered: recipient["answeredAt"].as_i64(),
            });
        }
        if let Some(ask) = TextAsk::of(recipient) {
            if !self.asks.iter().any(|known| known.key == ask.key) {
                self.asks.push(ask);
            }
        }
    }

    /// The asks, each with how close another send to the same chat ran.
    pub(crate) fn finish(mut self) -> Vec<TextAsk> {
        for ask in &mut self.asks {
            ask.nearest_ms = self
                .runs
                .iter()
                .filter(|run| run.key != ask.key)
                .filter_map(|run| ask.gap(run))
                .min();
        }
        self.asks
    }
}

/// How far the asking for one send came.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    /// The status the card had then: a send that was waiting is asked about again once it arrived.
    status: String,
    tries: u32,
    again_at: Option<f64>,
}

/// The chat's texts, and the reads for them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SentTexts {
    pub found: Arc<FoundTexts>,
    /// Bumped whenever `found` moves, so the rows are named again.
    pub revision: u64,
    /// Every send in the list whose text is asked for, oldest first.
    pub asks: Vec<TextAsk>,
    asked: HashMap<String, Asked>,
    request: Option<(u64, Vec<String>)>,
}

/// Asks gxserver for the texts the list needs and does not have, one read at a time.
pub fn ask_missing(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let texts = &state.transcript_view.sent_texts;
    if texts.request.is_some() || texts.asks.is_empty() {
        return Vec::new();
    }
    let session = (
        state.identity.project_id.clone(),
        state.identity.session_id.clone(),
    );
    if session.0.is_empty() || session.1.is_empty() {
        return Vec::new();
    }
    let due = |ask: &&TextAsk| {
        ask.askable()
            && !matches!(texts.found.get(&ask.key), Some(SentText::Text(_)))
            && texts.asked.get(&ask.key).is_none_or(|asked| {
                asked.status != ask.status || asked.again_at.is_some_and(|at| context.now_ms >= at)
            })
    };
    let wanted: Vec<TextAsk> = texts
        .asks
        .iter()
        .rev()
        .filter(due)
        .take(BATCH)
        .cloned()
        .collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    let texts = &mut state.transcript_view.sent_texts;
    let mut sends = Vec::new();
    for ask in &wanted {
        let asked = texts.asked.entry(ask.key.clone()).or_insert(Asked {
            status: String::new(),
            tries: 0,
            again_at: None,
        });
        asked.status = ask.status.clone();
        asked.tries += 1;
        asked.again_at = None;
        sends.push(json!({
            "key": ask.key,
            "to": ask.to,
            "named": ask.named,
            "kind": ask.kind,
            "title": ask.title,
            "sendRequestId": ask.send_request_id,
            "status": ask.status,
            "calledAt": ask.called_at,
            "answeredAt": ask.answered_at,
            "nearestMs": ask.nearest_ms,
        }));
    }
    texts.request = Some((request_id, wanted.into_iter().map(|ask| ask.key).collect()));
    vec![Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::ReadSentAgentMessages,
        params: Box::new(json!({
            "projectId": session.0,
            "sessionId": session.1,
            "sends": sends,
        })),
    }]
}

/// Takes the answer to [`ask_missing`]: true when this request was one.
pub fn settle(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
    context: &ChatContext,
) -> bool {
    let texts = &mut state.transcript_view.sent_texts;
    if texts
        .request
        .as_ref()
        .is_none_or(|(id, _)| *id != request_id)
    {
        return false;
    }
    let (_, keys) = texts.request.take().unwrap_or_default();
    let mut found = FoundTexts::clone(&texts.found);
    for key in keys {
        let (text, again) = match outcome {
            RpcOutcome::Ok { result } => {
                let answer = &result["messages"][key.as_str()];
                match (answer["text"].as_str(), answer["state"].as_str()) {
                    (Some(text), _) => (SentText::Text(text.into()), false),
                    // Sent a moment ago, its row not written yet.
                    (None, Some("later")) => {
                        again_at(texts, &key, context);
                        continue;
                    }
                    (None, Some("waiting")) => (SentText::Waiting, true),
                    (None, Some("offline")) => (SentText::Offline, true),
                    _ => (SentText::Missing, false),
                }
            }
            // Unreachable for a moment, or a gxserver from before this read.
            RpcOutcome::Err { .. } => (SentText::Missing, true),
        };
        if again {
            again_at(texts, &key, context);
        }
        found.insert(key, text);
    }
    if found != *texts.found {
        texts.found = Arc::new(found);
        texts.revision += 1;
        state.core.request_render();
    }
    if matches!(outcome, RpcOutcome::Err { .. }) {
        state.core.claim_refusal();
    }
    true
}

/// Has the send asked about again after a while, a few times.
fn again_at(texts: &mut SentTexts, key: &str, context: &ChatContext) {
    if let Some(asked) = texts.asked.get_mut(key) {
        asked.again_at = (asked.tries < TRIES).then(|| {
            let wait = RETRY_MS * 4f64.powi(asked.tries.saturating_sub(1).min(8) as i32);
            context.now_ms + wait.min(RETRY_MAX_MS)
        });
    }
}

/// What the card of a send says while its text is not there.
fn honest_line(recipient: &Value, found: Option<&SentText>, asking: bool) -> String {
    if recipient["failed"] == true {
        return "This message wasn't sent.".to_string();
    }
    let reference = ["globalRef", "target"]
        .into_iter()
        .filter_map(|key| recipient[key].as_str())
        .find(|reference| ghostex_gx_protocol::parse_global_session_ref(reference).is_some());
    let line = match found {
        Some(SentText::Waiting) => "This message hasn't reached the other chat yet.",
        Some(SentText::Offline) => {
            "The computer this message went to isn't connected, so its text can't be shown right now."
        }
        None if asking && recipient["answeredAt"].is_null() => {
            return "The text shows here once the message is sent.".to_string();
        }
        None if asking && TextAsk::of(recipient).is_some_and(|ask| ask.askable()) => {
            return "Getting the text of this message…".to_string();
        }
        _ => "Ghostex couldn't find the text of this message.",
    };
    match reference {
        Some(reference) => format!("{line} Open [the other chat]({reference})."),
        None => line.to_string(),
    }
}

/// Writes the text a card shows from what gxserver said about its sends. `texts` is `None` where
/// nothing is asked (a subagent's transcript).
pub(crate) fn fill_card(sent: &mut Value, facts: SentFacts) {
    let texts = facts.texts;
    let Some(recipients) = sent["recipients"].as_array() else {
        return;
    };
    let asked: Vec<&Value> = recipients
        .iter()
        .filter(|recipient| recipient["textKey"].is_string())
        .collect();
    if asked.is_empty() {
        return;
    }
    let found = |recipient: &Value| texts?.get(recipient["textKey"].as_str()?);
    let text = |recipient: &Value| match found(recipient) {
        Some(SentText::Text(text)) => Some(Arc::clone(text)),
        _ => None,
    };
    let read: Vec<Option<Arc<str>>> = asked.iter().map(|recipient| text(recipient)).collect();
    let known: Vec<&Arc<str>> = read.iter().flatten().collect();
    // One text for the whole card only when every recipient got it: a chat whose text could not be
    // read may have been sent something else.
    let same = known
        .first()
        .filter(|first| known.len() == asked.len() && known.iter().all(|text| text == *first));
    let body = if let Some(text) = same {
        text.to_string()
    } else if known.is_empty()
        && asked
            .iter()
            .all(|recipient| recipient["textWritten"] == true)
    {
        // The command shows the text but for a variable: that stays until the real one is known.
        return;
    } else if known.is_empty() {
        let first = asked
            .iter()
            .find(|recipient| recipient["failed"] != true)
            .unwrap_or(&asked[0]);
        honest_line(first, found(first), texts.is_some())
    } else {
        // One command that sent each chat something else, or a text only some chats could give.
        asked
            .iter()
            .zip(&read)
            .map(|(recipient, text)| {
                let name = match recipient["name"].as_str() {
                    Some(name) if !name.is_empty() => name,
                    _ => "another agent",
                };
                let words = match text {
                    Some(text) => text.to_string(),
                    None => honest_line(recipient, found(recipient), texts.is_some()),
                };
                format!("**To {name}:**\n\n{words}")
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let body = agent_line_breaks(&body, facts.line_breaks);
    let (body_twin, markdown_twin) = (real_twin_key("body"), real_twin_key("markdown"));
    if *sent.get(&body_twin).unwrap_or(&sent["body"]) == *body {
        return;
    }
    let markdown = native_markdown(&body, false);
    let mut written = json!({
        "markdownReferences": markdown_references(&markdown),
        "markdown": markdown,
        "body": body,
    });
    if facts.masked {
        mask_model(&mut written);
    }
    if let (Value::Object(card), Value::Object(written)) = (sent, written) {
        card.remove(&body_twin);
        card.remove(&markdown_twin);
        card.extend(written);
    }
}
