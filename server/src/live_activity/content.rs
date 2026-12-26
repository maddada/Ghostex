//! The Live Activity's content, built here from the same per-session rows the phone reads (the mobile summary
//! rows, `ghostex_cli::sessions::mobile_summary_for_session`), by the same rules as the phone's
//! `apps/mobile/app/src/notifications/contentState.ts` and the agent names, artwork and tints of
//! `apps/mobile/app/src/contract/mobileSummary/agentIcons.ts`. The JSON is what the app's
//! `GhostexActivityContent` decodes.
//!
//! CDXC:Notifications 2026-11-11 WHY: While the phone is locked only a push keeps its banner current, and the
//! push must carry exactly what the app would have shown: counts, up to four rows, "+N more", and each row's
//! leading name by that phone's "Show session names" switch (off: the agent's name; on: the session's title,
//! or the agent's name for a session without one). That is the push titles' privacy rule
//! (`push::message`): no session title reaches a phone that keeps names off. No prompt, reply or tool text
//! is ever part of it.
//!
//! Beside the three-valued `state` and the `counts` an older phone decodes, each row carries its board status
//! (`status`, as the phone's `boardStatusOf` derives it) and the content the number of agents per board status
//! (`statusCounts`, finished ones apart from waiting ones), further rows (`moreAgents`) and, where `moreCount` cannot
//! say it, the number of counted sessions without a row (`hiddenCount`); an older phone ignores all four. A content that
//! has no room for the statuses and their counts goes out without any of the four. `approval`, `page`,
//! `staleComputers` and `lastKnown` stay the phone's own: an approval's request and command text come only from the
//! app's own approval data, the page from its pager, and the stale footer from the computers the phone itself reads.

use std::collections::{HashMap, HashSet};

use ghostex_gx_chat_core::transcript::screen_mask::mask_chat_text;
use serde_json::{json, Map, Value};

/// Four rows plus "+N more"; the rows after them go in `moreAgents`.
pub(crate) const MAX_ROWS: usize = 4;
/// A finished agent stays a row this long after it finished.
pub(crate) const FINISHED_ROW_MS: i64 = 120_000;
/// Names and projects are cut to this many characters.
const MAX_NAME_CHARS: usize = 64;
/// The content state stays well inside Apple's 4 KB push with the relay's own fields.
const CONTENT_BYTES_MAX: usize = 3_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowState {
    Waiting,
    Working,
    Finished,
}

impl RowState {
    fn wire(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Working => "working",
            Self::Finished => "finished",
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Waiting => 0,
            Self::Working => 1,
            Self::Finished => 2,
        }
    }
}

/// What the phone's Sessions list says of a session (its `BoardStatus`), most urgent first. `Finished`, which that
/// list shows as waiting, is apart from `Waiting` here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoardStatus {
    Approval,
    Question,
    Error,
    Waiting,
    Finished,
    Working,
    Idle,
}

impl BoardStatus {
    /// Every status, each at its own index; `statusCounts` lists the counted ones in this order.
    const ALL: [Self; 7] = [
        Self::Approval,
        Self::Question,
        Self::Error,
        Self::Waiting,
        Self::Finished,
        Self::Working,
        Self::Idle,
    ];

    /// Its key in `statusCounts` and a row's `status`.
    fn wire(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Question => "question",
            Self::Error => "error",
            Self::Waiting => "waiting",
            Self::Finished => "finished",
            Self::Working => "working",
            Self::Idle => "idle",
        }
    }
}

/// A row before it knows which phone it is for: both names, so each phone's switch picks one. The names and the project
/// are whole here, also in a remembered finish: `render` masks them in Broadcast mode and only then cuts them.
#[derive(Clone, Debug)]
pub(crate) struct Shown {
    /// The computer the session runs on (its server id) and its name.
    pub(crate) server_id: String,
    pub(crate) computer: String,
    pub(crate) session_id: String,
    pub(crate) agent_name: String,
    /// The session's title as the Sessions list shows it ('' for none).
    pub(crate) session_name: String,
    pub(crate) agent_icon: String,
    pub(crate) agent_tint: u32,
    pub(crate) project: String,
    pub(crate) state: RowState,
    /// None when no time is known for the state (only in `moreAgents`, where `startedAt` is then empty).
    pub(crate) started_at_ms: Option<i64>,
    pub(crate) finished_at_ms: Option<i64>,
    pub(crate) has_question: bool,
    /// `board_status_of`.
    pub(crate) status: BoardStatus,
    /// Working, waiting: the start; finished: the finish.
    sort_time: i64,
}

/// A working, waiting or recently finished agent; `shown` is None when it cannot have a row in `agents` (no start
/// time, or identifiers outside the deep link's pattern). Without `more` either, it counts in "+N more", an idle one only
/// for an older phone.
#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) state: RowState,
    /// `board_status_of`, also for a candidate without a row, so `statusCounts` counts it.
    pub(crate) status: BoardStatus,
    pub(crate) shown: Option<Shown>,
    /// Its row for `moreAgents` alone (`waiting_row`), only without `shown`.
    pub(crate) more: Option<Shown>,
    pub(crate) finished_at_ms: Option<i64>,
}

/// The finished events seen, by computer and session: each stays a row for its 2 minutes also once the
/// computer drops the session's attention (an acknowledgement on any device).
pub(crate) type FinishedMemory = HashMap<String, Candidate>;

/// One pass's candidates, the same for every phone; `render` makes one phone's content from them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Candidates {
    pub(crate) list: Vec<Candidate>,
    pub(crate) working: usize,
    pub(crate) waiting: usize,
    /// One key per working agent: its computer, its session and the start of its stint. A key the last pass
    /// did not have is a working stint that began.
    pub(crate) working_stints: HashSet<String>,
    /// When each computer's list was read (ms).
    pub(crate) read_at: HashMap<String, i64>,
    /// The computers with an agent on the banner (a working, waiting or recently finished candidate).
    pub(crate) shown_computers: HashSet<String>,
    /// Agents an older phone does not count although they wait for the user: at rest with an open question or an error,
    /// or finished with something the user must do (`finish_needs_user`). Each has only a `more` row and is in
    /// `statusCounts`, `moreAgents` and `hiddenCount` only.
    pub(crate) extra: Vec<Candidate>,
    /// Every agent per board status, indexed as `BoardStatus::ALL` (`statusCounts`): `list` and `extra`; idle stays 0.
    pub(crate) status_counts: [usize; BoardStatus::ALL.len()],
}

/// One computer's session list as the phone's summary carries it: this computer's, or a connected
/// computer's read over the connection to it.
pub(crate) struct Source<'a> {
    pub(crate) server_id: &'a str,
    /// Its name, which a row carries when the banner shows more than one computer.
    pub(crate) computer: &'a str,
    pub(crate) rows: &'a [Value],
    /// By session id, its coordinators' rows with what their boards add, which their `status` comes from. Empty for a
    /// connected computer: its boards are not in this computer's database.
    ///
    /// CDXC:Notifications 2026-12-23 WHY: They stay apart from `rows` because `rows` alone make what an older phone reads and what decides about a push. A coordinator's open cards in `rows` would change that phone's rows and send it pushes it does not get today.
    pub(crate) board_rows: &'a HashMap<String, Value>,
    pub(crate) launchers: &'a [Value],
    pub(crate) read_at: i64,
}

impl Candidate {
    /// Gives a remembered finish the status its session has now.
    fn set_status(&mut self, status: BoardStatus) {
        self.status = status;
        if let Some(shown) = self.shown.as_mut() {
            shown.status = status;
        }
    }
}

impl Candidates {
    pub(crate) fn active(&self) -> bool {
        self.working + self.waiting > 0
    }
}

/// One agent under its board status; idle is never counted (the phone's `countStatus`).
fn count_status(counts: &mut [usize; BoardStatus::ALL.len()], status: BoardStatus) {
    if status != BoardStatus::Idle {
        counts[status as usize] += 1;
    }
}

fn truncate(value: &str) -> String {
    value.chars().take(MAX_NAME_CHARS).collect()
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
}

fn first_non_empty<'a>(values: &[&'a str]) -> &'a str {
    values
        .iter()
        .copied()
        .find(|value| !value.is_empty())
        .unwrap_or("")
}

fn host_time(value: &str) -> Option<i64> {
    if value.is_empty() {
        return None;
    }
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The deep link's id pattern: printable ASCII, 1 to 64 characters.
fn routable(value: &str) -> bool {
    (1..=64).contains(&value.len()) && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

// ---------------------------------------------------------------------------------------------------------
// Agent names, artwork and tints (the phone's agentIcons.ts).
// ---------------------------------------------------------------------------------------------------------

/// Icon id, tint (0xRRGGBB) and the built-in name, as the phone's registry.
const AGENT_ICONS: &[(&str, u32, Option<&str>)] = &[
    ("amp-cli", 0xFFFFFF, Some("Amp CLI")),
    ("antigravity-cli", 0x749BFF, Some("Antigravity")),
    ("browser", 0x82B7FF, None),
    ("claude", 0xD97757, Some("Claude")),
    ("codebuddy", 0x72D6FF, Some("CodeBuddy")),
    ("cursor-cli", 0xEDECEC, Some("Cursor CLI")),
    ("codex", 0xFFFFFF, Some("Codex")),
    ("copilot", 0xFFFFFF, Some("Copilot")),
    ("dsh", 0x4D6BFE, Some("DeepSeek Harness")),
    ("empryo", 0x1FA31D, Some("Empryo")),
    ("factory-droid", 0xFF7A1A, Some("Factory Droid")),
    ("freebuff", 0xFFFFFF, Some("Freebuff")),
    ("grok-build", 0xFFFFFF, Some("Grok Build")),
    ("hermes-agent", 0xF3C46B, Some("Hermes Agent")),
    ("kiro", 0xA6E3FF, Some("Kiro CLI")),
    ("omp", 0xC8FF62, Some("OMP")),
    ("openclaude", 0xF0A68A, Some("OpenClaude")),
    ("opencode", 0x6D96C0, Some("OpenCode")),
    ("pi", 0xC8FF62, Some("Pi Agent")),
    ("qoder", 0xA991FF, Some("Qoder")),
    ("rovo-dev", 0x4FC3A1, Some("Rovo Dev")),
    ("zcode", 0xFFFFFF, Some("ZCode")),
    ("terminal", 0xFAFAFA, None),
];
const CLAUDE_CLOUD_TINT: u32 = 0xD67556;

/// Lowercased names and aliases to icon ids.
const AGENT_NAME_ALIASES: &[(&str, &str)] = &[
    ("codex", "codex"),
    ("codex cli", "codex"),
    ("claude", "claude"),
    ("claude code", "claude"),
    ("claude-cloud", "claude"),
    ("claude (cloud)", "claude"),
    ("openclaude", "openclaude"),
    ("open claude", "openclaude"),
    ("cursor", "cursor-cli"),
    ("cursor cli", "cursor-cli"),
    ("cursor agent", "cursor-cli"),
    ("cursor-agent", "cursor-cli"),
    ("pi", "pi"),
    ("pi agent", "pi"),
    ("π", "pi"),
    ("opencode", "opencode"),
    ("open code", "opencode"),
    // Neon Hub shows the logo of the CLI it runs (see `resolve_icon_id`).
    ("neon-hub", "opencode"),
    ("neon hub", "opencode"),
    ("copilot", "copilot"),
    ("github copilot", "copilot"),
    ("droid", "factory-droid"),
    ("factory droid", "factory-droid"),
    ("grok", "grok-build"),
    ("grok build", "grok-build"),
    ("antigravity", "antigravity-cli"),
    ("antigravity cli", "antigravity-cli"),
    ("agy", "antigravity-cli"),
    ("amp", "amp-cli"),
    ("amp cli", "amp-cli"),
    ("hermes", "hermes-agent"),
    ("hermes agent", "hermes-agent"),
    ("codebuddy", "codebuddy"),
    ("code buddy", "codebuddy"),
    ("kiro", "kiro"),
    ("omp", "omp"),
    ("oh my pi", "omp"),
    ("qoder", "qoder"),
    ("rovo", "rovo-dev"),
    ("rovo dev", "rovo-dev"),
    ("rovo-dev", "rovo-dev"),
    ("zcode", "zcode"),
    ("zcode-cli", "zcode"),
    ("z code", "zcode"),
    ("freebuff", "freebuff"),
    ("dsh", "dsh"),
    ("dsh-tui", "dsh"),
    ("deepseek", "dsh"),
    ("deepseek harness", "dsh"),
    ("browser", "browser"),
];

fn known_icon(value: &str) -> Option<&'static str> {
    AGENT_ICONS
        .iter()
        .find(|(id, _, _)| *id == value)
        .map(|(id, _, _)| *id)
}

fn alias(value: &str) -> Option<&'static str> {
    AGENT_NAME_ALIASES
        .iter()
        .find(|(name, _)| *name == value)
        .map(|(_, id)| *id)
}

pub(crate) fn resolve_icon_id(agent_icon: &str, agent_name: &str) -> &'static str {
    let icon = agent_icon.trim().to_lowercase();
    // The installed iPhone extension has no Neon artwork, so Neon Hub shows the logo of the CLI it
    // runs, as the phone does itself (`liveActivityArt` in its src/notifications/contentState.ts).
    if icon == ghostex_gx_protocol::agent_presets::NEON_HUB_ICON {
        return ghostex_gx_protocol::agent_presets::NEON_HUB_FAMILY;
    }
    if !icon.is_empty() {
        if let Some(id) = known_icon(&icon).or_else(|| alias(&icon)) {
            return id;
        }
    }
    let name = agent_name.trim().to_lowercase();
    if !name.is_empty() {
        if let Some(id) = alias(&name).or_else(|| known_icon(&name)) {
            return id;
        }
    }
    "terminal"
}

/// The artwork id: the icon id, except the Claude (cloud) agent's orange cloud.
pub(crate) fn resolve_art_id(agent_icon: &str, agent_name: &str) -> &'static str {
    let icon = agent_icon.trim().to_lowercase();
    let name = agent_name.trim().to_lowercase();
    if icon == "claude-cloud"
        || (icon.is_empty() && (name == "claude-cloud" || name == "claude (cloud)"))
    {
        return "claude-cloud";
    }
    resolve_icon_id(agent_icon, agent_name)
}

pub(crate) fn art_tint(art_id: &str) -> u32 {
    if art_id == "claude-cloud" {
        return CLAUDE_CLOUD_TINT;
    }
    AGENT_ICONS
        .iter()
        .find(|(id, _, _)| *id == art_id)
        .map(|(_, tint, _)| *tint)
        .unwrap_or(0xFAFAFA)
}

fn is_custom_agent_id(value: &str) -> bool {
    value.trim().to_lowercase().starts_with("custom-")
}

fn icon_name(icon: &str) -> Option<&'static str> {
    AGENT_ICONS
        .iter()
        .find(|(id, _, _)| *id == icon)
        .and_then(|(_, _, name)| *name)
}

/// A built-in agent's id as the app names it ("claude" is "Claude"); any other name as it is.
fn built_in_agent_name(name: &str) -> String {
    let id = name.to_lowercase();
    if name != id || id == "claude-cloud" || id == "claude (cloud)" {
        return name.to_string();
    }
    if ghostex_gx_protocol::agent_presets::is_neon_hub(&id) {
        return ghostex_gx_protocol::agent_presets::NEON_HUB_NAME.to_string();
    }
    known_icon(&id)
        .or_else(|| alias(&id))
        .and_then(icon_name)
        .map(str::to_string)
        .unwrap_or_else(|| name.to_string())
}

/// The name a row shows for a session's agent: its launcher's name, else the session's own agent name or id
/// (a built-in id as the app names it), else its base agent's; '' for a plain terminal.
pub(crate) fn session_agent_name(row: &Value, launchers: &[Value]) -> String {
    let agent = text(row, "agent");
    let agent_name = text(row, "agentName");
    let launcher_name = launchers
        .iter()
        .find(|launcher| text(launcher, "agentId") == agent && !agent.is_empty())
        .map(|launcher| text(launcher, "name"))
        .unwrap_or("");
    if !launcher_name.is_empty() && !is_custom_agent_id(launcher_name) {
        return launcher_name.to_string();
    }
    if let Some(named) = [agent_name, agent]
        .into_iter()
        .find(|name| !name.is_empty() && !is_custom_agent_id(name))
    {
        return built_in_agent_name(named);
    }
    if agent.is_empty() && agent_name.is_empty() {
        return String::new();
    }
    let icon = resolve_icon_id(text(row, "agentIcon"), "");
    let base = launchers.iter().find(|launcher| {
        let id = text(launcher, "agentId");
        !is_custom_agent_id(id) && resolve_icon_id(text(launcher, "icon"), id) == icon
    });
    base.map(|launcher| text(launcher, "name"))
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| icon_name(icon).map(str::to_string))
        .unwrap_or_else(|| "Agent".to_string())
}

// ---------------------------------------------------------------------------------------------------------
// Candidates and content (the phone's contentState.ts).
// ---------------------------------------------------------------------------------------------------------

fn flag(row: &Value, key: &str) -> bool {
    row.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// An open question card or a counted question (the phone's `hasQuestion`); `awaitingAnswer` counts: this
/// computer announces it.
fn has_question(row: &Value) -> bool {
    let pending_questions = row
        .get("pendingQuestionCount")
        .and_then(Value::as_f64)
        .filter(|count| count.is_finite())
        .unwrap_or(0.0);
    pending_questions >= 1.0 || flag(row, "awaitingAnswer")
}

/// Whether the session's attention says that its agent finished, not that it waits for the user.
fn attention_finished(row: &Value) -> bool {
    row.get("attention")
        .is_some_and(|attention| text(attention, "kind") == "finished")
}

/// A coordinator's thread, a coordinator under another coordinator included.
fn is_worker_thread(row: &Value) -> bool {
    !text(row, "coordinatorSessionId").is_empty()
        || text(row, "coordinatorRole") == "thread"
        || flag(row, "startedByCoordinator")
}

/// Whether a finished turn still waits for the user: its last message ends with a Blocked or Needs you section. A
/// coordinator's thread hands that message to its coordinator.
fn finish_needs_user(row: &Value) -> bool {
    !is_worker_thread(row)
        && row
            .get("attention")
            .is_some_and(|attention| flag(attention, "handoverNeedsYou"))
}

/// The board status of a mobile session row (the phone's `boardStatusOf`): the session
/// row's dot (`rowActivityIndicator`) plus the question indicator. An approval wait wins; then a question; a quota
/// wait shows no dot (idle); the program's reported error while in attention, or a blocked session, is `Error`; then
/// working; attention is `Waiting`, or `Finished` for a finished turn that needs nothing; anything else is `Idle`.
fn board_status_of(row: &Value) -> BoardStatus {
    if flag(row, "awaitingApproval") {
        return BoardStatus::Approval;
    }
    if has_question(row) {
        return BoardStatus::Question;
    }
    let quota_wait = text(row, "quotaWaitState");
    if quota_wait == "waiting" {
        return BoardStatus::Idle;
    }
    let activity = text(row, "activity");
    let program_failed = row
        .get("programStatus")
        .filter(|status| status.is_object())
        .is_some_and(|status| {
            status.get("governs") == Some(&Value::Bool(true)) && text(status, "state") == "error"
        });
    let blocked = !text(row, "blockedSince").is_empty() || quota_wait == "blocked";
    if (program_failed && activity == "attention") || blocked {
        return BoardStatus::Error;
    }
    match activity {
        "working" => BoardStatus::Working,
        "attention" if attention_finished(row) && !finish_needs_user(row) => BoardStatus::Finished,
        "attention" => BoardStatus::Waiting,
        _ => BoardStatus::Idle,
    }
}

/// An agent session's row in `state` since `started` (ms; None: no time is known), or None with an id outside the deep
/// link's pattern. `collect_candidates` adds the computer.
fn shown_of(
    row: &Value,
    agent_name: &str,
    status: BoardStatus,
    state: RowState,
    started: Option<i64>,
    finished: Option<i64>,
) -> Option<Shown> {
    let session_id = text(row, "sessionId");
    if !routable(session_id) {
        return None;
    }
    let art = resolve_art_id(
        text(row, "agentIcon"),
        first_non_empty(&[text(row, "agentName"), text(row, "agent")]),
    );
    let session_name = first_non_empty(&[text(row, "displayTitle"), text(row, "title")]);
    let project = first_non_empty(&[text(row, "projectName"), text(row, "groupTitle")]);
    Some(Shown {
        server_id: String::new(),
        computer: String::new(),
        session_id: session_id.to_string(),
        agent_name: agent_name.to_string(),
        session_name: session_name.to_string(),
        agent_icon: art.to_string(),
        agent_tint: art_tint(art),
        project: project.to_string(),
        state,
        started_at_ms: started,
        finished_at_ms: finished,
        has_question: state == RowState::Waiting && has_question(row),
        status,
        sort_time: finished.or(started).unwrap_or(i64::MAX),
    })
}

/// The row in `moreAgents` of an agent that waits for the user in `status` and has no other row. `row` is the one
/// `status` comes from.
///
/// Its time is that of its attention; an error's is `blockedSince` once 2 minutes have passed since the finish. Without
/// any, the row has no time, except a wait after a finish, which then has no row.
fn waiting_row(row: &Value, agent_name: &str, status: BoardStatus, now: i64) -> Option<Shown> {
    let entered = row
        .get("attention")
        .and_then(|attention| host_time(text(attention, "enteredAt")));
    let since = match status {
        BoardStatus::Waiting => Some(entered?),
        BoardStatus::Error if entered.is_none_or(|at| now - at >= FINISHED_ROW_MS) => {
            host_time(text(row, "blockedSince")).or(entered)
        }
        _ => entered,
    };
    shown_of(row, agent_name, status, RowState::Waiting, since, None)
}

/// The candidate a mobile session row makes at `now` (ms), or None (not an agent, idle, or a finish older
/// than 2 minutes). `status` is its session's board status.
pub(crate) fn candidate_for(
    row: &Value,
    agent_name: &str,
    status: BoardStatus,
    now: i64,
) -> Option<Candidate> {
    if agent_name.is_empty() {
        return None;
    }
    let activity = text(row, "activity");
    let attention = row.get("attention").filter(|value| value.is_object());
    let attention_text = |key: &str| attention.map(|value| text(value, key)).unwrap_or("");
    let in_attention = activity == "attention";
    let awaiting_approval = flag(row, "awaitingApproval");
    let waits_on_user = awaiting_approval || has_question(row);
    let found = |state: RowState, started: Option<i64>, finished: Option<i64>| {
        let shown = shown_of(row, agent_name, status, state, started, finished);
        Candidate {
            state,
            status,
            // An older phone reads no row without its start.
            shown: shown.filter(|shown| shown.started_at_ms.is_some()),
            more: None,
            finished_at_ms: finished,
        }
    };
    let attention_suppressed = attention
        .and_then(|value| value.get("alerts"))
        .and_then(Value::as_bool)
        == Some(false);

    if in_attention && attention_finished(row) && !waits_on_user {
        if is_worker_thread(row) || attention_suppressed {
            return None;
        }
        let finished_at = host_time(attention_text("enteredAt"))?;
        if now - finished_at >= FINISHED_ROW_MS {
            return None;
        }
        let work_start =
            host_time(attention_text("workingStartedAt")).filter(|started| *started <= finished_at);
        return Some(found(RowState::Finished, work_start, Some(finished_at)));
    }
    if in_attention || awaiting_approval {
        let since = host_time(attention_text("enteredAt"));
        return Some(found(RowState::Waiting, since, None));
    }
    if activity == "working" {
        let since = host_time(text(row, "workingStartedAt"));
        return Some(found(RowState::Working, since, None));
    }
    None
}

/// Every candidate over the computers' rows at `now`, with the finished ones `memory` keeps (updated here; a
/// computer not read this pass keeps its remembered finishes out, as the phone does).
pub(crate) fn collect_candidates(
    sources: &[Source<'_>],
    now: i64,
    memory: &mut FinishedMemory,
) -> Candidates {
    let mut candidates = Candidates::default();
    memory.retain(|_, candidate| {
        candidate
            .finished_at_ms
            .is_some_and(|finished| now - finished < FINISHED_ROW_MS)
    });
    // Whatever a finish waited for, once read it is only a finish. One still unread, and one whose session still asks or
    // is blocked, gets its status anew from its row below. A usage-limit wait stays the idle it is.
    for candidate in memory.values_mut() {
        if candidate.status != BoardStatus::Idle {
            candidate.set_status(BoardStatus::Finished);
            candidate.more = None;
        }
    }
    for source in sources {
        candidates
            .read_at
            .insert(source.server_id.to_string(), source.read_at);
        for row in source.rows {
            let session_id = text(row, "sessionId");
            if session_id.is_empty() {
                continue;
            }
            let key = format!("{}\n{session_id}", source.server_id);
            let board_row = source.board_rows.get(session_id).unwrap_or(row);
            let agent_name = session_agent_name(row, source.launchers);
            let status = board_status_of(board_row);
            let here = |shown: Shown| Shown {
                server_id: source.server_id.to_string(),
                computer: source.computer.to_string(),
                ..shown
            };
            let waiting = || waiting_row(board_row, &agent_name, status, now).map(here);
            let candidate = candidate_for(row, &agent_name, status, now).map(|candidate| {
                let shown = candidate.shown.map(here);
                let asks = matches!(status, BoardStatus::Approval | BoardStatus::Question);
                let more = if asks && shown.is_none() {
                    waiting()
                } else {
                    None
                };
                Candidate {
                    shown,
                    more,
                    ..candidate
                }
            });
            if let Some(candidate) = candidate
                .as_ref()
                .filter(|candidate| candidate.state == RowState::Finished)
            {
                memory.insert(key, candidate.clone());
                continue;
            }
            // Working, waiting or in another attention: a finish remembered for this session is over.
            if candidate.is_some() || text(row, "activity") == "attention" {
                memory.remove(&key);
            }
            let Some(candidate) = candidate else {
                // A finished agent counts only as a candidate, for its 2 minutes.
                let waits = matches!(
                    status,
                    BoardStatus::Question | BoardStatus::Error | BoardStatus::Waiting
                );
                if !waits || agent_name.is_empty() {
                    continue;
                }
                if let Some(finish) = memory.get_mut(&key) {
                    // Its finish is still on the banner, so that one row says it and it counts once.
                    finish.set_status(status);
                    if finish.shown.is_none() {
                        finish.more = waiting();
                    }
                    continue;
                }
                candidates.extra.push(Candidate {
                    state: RowState::Waiting,
                    status,
                    shown: None,
                    more: waiting(),
                    finished_at_ms: None,
                });
                continue;
            };
            match candidate.state {
                RowState::Working => {
                    candidates.working += 1;
                    candidates
                        .working_stints
                        .insert(format!("{key}\n{}", text(row, "workingStartedAt")));
                }
                RowState::Waiting => candidates.waiting += 1,
                RowState::Finished => {}
            }
            candidates
                .shown_computers
                .insert(source.server_id.to_string());
            candidates.list.push(candidate);
        }
    }
    for (key, candidate) in memory.iter() {
        let server_id = key.split('\n').next().unwrap_or_default();
        if candidates.read_at.contains_key(server_id) {
            candidates.shown_computers.insert(server_id.to_string());
            candidates.list.push(candidate.clone());
        }
    }
    for candidate in candidates.list.iter().chain(&candidates.extra) {
        count_status(&mut candidates.status_counts, candidate.status);
    }
    candidates
}

/// The data time: when the oldest list with an agent on the banner was read; with none, the newest read;
/// `now` when nothing was read (the phone's `dataTimeOf`).
fn data_time(candidates: &Candidates, now: i64) -> i64 {
    let shown = candidates
        .read_at
        .iter()
        .filter(|(server_id, _)| candidates.shown_computers.contains(*server_id))
        .map(|(_, at)| *at)
        .min();
    shown
        .or_else(|| candidates.read_at.values().copied().max())
        .unwrap_or(now)
}

fn compare(a: &Shown, b: &Shown) -> std::cmp::Ordering {
    a.state
        .rank()
        .cmp(&b.state.rank())
        .then_with(|| {
            if a.state == RowState::Finished {
                b.sort_time.cmp(&a.sort_time)
            } else {
                a.sort_time.cmp(&b.sort_time)
            }
        })
        .then_with(|| a.session_id.cmp(&b.session_id))
        .then_with(|| a.server_id.cmp(&b.server_id))
}

/// One phone's content. `target` gives the id that phone uses for a computer (its rows open sessions through
/// it): this computer's is the phone's registration id, another computer's is what the phone said it calls
/// it, and a computer the phone does not know gets '' (a tap then opens the app). `show_session_names` is the
/// phone's switch. A row names its computer (`computer`) when the banner shows more than one; the app's own
/// builder has no such field yet, and an app that does not read it draws the row as before.
///
/// `broadcast_mode` masks the private values in names and projects, once `tray::register_known_values` has registered
/// this computer's.
///
/// CDXC:ScreenshotMode 2026-12-23 WHY: The names are masked before they are cut to `MAX_NAME_CHARS`: a value that the cut splits, such as `alice@exam`, is no longer recognized as one and would reach the lock screen. They are read as the chat reads its text, because Markdown in a title can split a value too (`**Password:** abc123`). Computer names stay, as everywhere in Broadcast mode.
pub(crate) fn render(
    candidates: &Candidates,
    target: &dyn Fn(&str) -> Option<String>,
    show_session_names: bool,
    hide_project_names: bool,
    broadcast_mode: bool,
    now: i64,
) -> Value {
    let named = |name: &str| {
        if broadcast_mode {
            truncate(&mask_chat_text(name))
        } else {
            truncate(name)
        }
    };
    let mut shown: Vec<&Shown> = candidates
        .list
        .iter()
        .filter_map(|candidate| candidate.shown.as_ref())
        .collect();
    shown.sort_by(|a, b| compare(a, b));
    let several = candidates.shown_computers.len() > 1;
    let row_of = |shown: &Shown, several: bool| {
        let leading = if show_session_names && !shown.session_name.is_empty() {
            &shown.session_name
        } else {
            &shown.agent_name
        };
        let machine_id = target(&shown.server_id)
            .filter(|id| routable(id))
            .unwrap_or_default();
        let mut row = Map::new();
        row.insert(
            "target".into(),
            json!({ "machineId": machine_id, "sessionId": shown.session_id }),
        );
        row.insert("agentName".into(), json!(named(leading)));
        row.insert("agentIcon".into(), json!(shown.agent_icon));
        row.insert("agentTint".into(), json!(shown.agent_tint));
        row.insert(
            "project".into(),
            json!(if hide_project_names {
                String::new()
            } else {
                named(&shown.project)
            }),
        );
        if several {
            row.insert("computer".into(), json!(truncate(&shown.computer)));
        }
        row.insert("state".into(), json!(shown.state.wire()));
        row.insert(
            "startedAt".into(),
            json!(shown.started_at_ms.map(iso).unwrap_or_default()),
        );
        if let Some(finished) = shown.finished_at_ms {
            row.insert("finishedAt".into(), json!(iso(finished)));
            row.insert("expiresAt".into(), json!(iso(finished + FINISHED_ROW_MS)));
        }
        if shown.has_question {
            row.insert("hasQuestion".into(), json!(true));
        }
        Value::Object(row)
    };
    let agents: Vec<Value> = shown
        .iter()
        .take(MAX_ROWS)
        .map(|shown| row_of(shown, several))
        .collect();
    let content = fit(json!({
        "updatedAt": iso(data_time(candidates, now)),
        "counts": { "working": candidates.working, "waiting": candidates.waiting },
        "moreCount": candidates.list.len() - agents.len(),
        "agents": agents,
    }));
    let content = with_board_statuses(content, &shown, candidates);

    // The rows an older phone never gets. Their computers count only for themselves: its own rows stay as they were.
    // An agent that only waits for its usage limit has none: the phone draws no idle row.
    let only_more: Vec<&Shown> = candidates
        .list
        .iter()
        .chain(&candidates.extra)
        .filter_map(|candidate| candidate.more.as_ref())
        .collect();
    let several_with_more = only_more
        .iter()
        .map(|shown| &shown.server_id)
        .chain(&candidates.shown_computers)
        .collect::<HashSet<_>>()
        .len()
        > 1;
    let in_agents = content["agents"].as_array().map_or(0, Vec::len);
    let mut rest: Vec<(&Shown, bool)> = shown
        .iter()
        .skip(in_agents)
        .filter(|shown| shown.status != BoardStatus::Idle)
        .map(|shown| (*shown, several))
        .chain(only_more.iter().map(|shown| (*shown, several_with_more)))
        .collect();
    rest.sort_by(|(a, _), (b, _)| {
        let urgency = |shown: &Shown| (shown.status as usize, shown.started_at_ms.is_none());
        urgency(a).cmp(&urgency(b)).then_with(|| compare(a, b))
    });
    let rest = rest
        .into_iter()
        .map(|(shown, several)| (shown.status, row_of(shown, several)))
        .collect();
    with_more_rows(content, rest)
}

/// Drops rows from the end into "+N more" until the content fits (the app does the same for its own).
fn fit(mut content: Value) -> Value {
    while content.to_string().len() > CONTENT_BYTES_MAX {
        let Some(agents) = content["agents"].as_array_mut() else {
            break;
        };
        if agents.pop().is_none() {
            break;
        }
        let more = content["moreCount"].as_u64().unwrap_or(0) + 1;
        content["moreCount"] = json!(more);
    }
    content
}

/// The fitted `content` with each row's `status`, the `statusCounts` and, where `moreCount` counts other sessions than
/// they do, the `hiddenCount`, or as it was when they do not fit. `moreCount` lacks the `extra` agents and has those that
/// only wait for their usage limit, which are idle; it stays so, or an older phone would show another number.
///
/// CDXC:Notifications 2026-12-22 WHY: They come only after `fit`, and only all together. Fitted with them, a large content would drop rows an older phone shows; with only some of them, a phone's header and rows would disagree.
fn with_board_statuses(content: Value, shown: &[&Shown], candidates: &Candidates) -> Value {
    let mut full = content.clone();
    let list = candidates.list.iter();
    let mut idle_without_row = list.filter(|it| it.status == BoardStatus::Idle).count();
    let rows = full["agents"].as_array_mut().into_iter().flatten();
    for (row, shown) in rows.zip(shown) {
        row["status"] = json!(shown.status.wire());
        idle_without_row -= usize::from(shown.status == BoardStatus::Idle);
    }
    full["statusCounts"] = BoardStatus::ALL
        .iter()
        .map(|status| (status.wire(), candidates.status_counts[*status as usize]))
        .filter(|(_, count)| *count > 0)
        .map(|(status, count)| (status.to_string(), json!(count)))
        .collect::<Map<String, Value>>()
        .into();
    if idle_without_row > 0 || !candidates.extra.is_empty() {
        let more = full["moreCount"].as_u64().unwrap_or(0) as usize;
        full["hiddenCount"] = json!(more + candidates.extra.len() - idle_without_row);
    }
    if full.to_string().len() > CONTENT_BYTES_MAX {
        return content;
    }
    full
}

/// The `content` with the counted sessions that are not in `agents` in `moreAgents`, as many as the budget holds, each
/// with its `status`. `rest` are their rows, the most urgent first. `moreCount` counts these sessions too: a phone that
/// reads `moreAgents` takes them off, unless `hiddenCount` says how many have no row. A content without its statuses
/// gets none, so that a phone's header and rows agree.
///
/// CDXC:Notifications 2026-12-22 WHY: They have a field of their own because an older phone draws every row in `agents` and has room for four. The most urgent come first: in the order of `agents` a new approval stands behind every older wait and would be the first one left out.
fn with_more_rows(mut content: Value, rest: Vec<(BoardStatus, Value)>) -> Value {
    if content.get("statusCounts").is_none() {
        return content;
    }
    let hidden = content["hiddenCount"].as_u64().map(|count| count as usize);
    // The bytes that `hiddenCount` gives back once `rows` of these sessions have a row ("10" becomes "9").
    let given_back = |rows: usize| {
        let digits = |count: usize| count.to_string().len();
        hidden.map_or(0, |hidden| digits(hidden) - digits(hidden - rows))
    };
    let mut used = content.to_string().len() + r#","moreAgents":[]"#.len();
    let mut more = Vec::new();
    for (status, mut row) in rest {
        row["status"] = json!(status.wire());
        let bytes = row.to_string().len() + usize::from(!more.is_empty());
        if used + bytes - given_back(more.len() + 1) > CONTENT_BYTES_MAX {
            continue;
        }
        used += bytes;
        more.push(row);
    }
    if let Some(hidden) = hidden {
        content["hiddenCount"] = json!(hidden - more.len());
    }
    if !more.is_empty() {
        content["moreAgents"] = more.into();
    }
    content
}

/// The content without its data time, to tell a change from a newer read of the same content.
///
/// CDXC:Notifications 2026-12-22 WHY: The fields an older phone does not read are left out too. Counted as a change, they would send that phone urgent pushes that show nothing new and use up iOS's budget for them. They arrive with the next push that changes something it reads, or with the keep-alive.
pub(crate) fn shape_of(content: &Value) -> String {
    let mut shape = content.clone();
    if let Some(map) = shape.as_object_mut() {
        map.remove("updatedAt");
        map.remove("statusCounts");
        map.remove("moreAgents");
        map.remove("hiddenCount");
    }
    let rows = shape.get_mut("agents").and_then(Value::as_array_mut);
    for row in rows.into_iter().flatten() {
        if let Some(row) = row.as_object_mut() {
            row.remove("status");
        }
    }
    shape.to_string()
}

#[cfg(test)]
mod neon_hub_tests {
    use super::*;

    #[test]
    fn neon_hub_has_its_name_and_the_word_neon_is_no_agent() {
        for (icon, name) in [
            ("neon", ""),
            ("neon-hub", ""),
            ("", "neon-hub"),
            ("", "Neon Hub"),
        ] {
            assert_eq!(resolve_icon_id(icon, name), "opencode", "{icon} {name}");
        }
        assert_eq!(resolve_icon_id("", "Neon"), "terminal");
        assert_eq!(
            resolve_icon_id("antigravity-cli", "Neon"),
            "antigravity-cli"
        );
        let shown = |row: Value| session_agent_name(&row, &[]);
        assert_eq!(shown(json!({ "agent": "neon-hub" })), "Neon Hub");
        assert_eq!(
            shown(
                json!({ "agent": "antigravity", "agentName": "neon", "agentIcon": "antigravity-cli" })
            ),
            "neon"
        );
    }
}
