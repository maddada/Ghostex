//! What the voice agent knows about sessions and projects: every open session with a spoken-style
//! state, and matching the names the user says ("the sidebar one") to sessions and projects.
//!
//! CDXC:VoiceMode 2026-10-20 DECISION:
//! User: "Add the capability for the voice assistant to see sub-threads under Main Coordinator. They should be marked as sub-threads in the session list so it's clear they're not top-level sessions. The voice assistant should be able to read from them when the user asks, but by default it should only read Main Coordinator unless the user specifically requests a sub-thread." Every orchestrator's open threads (the sessions the sidebar draws under it, resolved ones included) are listed right after it, each marked with its orchestrator's title; a name that matches a top-level session and a thread alike means the top-level one. Reading only the orchestrator by default is an instruction in prompt.rs.

use std::sync::Arc;

use serde_json::{json, Value};

use super::attention::{self, Attention};
use super::computers::{self, Computer, Unavailable};
use crate::coordinators::{
    classify_thread_session, thread_needs_user_approval, thread_prompt, ThreadProgress, ThreadState,
};
use crate::domain::DomainRepository;
use crate::presentation::attention_alerts::blocked_state;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// A session's state in the words the agent speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VoiceState {
    Working,
    WaitingOnQuestion,
    WaitingOnApproval,
    /// Its turn is over and asked nothing, but a card, a to-do or an approval only the user can give
    /// waits there ([`ForYou`] says which). Only listed, never a `SessionInfo::state`.
    WaitingOnUser,
    Finished,
    Sleeping,
}

impl VoiceState {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::WaitingOnQuestion => "waiting on a question",
            Self::WaitingOnApproval => "waiting on an approval",
            Self::WaitingOnUser => "waiting on the user",
            Self::Finished => "idle (turn finished)",
            Self::Sleeping => "sleeping",
        }
    }

    fn order(self) -> u8 {
        match self {
            Self::WaitingOnApproval => 0,
            Self::WaitingOnQuestion | Self::WaitingOnUser => 1,
            Self::Finished => 2,
            Self::Working => 3,
            Self::Sleeping => 4,
        }
    }

    pub(super) fn waits(self) -> bool {
        matches!(
            self,
            Self::WaitingOnQuestion | Self::WaitingOnApproval | Self::WaitingOnUser
        )
    }
}

/// What a session waits on, in words, and the approval it is when it is one.
#[derive(Clone, Debug)]
pub(super) struct Waiting {
    pub(super) text: String,
    /// Its stored approval card, which the read-out settings may hide (`hide_approvals`).
    pub(super) approval: Option<super::read_out::Approval>,
}

/// What waits on the user in a session, counted as its pink dot counts it
/// (`pendingQuestionCount`): while it sleeps, a coordinator's or a released Native chat's open
/// to-dos. What only the user may allow has the red shield (`awaitingApproval`) instead, asleep
/// too.
///
/// CDXC:VoiceMode 2026-12-23 WHY: The call said nobody waits while cards and to-dos were open in the Inbox, and called a session idle whose questions later messages had pushed down. What the call lists now follows the pink dot, so the two always agree; it says how many of each, and a working session keeps its working state beside them. This supersedes the earlier rule, only the questions of the latest turn, for the list; the announcements keep it (`SessionInfo::state`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ForYou {
    /// Open questions in its chat (forms, question pages, Codex's asynchronous questions).
    pub(super) questions: usize,
    /// A coordinator's open cards; never known of a session on a connected computer.
    pub(super) cards: usize,
    pub(super) needs_you: usize,
    /// What agents ask Ghostex for and only the user may allow (owner_asks/), in any state; never
    /// known of a session on a connected computer.
    pub(super) approvals: usize,
}

impl ForYou {
    pub(super) fn total(self) -> usize {
        self.questions + self.cards + self.needs_you + self.approvals
    }

    /// "2 open questions, 1 card and 1 Needs you to-do"; empty when nothing waits.
    pub(super) fn said(self) -> String {
        let parts: Vec<String> = [
            (self.questions, "open question"),
            (self.cards, "card"),
            (self.needs_you, "Needs you to-do"),
            (self.approvals, "approval only you can give"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, one)| match (count, one.split_once(' ')) {
            (1, _) => format!("1 {one}"),
            (_, Some(("approval", rest))) => format!("{count} approvals {rest}"),
            _ => format!("{count} {one}s"),
        })
        .collect();
        match parts.as_slice() {
            [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => parts.concat(),
        }
    }

    /// `waitingForYou` of a tool result: the counts that are not zero; `None` when nothing waits.
    pub(super) fn to_value(self) -> Option<Value> {
        let counts: serde_json::Map<String, Value> = [
            ("openQuestions", self.questions),
            ("cards", self.cards),
            ("needsYou", self.needs_you),
            ("approvals", self.approvals),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(key, count)| (key.to_string(), json!(count)))
        .collect();
        (!counts.is_empty()).then_some(Value::Object(counts))
    }
}

/// What the call lists beside `SessionInfo::state`, which alone decides announcements, Stop and a
/// GBot call's progress.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Shown {
    /// The state it is listed in whatever `state` says: an approval waits there, as its red dot
    /// says, also one only its agent's screen shows, or its agent rang and said what for.
    pub(super) state: Option<VoiceState>,
    /// Why it waits without a question or an approval to answer ([`SessionInfo::attention`]).
    pub(super) attention: Option<Attention>,
    /// Its turn is over, so only what waits on the user ([`ForYou`]) keeps it from being idle.
    pub(super) turn_over: bool,
    /// Its agent's own question card is open while its title still says working.
    pub(super) question_card: bool,
    /// Its project is muted: a call says nothing of it unless the user asks (inbox_list/mutes.rs).
    pub(super) muted: bool,
}

#[derive(Clone, Debug)]
pub(super) struct SessionInfo {
    pub(super) project_id: String,
    pub(super) session_id: String,
    pub(super) title: String,
    pub(super) project: String,
    pub(super) agent: String,
    /// Its state as its turn left it, waiting only on what that turn asked, an approval or a card
    /// of its agent. The call lists it as [`SessionInfo::shown_state`].
    pub(super) state: VoiceState,
    /// What it waits on, when it waits ("It asked which branch to use.").
    pub(super) waiting: Option<Waiting>,
    pub(super) last_active_at: String,
    /// The attention event of the turn the agent's Stop hook last finished (a new id per turn);
    /// `None` while the session is not in a finished-turn attention or its agent has no hooks.
    pub(super) turn_event: Option<String>,
    /// Its agent has a chat (a transcript Ghostex reads); without one it is only a terminal.
    pub(super) has_chat: bool,
    /// The orchestrator this session is a thread of, when that orchestrator is open too.
    pub(super) thread_of: Option<ThreadParent>,
    /// How many open threads it has, when it is an orchestrator.
    pub(super) threads: Option<usize>,
    /// The connected computer it runs on, when that is not this one (`computers.rs`).
    pub(super) computer: Option<Computer>,
    pub(super) for_you: ForYou,
    pub(super) shown: Shown,
}

#[derive(Clone, Debug)]
pub(super) struct ThreadParent {
    pub(super) reference: String,
    pub(super) title: String,
    /// Its orchestrator marked it done; it stays listed while its session is open.
    pub(super) resolved: bool,
}

impl SessionInfo {
    /// The state the call lists it in: a finished turn with open questions waits on a question, one
    /// with only something else for the user ([`ForYou`]) on the user, any other is idle. A coordinator's
    /// thread has no dot of its own and keeps its turn's state.
    pub(super) fn shown_state(&self) -> VoiceState {
        match self.shown.state {
            Some(state) => state,
            None if !self.shown.turn_over || self.thread_of.is_some() => self.state,
            None if self.for_you.questions > 0 => VoiceState::WaitingOnQuestion,
            None if self.for_you.total() > 0 => VoiceState::WaitingOnUser,
            None => VoiceState::Finished,
        }
    }

    /// Its place in a list that starts with the waiting sessions: a sleeping coordinator with
    /// something open and a chat that does not go on by itself are among them.
    fn order(&self) -> u8 {
        match self.shown_state() {
            state if self.shown.muted && (state.waits() || state == VoiceState::Sleeping) => {
                VoiceState::Finished.order()
            }
            VoiceState::Sleeping | VoiceState::Finished if self.waits_on_user() => {
                VoiceState::WaitingOnQuestion.order()
            }
            state => state.order(),
        }
    }

    /// Why it is listed in words of its own instead of [`SessionInfo::shown_state`]'s. An approval
    /// or a question that is there to answer goes first, unless its agent exited. A question at a
    /// usage limit does not: answered, the session still would not go on.
    pub(super) fn attention(&self) -> Option<Attention> {
        let asks = self.shown.turn_over && self.shown_state().waits();
        self.shown.attention.filter(|attention| match attention {
            Attention::AgentExited => true,
            Attention::AtUsageLimit { .. } => self.shown.state.is_none(),
            _ => !(self.shown.state.is_some() || asks),
        })
    }

    /// Whether its own question card is open behind words that do not say so: a title that still
    /// says working, or its usage limit.
    pub(super) fn has_hidden_question_card(&self) -> bool {
        self.shown.question_card
            && self.thread_of.is_none()
            && (self.shown_state() == VoiceState::Working
                || matches!(self.attention(), Some(Attention::AtUsageLimit { .. })))
    }

    /// Whether anything there waits on the user, also while it works. A coordinator's thread has no
    /// dot of its own and counts only with an approval, which turns its coordinator's badge red.
    pub(super) fn waits_on_user(&self) -> bool {
        if self.thread_of.is_some() {
            return self.shown_state() == VoiceState::WaitingOnApproval;
        }
        self.for_you.total() > 0
            || self.has_hidden_question_card()
            || self.shown_state().waits()
            || self.attention().is_some_and(Attention::waits)
    }

    /// `projectId:sessionId` on this computer; the global `serverId:projectId:sessionId` on
    /// another, since ids are only unique per computer.
    pub(super) fn reference(&self) -> String {
        match &self.computer {
            None => format!("{}:{}", self.project_id, self.session_id),
            Some(computer) => crate::ids::create_global_session_ref(
                &computer.server_id,
                &self.project_id,
                &self.session_id,
            ),
        }
    }

    /// Its title in quotes, with the computer it runs on when that is not this one, for a
    /// spoken update: "Sidebar fix" on Omarchy.
    pub(super) fn spoken_title(&self) -> String {
        match &self.computer {
            None => format!("\"{}\"", self.title),
            Some(computer) => format!("\"{}\" on {}", self.title, computer.name),
        }
    }

    /// Who it is, without its state: for a result that just changed that state.
    pub(super) fn brief(&self) -> Value {
        let mut value =
            json!({"ref": self.reference(), "title": self.title, "project": self.project});
        if let Some(computer) = &self.computer {
            value["computer"] = json!(computer.name);
        }
        value
    }

    pub(super) fn to_tool_value(&self) -> Value {
        let mut value = json!({
            "ref": self.reference(),
            "title": self.title,
            "project": self.project,
            "agent": self.agent,
            "state": attention::listed_as(self.attention(), self.shown_state()),
        });
        if self.shown.muted {
            value["mutedByUser"] = json!(true);
        }
        if let Some(computer) = &self.computer {
            value["computer"] = json!(computer.name);
        }
        if let Some(waiting) = &self.waiting {
            value["waitingOn"] = json!(waiting.text);
        }
        if let Some(for_you) = self.for_you.to_value() {
            value["waitingForYou"] = for_you;
        }
        if self.has_hidden_question_card() {
            value["questionCardOpen"] = json!(true);
        }
        if let Some(parent) = &self.thread_of {
            value["subThreadOf"] = json!(parent.title);
            value["orchestratorRef"] = json!(parent.reference);
            if parent.resolved {
                value["threadDone"] = json!(true);
            }
        }
        if let Some(threads) = self.threads {
            value["orchestrator"] = json!(true);
            value["subThreads"] = json!(threads);
        }
        value
    }
}

#[derive(Clone, Debug)]
pub(super) struct ProjectInfo {
    pub(super) muted: bool,
    pub(super) project_id: String,
    pub(super) name: String,
    pub(super) path: String,
    /// The connected computer it is on, when that is not this one.
    pub(super) computer: Option<Computer>,
}

impl ProjectInfo {
    /// Its id on this computer; `serverId:projectId` on another.
    pub(super) fn reference(&self) -> String {
        match &self.computer {
            None => self.project_id.clone(),
            Some(computer) => format!("{}:{}", computer.server_id, self.project_id),
        }
    }

    /// Whether `session` is one of its sessions.
    pub(super) fn holds(&self, session: &SessionInfo) -> bool {
        self.project_id == session.project_id && self.computer == session.computer
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn agent_label(agent: &str) -> String {
    let lower = agent.to_ascii_lowercase();
    for (needle, label) in [
        ("claude", "Claude"),
        ("codex", "Codex"),
        ("opencode", "OpenCode"),
        ("neon-hub", "Neon Hub"),
        ("cursor", "Cursor"),
        ("grok", "Grok"),
        ("copilot", "Copilot"),
        ("hermes", "Hermes"),
        ("empryo", "Empryo"),
        ("antigravity", "Antigravity"),
        ("pi", "Pi"),
    ] {
        if lower == needle || lower.contains(needle) {
            return label.to_string();
        }
    }
    if agent.is_empty() {
        "terminal".to_string()
    } else {
        agent.to_string()
    }
}

/// This computer's open (running or sleeping) sessions, waiting ones first. Blocking: run it off
/// the runtime.
pub(super) fn list_sessions(state: &AppState) -> Result<Vec<SessionInfo>, String> {
    let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
    let server_id = state.metadata.server_id.as_str();
    let mut bells = Vec::new();
    let rows = list_sessions_in(&db, server_id, &mut bells)?;
    // An approval found on a screen is marked on its session, which is read again for it.
    if attention::look_at_screens(state, bells) {
        return list_sessions_in(&db, server_id, &mut Vec::new());
    }
    Ok(rows)
}

/// An open chat as [`open_chats`] lists it.
pub(crate) struct OpenChat {
    pub(crate) project_id: String,
    pub(crate) session_id: String,
    pub(crate) waits_on_user: bool,
    /// What it is and how it stands, in the words a call uses.
    pub(crate) said: Value,
}

/// This computer's open chats for the apps outside Ghostex (`outside_apps/look.rs`), waiting ones
/// first. Blocking.
pub(crate) fn open_chats(state: &AppState) -> Result<Vec<OpenChat>, String> {
    let rows = sorted(list_sessions(state)?);
    let said = |row: &SessionInfo| {
        let full = row.to_tool_value();
        let mut said = json!({ "chat": row.reference() });
        for key in [
            "title",
            "project",
            "agent",
            "state",
            "waitingOn",
            "waitingForYou",
            "questionCardOpen",
        ] {
            if let Some(value) = full.get(key) {
                said[key] = value.clone();
            }
        }
        said
    };
    Ok(rows
        .iter()
        .map(|row| OpenChat {
            project_id: row.project_id.clone(),
            session_id: row.session_id.clone(),
            waits_on_user: row.waits_on_user(),
            said: said(row),
        })
        .collect())
}

/// `bells` takes the sessions only a look at their screen can tell about.
fn list_sessions_in(
    db: &rusqlite::Connection,
    server_id: &str,
    bells: &mut Vec<attention::Bell>,
) -> Result<Vec<SessionInfo>, String> {
    let repository = DomainRepository::new(db, server_id);
    let projects: Vec<ProjectInfo> = project_rows(&repository)?;
    let sessions = repository
        .list_sessions_excluding_stopped(None)
        .map_err(|error| error.message)?;
    let thread_links = crate::coordinators::list_threads(db).map_err(|error| error.message)?;
    let orchestrators: std::collections::HashSet<String> =
        crate::coordinators::list_coordinators(db)
            .map_err(|error| error.message)?
            .iter()
            .map(|record| format!("{}:{}", record.project_id, record.session_id))
            .collect();
    let now = crate::presentation::now_iso();
    let mut rows: Vec<SessionInfo> = sessions
        .iter()
        .filter_map(|session| {
            let mut row = session_info(session, &projects, &now)?;
            if row.state == VoiceState::Sleeping && orchestrators.contains(&row.reference()) {
                (row.for_you.questions, row.for_you.needs_you) =
                    crate::coordinators::sleeping_asks(session);
            }
            row.for_you.approvals =
                crate::owner_asks::count_in(&(row.project_id.clone(), row.session_id.clone()));
            bells.extend(attention::name_bell(session, &mut row.shown));
            Some(row)
        })
        .collect();
    // A coordinator's dot adds its open cards, also while it sleeps; a v1 coordinator kept as a
    // silenced backup shows no dot at all (`insert_coordinator_presentation_payload` in
    // coordinators/presentation.rs).
    let cards = crate::coordinators::open_unsnoozed_ask_counts(db);
    let coordinators = rows
        .iter_mut()
        .filter(|row| orchestrators.contains(&row.reference()));
    for row in coordinators {
        let key = (row.project_id.clone(), row.session_id.clone());
        if crate::coordinators::is_v1_silenced(db, &key) {
            row.for_you = ForYou::default();
        } else {
            row.for_you.cards = cards.get(&key).copied().unwrap_or(0);
        }
    }
    Ok(nest_threads(rows, &thread_links, &orchestrators))
}

/// Waiting sessions first, then the most recently active.
pub(super) fn sorted(mut rows: Vec<SessionInfo>) -> Vec<SessionInfo> {
    rows.sort_by(|a, b| {
        a.order()
            .cmp(&b.order())
            .then_with(|| b.last_active_at.cmp(&a.last_active_at))
    });
    rows
}

/// One session row as gxserver stores it (and `/api/listSessions` answers it, on any computer),
/// with its spoken state; `None` when it is closed. `projects` are its computer's, for the name.
pub(super) fn session_info(
    session: &Value,
    projects: &[ProjectInfo],
    now: &str,
) -> Option<SessionInfo> {
    let project_id = text(session, "projectId");
    let session_id = text(session, "sessionId");
    if project_id.is_empty() || session_id.is_empty() {
        return None;
    }
    let thread = classify_thread_session(
        Some(session),
        ThreadProgress {
            resolved: false,
            has_run: true,
        },
        now,
        false,
    );
    let latest_questions = crate::session_chat_open_questions::latest_open_question_count(session)
        .unwrap_or_else(|| crate::session_chat_open_questions::open_question_count(session));
    let (state, waiting) = match thread {
        ThreadState::Working => (VoiceState::Working, None),
        // For the announcements a finished turn that left questions in its chat waits on the user
        // too (server/src/session_chat_open_questions/), but only for the questions of that turn:
        // questions from earlier turns are old, the user moved the session on after them. A record
        // from an older gxserver has no turn and counts them all, as before. What the call lists
        // counts every one (`ForYou`).
        ThreadState::Finished if latest_questions > 0 => (VoiceState::WaitingOnQuestion, None),
        ThreadState::Finished => (VoiceState::Finished, None),
        ThreadState::Sleeping => (VoiceState::Sleeping, None),
        ThreadState::Waiting => {
            let summary = thread_prompt(session).map(|prompt| Waiting {
                text: prompt.summary,
                approval: stored_approval(session),
            });
            if thread_needs_user_approval(session) {
                (VoiceState::WaitingOnApproval, summary)
            } else {
                (VoiceState::WaitingOnQuestion, summary)
            }
        }
        ThreadState::Closed | ThreadState::Done => return None,
    };
    let (questions, needs_you) = crate::presentation::unanswered_asks(session);
    let for_you = match state {
        VoiceState::Sleeping if crate::acp::session_is_non_cli(session) => ForYou {
            needs_you,
            ..Default::default()
        },
        VoiceState::Sleeping => ForYou::default(),
        _ => ForYou {
            questions,
            needs_you,
            ..Default::default()
        },
    };
    let shown = Shown {
        state: crate::session_approval::session_asks_permission(session, now)
            .then_some(VoiceState::WaitingOnApproval),
        attention: attention::attention(session, thread),
        turn_over: thread == ThreadState::Finished,
        question_card: !crate::autopilot::never_asks(session)
            && crate::session_approval::session_awaits_answer(session)
            && !crate::session_approval::session_holds_permission_card(session)
            && !crate::model_switch_question::writes_summary(session),
        muted: (projects.iter()).any(|project| project.project_id == project_id && project.muted),
    };
    let waiting = match shown.attention {
        Some(Attention::Blocked | Attention::NeedsALook) => blocked_state(session)
            .map(|(_, text)| Waiting {
                text,
                approval: None,
            })
            .or(waiting),
        _ => waiting,
    };
    let project = projects
        .iter()
        .find(|project| project.project_id == project_id)
        .map(|project| project.name.clone())
        .unwrap_or_default();
    let title = Some(text(session, "title"))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| "Untitled session".to_string());
    Some(SessionInfo {
        project_id,
        session_id,
        title,
        project,
        agent: agent_label(&text(session, "agentId")),
        state,
        waiting,
        last_active_at: text(session, "lastActiveAt"),
        turn_event: turn_event(session),
        has_chat: crate::session_chat_follower::session_chat_agent_for_session(session).is_some(),
        thread_of: None,
        threads: None,
        computer: None,
        for_you,
        shown,
    })
}

/// This computer's sessions (each orchestrator followed by its threads) and another computer's,
/// in one waiting-first list. An orchestrator keeps its threads right after it.
pub(super) fn merge(local: Vec<SessionInfo>, remote: Vec<SessionInfo>) -> Vec<SessionInfo> {
    let mut groups: Vec<Vec<SessionInfo>> = Vec::new();
    for row in local {
        match groups.last_mut() {
            Some(group) if row.thread_of.is_some() => group.push(row),
            _ => groups.push(vec![row]),
        }
    }
    groups.extend(remote.into_iter().map(|row| vec![row]));
    // Stable: this computer's rows keep their order among equals.
    groups.sort_by(|a, b| {
        a[0].order()
            .cmp(&b[0].order())
            .then_with(|| b[0].last_active_at.cmp(&a[0].last_active_at))
    });
    groups.into_iter().flatten().collect()
}

/// The rows waiting first, each open thread of an open orchestrator marked and right after that
/// orchestrator, in the same order among the threads. A thread whose orchestrator is not open
/// stays a top-level session, as in the sidebar.
fn nest_threads(
    rows: Vec<SessionInfo>,
    links: &[crate::coordinators::ThreadRecord],
    orchestrators: &std::collections::HashSet<String>,
) -> Vec<SessionInfo> {
    let titles: std::collections::HashMap<String, String> = rows
        .iter()
        .map(|row| (row.reference(), row.title.clone()))
        .collect();
    let marked = rows
        .into_iter()
        .map(|mut row| {
            let reference = row.reference();
            row.thread_of = links
                .iter()
                .find(|link| format!("{}:{}", link.project_id, link.session_id) == reference)
                .and_then(|link| {
                    let parent = format!(
                        "{}:{}",
                        link.coordinator_project_id, link.coordinator_session_id
                    );
                    let title = titles.get(&parent)?.clone();
                    (parent != reference).then(|| ThreadParent {
                        reference: parent,
                        title,
                        resolved: link.is_resolved(),
                    })
                });
            row
        })
        .collect();
    // Sorted once marked: a thread is listed by its own state (`shown_state`).
    let (mut threads, top): (Vec<SessionInfo>, Vec<SessionInfo>) = sorted(marked)
        .into_iter()
        .partition(|row| row.thread_of.is_some());
    let mut nested = Vec::with_capacity(top.len() + threads.len());
    for mut row in top {
        let reference = row.reference();
        let mine: Vec<SessionInfo> = {
            let (mine, rest): (Vec<_>, Vec<_>) = threads.into_iter().partition(|thread| {
                thread.thread_of.as_ref().map(|parent| &parent.reference) == Some(&reference)
            });
            threads = rest;
            mine
        };
        if orchestrators.contains(&reference) {
            row.threads = Some(mine.len());
        }
        nested.push(row);
        nested.extend(mine);
    }
    // Threads of an orchestrator that is itself a thread (rare) come last, still marked.
    nested.extend(threads);
    nested
}

fn turn_event(session: &Value) -> Option<String> {
    let activity = session.pointer("/runtimeSettings/agentActivity")?;
    if activity.get("attentionSource").and_then(Value::as_str)
        != Some(crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE)
    {
        return None;
    }
    activity
        .get("attentionEventId")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn project_rows(repository: &DomainRepository<'_>) -> Result<Vec<ProjectInfo>, String> {
    Ok(repository
        .list_projects()
        .map_err(|error| error.message)?
        .iter()
        .filter_map(project_info)
        .collect())
}

/// One project as gxserver stores it (and `/api/listProjects` answers it, on any computer).
pub(super) fn project_info(project: &Value) -> Option<ProjectInfo> {
    let project_id = text(project, "projectId");
    if project_id.is_empty() {
        return None;
    }
    let path = text(project, "path");
    let name = Some(text(project, "name"))
        .filter(|name| !name.is_empty())
        .or_else(|| {
            std::path::Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| project_id.clone());
    Some(ProjectInfo {
        project_id,
        name,
        path,
        computer: None,
        muted: crate::inbox_list::is_muted(project),
    })
}

pub(super) fn list_projects(state: &AppState) -> Result<Vec<ProjectInfo>, String> {
    let db = open_gxserver_database(&state.paths).map_err(|error| error.to_string())?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    project_rows(&repository)
}

/// One read of every open session here and on the connected computers, as the announcement
/// watcher hands it to every call (`Input::Sessions`).
#[derive(Clone, Debug, Default)]
pub(super) struct SessionsRead {
    pub(super) sessions: Vec<SessionInfo>,
    /// The connected computers that could not be read: their sessions are missing, not closed.
    pub(super) unavailable: Vec<Unavailable>,
}

/// Every open session on this computer and on the connected computers that answered, waiting ones
/// first.
pub(super) async fn list_sessions_async(state: &Arc<AppState>) -> Result<Vec<SessionInfo>, String> {
    Ok(list_everywhere_async(state).await?.sessions)
}

/// Every open session here and on the connected computers, and the computers that could not be
/// read (Agent access off, or not answering), with why.
#[crate::one_copy]
pub(super) async fn list_everywhere_async(state: &Arc<AppState>) -> Result<SessionsRead, String> {
    let local_state = state.clone();
    let (local, elsewhere) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            list_sessions(&local_state).map(|sessions| {
                (
                    sessions,
                    super::read_out::ReadOut::for_provider(&local_state.paths),
                )
            })
        }),
        computers::other_computers(state),
    );
    let (local, read_out) = local.map_err(|error| error.to_string())??;
    let mut sessions = merge(local, elsewhere.sessions);
    hide_approvals(&mut sessions, read_out);
    Ok(SessionsRead {
        sessions,
        unavailable: elsewhere.unavailable,
    })
}

/// The approval a session's stored card asks for, when its card is an approval.
fn stored_approval(session: &Value) -> Option<super::read_out::Approval> {
    let stored = crate::agents::session_chat_prompt_setting(session)?;
    match crate::session_chat::parse_stored_session_chat_prompt(&stored)? {
        crate::session_chat::SessionChatInteractivePrompt::Approval { tool, .. } => {
            Some(super::read_out::Approval::of_tool(&tool))
        }
        crate::session_chat::SessionChatInteractivePrompt::Question { .. } => None,
    }
}

/// Replaces what each session waits on with a description without content when it is an
/// approval the read-out settings keep from the provider.
///
/// CDXC:VoiceMode 2026-11-28 WHY: every row the voice agent gets passes here (this computer's and
/// the connected computers', for every tool result, briefing and the announcement watcher), so the
/// hook summary never reaches the provider under "omit" while the coordinator's own views, which
/// read the same summary from coordinators/state.rs, stay as they are.
fn hide_approvals(sessions: &mut [SessionInfo], read_out: super::read_out::ReadOut) {
    for waiting in sessions
        .iter_mut()
        .filter_map(|session| session.waiting.as_mut())
    {
        if let Some(approval) = &waiting.approval {
            if read_out.hides(approval.content) {
                waiting.text = approval.hidden_title(read_out);
            }
        }
    }
}

/// This computer's projects, then the connected computers'.
pub(super) async fn list_projects_async(state: &Arc<AppState>) -> Result<Vec<ProjectInfo>, String> {
    let local_state = state.clone();
    let (local, elsewhere) = tokio::join!(
        tokio::task::spawn_blocking(move || list_projects(&local_state)),
        computers::other_computers(state),
    );
    let mut projects = local.map_err(|error| error.to_string())??;
    projects.extend(elsewhere.projects);
    Ok(projects)
}

/// Words that say nothing about which session is meant ("the sidebar one").
const FILLER: &[&str] = &[
    "the", "a", "an", "one", "session", "sessions", "agent", "chat", "thread", "that", "this",
    "my", "on", "in", "of", "for", "about", "with", "to", "and", "is", "it", "thing", "task",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !FILLER.contains(word))
        .map(str::to_string)
        .collect()
}

/// How well `query` names a target described by `name` (its title) and `context` (its project and
/// agent): 0 when unrelated.
fn score(query: &str, name: &str, context: &str) -> u32 {
    let query_lower = query.trim().to_lowercase();
    let name_lower = name.to_lowercase();
    if query_lower.is_empty() {
        return 0;
    }
    if name_lower == query_lower {
        return 1000;
    }
    let query_words = words(query);
    if query_words.is_empty() {
        return 0;
    }
    let name_words = words(name);
    let context_words = words(context);
    let mut points = 0u32;
    let mut matched = 0usize;
    for word in &query_words {
        let in_name = name_words.iter().any(|candidate| {
            candidate == word
                || (word.len() >= 3 && candidate.starts_with(word.as_str()))
                || (candidate.len() >= 3 && word.starts_with(candidate.as_str()))
        });
        let in_context = context_words.iter().any(|candidate| candidate == word);
        if in_name {
            points += 100;
            matched += 1;
        } else if in_context {
            points += 40;
            matched += 1;
        }
    }
    if matched == 0 {
        return 0;
    }
    if name_lower.contains(&query_lower) {
        points += 150;
    }
    // Every word the user said matched: much stronger than a partial match.
    if matched == query_words.len() {
        points += 120;
    }
    points
}

/// Whether every word the user said (filler aside) is a word of `title`, or the start of one, as
/// `score` counts a name match: "the Discord one" for "Discord triage".
pub(super) fn title_has_every_word(title: &str, query: &str) -> bool {
    let query_words = words(query);
    let title_words = words(title);
    !query_words.is_empty()
        && query_words.iter().all(|word| {
            title_words.iter().any(|candidate| {
                candidate == word
                    || (word.len() >= 3 && candidate.starts_with(word.as_str()))
                    || (candidate.len() >= 3 && word.starts_with(candidate.as_str()))
            })
        })
}

pub(super) enum Match<T> {
    One(T),
    Ambiguous(Vec<T>),
    None,
}

/// The session `query` names: a `project:session` ref, a session id, or words of its title,
/// project or agent.
pub(super) fn match_session(sessions: &[SessionInfo], query: &str) -> Match<SessionInfo> {
    let trimmed = query.trim();
    // An exact ref first: two computers can hold the same project and session ids.
    if let Some(found) = sessions
        .iter()
        .find(|session| session.reference() == trimmed)
        .or_else(|| {
            // This computer's first, wherever the list puts it.
            sessions
                .iter()
                .filter(|session| {
                    session.session_id == trimmed
                        || trimmed.ends_with(&format!(":{}", session.reference()))
                })
                .min_by_key(|session| session.computer.is_some())
        })
    {
        return Match::One(found.clone());
    }
    let mut scored: Vec<(u32, SessionInfo)> = sessions
        .iter()
        .map(|session| {
            let context = format!(
                "{} {} {}",
                session.project,
                session.agent,
                computer_name(&session.computer)
            );
            (score(trimmed, &session.title, &context), session.clone())
        })
        .collect();
    // A name that fits top-level sessions and threads alike means a top-level one: the user names
    // a thread clearly when they want it. The threads go before `pick` cuts the candidates to
    // five, or many threads of one name leave a single top-level session standing, taken without
    // asking although another one fits too.
    let best = scored.iter().map(|(points, _)| *points).max().unwrap_or(0);
    let close = |points: u32| match best {
        1000.. => points >= 1000,
        _ => points > 0 && points + 60 > best,
    };
    let top =
        |(points, session): &(u32, SessionInfo)| close(*points) && session.thread_of.is_none();
    if scored.iter().any(top) {
        scored.retain(top);
    }
    pick(scored)
}

pub(super) fn match_project(projects: &[ProjectInfo], query: &str) -> Match<ProjectInfo> {
    let trimmed = query.trim();
    if let Some(found) = projects
        .iter()
        .find(|project| project.reference() == trimmed)
        .or_else(|| {
            projects
                .iter()
                .find(|project| project.project_id == trimmed)
        })
    {
        return Match::One(found.clone());
    }
    // A folder anywhere in the argument ("~/dev/_active/Ghostex", or the hint an ambiguity answer
    // gave) names the project exactly; this computer's comes first when another has the same
    // folder (an ambiguity answer names another computer's project by its ref).
    let home = std::env::var("HOME").unwrap_or_default();
    let folder = trimmed
        .split(|c: char| c.is_whitespace() || c == '"' || c == '(' || c == ')')
        .find(|part| part.starts_with('/') || part.starts_with("~/"))
        .map(|part| match part.strip_prefix('~') {
            Some(rest) if !home.is_empty() => format!("{home}{rest}"),
            _ => part.to_string(),
        })
        .map(|part| part.trim_end_matches('/').to_string());
    if let Some(folder) = folder {
        if let Some(found) = projects
            .iter()
            .find(|project| project.path.trim_end_matches('/') == folder)
        {
            return Match::One(found.clone());
        }
    }
    pick(
        projects
            .iter()
            .map(|project| {
                let context = format!("{} {}", project.path, computer_name(&project.computer));
                (score(trimmed, &project.name, &context), project.clone())
            })
            .collect(),
    )
}

fn computer_name(computer: &Option<Computer>) -> &str {
    computer
        .as_ref()
        .map_or("", |computer| computer.name.as_str())
}

/// The clear winner, or the close candidates when two score alike.
fn pick<T: Clone>(mut scored: Vec<(u32, T)>) -> Match<T> {
    scored.retain(|(points, _)| *points > 0);
    scored.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    match scored.as_slice() {
        [] => Match::None,
        [(_, only)] => Match::One(only.clone()),
        [(best, first), (second, _), ..] => {
            // Two exact names (two projects called "Ghostex") are a question, not a pick.
            if (*best >= 1000 && *second < 1000) || (*best < 1000 && *best >= second + 60) {
                Match::One(first.clone())
            } else {
                Match::Ambiguous(
                    scored
                        .iter()
                        .take_while(|(points, _)| *points + 60 > *best || *points >= 1000)
                        .take(5)
                        .map(|(_, item)| item.clone())
                        .collect(),
                )
            }
        }
    }
}
