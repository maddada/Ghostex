//! A step Autopilot won't allow by itself: its card waits for the user as a blocker at the top of
//! their Inbox, and without an answer the agent goes on without that step while it keeps waiting
//! there, with "Allow it now" and "Leave it out".
//!
//! CDXC:Autopilot 2026-12-26 DECISION:
//! User (Q2991, "ask-then-go-on", on the Live page about Autopilot refusing a drawing): a step Autopilot won't allow by itself comes to the Inbox as its normal card; after 30 minutes without an answer the thread goes on with the rest, and the card stays there. And: "why am i not getting in my inbox the actions autopilot is taking in other places?? please bring them as blocker to the top": so each step it holds stands at the top of the Inbox, whichever thread, project or computer it is in, and alerts once. Supersedes declining such a step at once with only a line in Autopilot's log (2026-12-05). Real sign-ins, identity checks and payments stay the user's: their yes counts only as their own click on the card, never as words in a chat, which an agent could claim. A read-only thread is still never left waiting (2026-11-18): it goes on at once and the step waits in the Inbox. A command Autopilot can't read is still declined with how to write it (Q309, 2026-12-01).
//!
//! After the wait the step is a request of the approvals (`AutopilotHeldStep`), which keeps it
//! over a restart, shows it like every other thing only the user may allow (owner_asks/) and takes
//! only the owner's own click. "Allow it now" lets exactly that step through once
//! ([`allows`]): the agent is told to send it again, and anything else asks again.
//!
//! SEE-ALSO: server/src/server/autopilot_answers.rs (`held_back`), server/src/server/autopilot_runtime.rs.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};
use ghostex_gx_protocol::plain_step::PlainStep;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::security::{ActionRequest, Principal, SecurityState, SessionRole};
use crate::server::AppState;

type Key = (String, String);

/// How long the agent waits for the user before it goes on without the step.
pub(crate) const WAIT_MS: i64 = 30 * 60_000;
/// How long a held step stays in the Inbox.
const KEPT_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// How long "Allow it now" waits for the agent to send the step again.
const ALLOWED_MS: u64 = 24 * 60 * 60 * 1000;
/// What gxserver keeps with the request.
const RESUME: &str = "autopilotHeldStep";
const LONGEST_NAME: usize = 90;
/// The longest command an app from before the plain card gets as text.
const LONGEST_TEXT: usize = 4_000;

/// What an approval asked to run, as its card gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) tool: String,
    pub(crate) text: String,
    /// What it would do, in plain words; none for a step that isn't held.
    pub(crate) plain: Option<Box<PlainStep>>,
}

impl Step {
    fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update((self.tool.len() as u64).to_le_bytes());
        hasher.update(&self.tool);
        hasher.update(&self.text);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The step in a few words: "delete a folder outside the project", else "run npm login".
    fn name(&self) -> String {
        if let Some(does) = (self.plain.as_deref())
            .map(|plain| plain.does.as_str())
            .filter(|does| !does.is_empty())
        {
            return does.to_string();
        }
        let line = self.text.trim().lines().next().unwrap_or_default();
        let words = match line.strip_prefix("Allow this agent to ") {
            Some(rest) => rest.split_once("? ").map_or(rest, |(asked, _)| asked),
            None => line,
        }
        .trim_end_matches('?');
        let short = crate::cloud_boxes::one_line(words, LONGEST_NAME)
            .unwrap_or_else(|| "a step it didn't name".to_string());
        if line.starts_with("Allow this agent to ") {
            short
        } else {
            format!("run {short}")
        }
    }

    /// The card's title: what the user decides.
    fn question(&self) -> String {
        let name = self.name();
        let mut letters = name.chars();
        let first = letters.next().map(|first| first.to_uppercase().to_string());
        format!("{}{}?", first.unwrap_or_default(), letters.as_str())
    }

    /// What it touches, on one line.
    fn targets(&self) -> String {
        (self.plain.as_deref())
            .map(|plain| plain.targets.join(", "))
            .unwrap_or_default()
    }

    /// The title and what it touches, for an alert.
    fn alert(&self) -> String {
        format!("{} {}", self.question(), self.targets())
            .trim_end()
            .to_string()
    }
}

/// A step the user allowed, for the one card that sends it again.
struct Allowed {
    digest: String,
    until_ms: u64,
    /// The card that took it, by Autopilot's name for the card.
    card: Option<String>,
}

fn with_allowed<T>(act: impl FnOnce(&mut HashMap<Key, Vec<Allowed>>) -> T) -> T {
    static ALLOWED: Mutex<Option<HashMap<Key, Vec<Allowed>>>> = Mutex::new(None);
    let mut allowed = ALLOWED.lock().unwrap_or_else(PoisonError::into_inner);
    act(allowed.get_or_insert_default())
}

/// Whether the user allowed `step` in this chat from their Inbox and `card` is the first that
/// sends it since.
pub(crate) fn allows(chat: &Key, step: &Step, card: &str) -> bool {
    let now = crate::security::now_ms();
    let digest = step.digest();
    with_allowed(|allowed| {
        let Some(steps) = allowed.get_mut(chat) else {
            return false;
        };
        steps.retain(|step| step.until_ms > now);
        let Some(step) = steps
            .iter_mut()
            .filter(|step| step.digest == digest)
            .find(|step| step.card.as_deref().is_none_or(|taken| taken == card))
        else {
            return false;
        };
        step.card = Some(card.to_string());
        true
    })
}

/// The agent went on without `step`: it waits in the user's Inbox from now on. `alerted`: the
/// user was alerted while its card waited, so this doesn't alert again.
pub(crate) fn keep(
    state: &AppState,
    chat: &Key,
    title: &str,
    step: &Step,
    note: &str,
    waited: bool,
    alerted: bool,
) {
    let went_on = if waited {
        "You didn't answer within 30 minutes, so the agent went on without it."
    } else {
        "The agent went on without it."
    };
    let mut plain = step.plain.as_deref().cloned().unwrap_or_default();
    plain.question = step.question();
    plain.does = step.name();
    let why = if plain.why.is_empty() {
        note
    } else {
        &plain.why
    };
    plain.why = format!("{why} {went_on} Allow it now lets this one step run, once.");
    plain.command.clone_from(&step.text);
    // An app from before the plain card shows this alone, so it holds the command too.
    let (shown, cut) = crate::session_chat_approval_cut::head_and_tail_chars_cut(
        &plain.command,
        LONGEST_TEXT,
        "\n",
    );
    let more = if cut.is_some() {
        "\n\nOpen the chat to read the whole command."
    } else {
        ""
    };
    let targets = match step.targets() {
        targets if targets.is_empty() => targets,
        targets => format!("{targets}\n\n"),
    };
    let detail = format!("{targets}{}\n\nThe command:\n{shown}{more}", plain.why);
    let mut action = ActionRequest::new(SensitiveAction::AutopilotHeldStep, step.question())
        .detail(detail)
        .step(plain)
        .target(format!("{}:{}", chat.0, chat.1))
        // Another step of this chat is another question.
        .replaces(step.digest())
        .params(json!({ "step": step.digest() }))
        .pending_ttl(KEPT_MS)
        .resume(RESUME, json!({ "step": step.digest() }));
    action.approve_label = Some("Allow it now".to_string());
    let caller = asker(chat);
    let request = state
        .security
        .open_request(
            &caller,
            crate::security::requester_for(&caller, title),
            &action,
            crate::security::now_ms(),
        )
        .request;
    if alerted {
        state.security.approvals.note_announced(&request.id);
    }
}

/// The alert about the card of a step that waits, so the user hears of it once.
#[derive(Default)]
pub(crate) struct Alert {
    /// The card, by Autopilot's name for it.
    card: Option<String>,
}

impl Alert {
    pub(crate) fn is_about(&self, card: &str) -> bool {
        self.card.as_deref() == Some(card)
    }

    /// Alerts the user about `card`, in the chat whose Inbox shows it. Blocking.
    pub(crate) fn card_waits(&mut self, state: &AppState, chat: &Key, card: &str, step: &Step) {
        self.card = Some(card.to_string());
        let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
            return;
        };
        let repository =
            crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
        let home = crate::owner_asks::home_chat(state, &db, chat);
        crate::notification_feed::worker_ask::notify_owner_ask(
            state,
            &db,
            &repository,
            &home,
            card,
            &step.alert(),
        );
    }

    /// The card is gone or no longer held: its alert is read. Blocking.
    pub(crate) fn ended(&mut self, state: &AppState) {
        let Some(card) = self.card.take() else {
            return;
        };
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            crate::notification_feed::worker_ask::read_owner_ask(state, &db, &card);
        }
    }

    /// The agent went on, and the step's line in the Inbox takes over. Whether the user was
    /// alerted already.
    pub(crate) fn went_on(self) -> bool {
        self.card.is_some()
    }
}

fn asker(chat: &Key) -> Principal {
    Principal::Session {
        project_id: chat.0.clone(),
        session_id: chat.1.clone(),
        role: SessionRole::Agent,
    }
}

/// The agent sends `step` again and its card shows: the one line about it is that card.
pub(crate) fn asked_again(state: &AppState, chat: &Key, step: &Step) {
    let security = &state.security;
    let now = crate::security::now_ms();
    let digest = step.digest();
    for request in security.approvals.list_pending(now) {
        let same = request.action == SensitiveAction::AutopilotHeldStep
            && request.is_asked_by(&chat.0, &chat.1)
            && security
                .approvals
                .resume_of(&request.id, RESUME)
                .is_some_and(|kept| kept["step"] == digest);
        if same {
            security.withdraw(&request.id, "the agent asked again", now);
        }
    }
}

/// The owner pressed "Allow it now": the step may go through once.
pub(crate) fn approved(security: &SecurityState, request: &ApprovalRequest) -> Result<(), String> {
    let kept = security
        .approvals
        .resume_of(&request.id, RESUME)
        .and_then(|kept| kept["step"].as_str().map(str::to_string));
    security.approvals.spend_approved(&request.id);
    let gone = "This request no longer says what it asked for.";
    let digest = kept.ok_or(gone)?;
    let (project_id, session_id) = request.requested_by.chat().ok_or(gone)?;
    let step = Allowed {
        digest,
        until_ms: crate::security::now_ms() + ALLOWED_MS,
        card: None,
    };
    with_allowed(|allowed| {
        let chat = (project_id.to_string(), session_id.to_string());
        allowed.entry(chat).or_default().push(step);
    });
    Ok(())
}

/// What the agent is told once the user allowed the step. A no tells it nothing: it went on
/// without the step already.
/// SEE-ALSO: packages/gx-chat-core/src/transcript/internal_wake.rs, which knows how it begins.
pub(crate) fn allowed_words(request: &ApprovalRequest) -> String {
    let plain = request.step.as_deref();
    let step = match plain.filter(|plain| !plain.does.is_empty()) {
        Some(plain) => {
            // Its own first line, so the agent knows which of its steps this was.
            let line = plain
                .command
                .trim_start()
                .lines()
                .next()
                .unwrap_or_default();
            let line = crate::cloud_boxes::one_line(line, LONGEST_NAME).unwrap_or_default();
            let targets = plain.targets.join(", ");
            match (targets.is_empty(), line.is_empty()) {
                (_, true) => plain.does.clone(),
                (true, _) => format!(
                    "{}, in the command that starts with \u{201c}{line}\u{201d}",
                    plain.does
                ),
                _ => format!(
                    "{} ({targets}), in the command that starts with \u{201c}{line}\u{201d}",
                    plain.does
                ),
            }
        }
        // A step held by a Ghostex from before the plain words.
        None => request
            .summary
            .strip_prefix("Autopilot held a step: ")
            .unwrap_or(&request.summary)
            .to_string(),
    };
    format!("Ghostex: [Autopilot] the user allowed the step I held: {step}. Send exactly the same request again now and it goes through, once. Anything changed in it asks them again.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(text: &str) -> Step {
        Step {
            tool: "bash".to_string(),
            text: text.to_string(),
            plain: None,
        }
    }

    /// The user's yes is for the one step they saw, once, in the chat that asked.
    #[test]
    fn an_allowed_step_goes_through_once_and_only_as_it_was() {
        let chat = ("P-held".to_string(), "G-held".to_string());
        let yes = Allowed {
            digest: step("npm login").digest(),
            until_ms: crate::security::now_ms() + 60_000,
            card: None,
        };
        with_allowed(|allowed| allowed.insert(chat.clone(), vec![yes]));
        let other = ("P-held".to_string(), "G-other".to_string());
        assert!(!allows(&chat, &step("npm login --registry x"), "card-1"));
        assert!(!allows(&other, &step("npm login"), "card-1"));
        assert!(allows(&chat, &step("npm login"), "card-1"));
        assert!(allows(&chat, &step("npm login"), "card-1"));
        assert!(!allows(&chat, &step("npm login"), "card-2"));
    }
}
