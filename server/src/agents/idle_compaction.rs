//! Idle compaction for the agents that can compact a chat but never do it to an idle one:
//! Antigravity, OpenCode, Grok, and Claude Code in a Native chat. Which sessions qualify and when; the pass that sends the
//! command is server/src/server/session_idle_compaction_sweep.rs.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION:
//! GitHub #892 ("Can we get the auto compaction settings that are working for Claude Code also for the other agents? Antigravity, Copilot, OpenCode, and Grok could all use it"), which the user answered: "For Claude Code, Ghostex switches on Claude's own idle compaction. We'll do the same for Antigravity, Copilot, OpenCode and Grok, for each one that can compact a chat".
//! User (Q281, shipping the three switches, 2026-11-30): "i want this for native chats not just terminal based". A chat is compacted on either interface: a Native chat takes the command through its channel, a Terminal-based one has it typed into its terminal app (OpenCode's through OpenCode's own service).
//! CDXC:AgentProviders 2026-11-30 WHY:
//! Claude Code compacts an idle chat itself and Ghostex only sets that feature (claude_idle_compaction.rs). None of these CLIs has one (checked on agy 1.5.20, opencode 2.4.2, grok 1.0.92 and Copilot CLI 1.0.117, in their help, bundled docs and public docs: each compacts only on its command or when its context window fills), so here Ghostex sends the agent's own compact command: `/compact` to Antigravity and Grok (their terminal app and their Native interface both run it), and to OpenCode, where Ghostex turns it into OpenCode's compact request. Each agent's row in Settings > Agents has a Compact idle chats switch, on by default as Claude's is, and the size is the one Compact chats above every agent shares (server/src/carry_on_compaction.rs, Q3239).
//! Copilot has a `/compact` too but gets no switch: Ghostex has no reading of a Copilot chat's size (its footer names only the model and mode, and its session log records token counts only around Copilot's own compactions), so "at or above Compact chats above" cannot be decided for it.
//! A chat is compacted once it has been idle 25 minutes and not after 30, counted from the end of its last turn (`IdleClock`). No provider behind these agents publishes one prompt cache life, and Ghostex already counts 30 minutes for agents other than Claude (packages/gx-chat-core/src/composer/compact_prompt.rs), so the compaction starts while that cache is still counted warm and reads the conversation at the cached price. After 30 minutes it would re-read the whole chat at full price for a user who may not come back, which is the cost the feature exists to avoid; Claude Code likewise never compacts an idle chat once its cache is gone.
//! A chat is compacted once per size reading: the send leaves `idleCompactionSentAt` on the session, and it comes off when the size reads below Compact chats above again. Antigravity's size comes from its last model step, so it still reads large after the compaction until the next message; without the mark the chat would be compacted again every time it sat idle.
//! CDXC:AgentProviders 2026-12-16 WHY:
//! GitHub #1697: Claude Code's own idle compaction never ran in a Native Claude chat (0 of 165 idle gaps above the size over three weeks, against 37 of 76 while the same chats were Terminal-based; in 139 of 147 the same Claude process was still there after the gap). A Native chat runs Claude Code in stream-json print mode (acp/driver_claude/), and Claude arms its idle timer only in its interactive app. So Ghostex compacts a Native Claude chat itself, under the same Claude Code switch and size (`claudeIdleCompaction`, `claudeCodeIdleCompactAbove`), and only on a 1-hour prompt cache as Claude would: due 52 minutes after its last turn ended and not after 58, so the compaction reads the conversation while the cache is still warm. A Terminal-based Claude chat keeps Claude Code's own timer, and a coordinator keeps its own compaction (server/src/server/coordinator_compaction.rs).
//! SEE-ALSO: packages/settings-catalog/src/data/defaults.rs (the three keys), apps/desktop/src/app/window/settings_modal/tabs/agents/idle_compaction.rs (the rows), server/src/zmx/endpoint.rs and server/src/server/session_auto_sleep_sweep.rs (automatic sleeps wait for it).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use ghostex_settings_catalog::J;

use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;

/// Minutes a chat sits idle before it is compacted.
const IDLE_MINUTES: i64 = 25;
/// Minutes of idle after which a chat is no longer compacted: its prompt cache is counted gone.
const TOO_LATE_MINUTES: i64 = 30;
/// The same two times for a Native Claude chat on its 1-hour prompt cache (Claude Code's own
/// compacts at about 54 minutes).
const CLAUDE_IDLE_MINUTES: i64 = 52;
const CLAUDE_TOO_LATE_MINUTES: i64 = 58;
/// Minutes an automatic sleep waits after the command was sent.
const AFTER_SEND_MINUTES: i64 = 5;
/// Minutes before its compaction is due that a sleeping chat's agent is started: one pass, so the
/// next one finds it up at the time it would have compacted a chat that never slept.
const WAKE_AHEAD_MINUTES: i64 = 1;
/// The smallest size that is ever compacted, as Claude Code's own floor (100K).
const MIN_TOKENS_FLOOR: u64 = 100_000;
/// The size used when the settings file names none (the catalog's default).
const DEFAULT_MIN_TOKENS: u64 = 200_000;
/// The size setting every agent shares (claude_idle_compaction.rs).
const MIN_TOKENS_SETTING: &str = "claudeIdleCompactAbove";

/// The session's runtime setting that records the compact command Ghostex sent while it was idle
/// (the time it was sent), until its size reads small again.
pub(crate) const SENT_AT_KEY: &str = "idleCompactionSentAt";

/// An agent Ghostex compacts while idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdleCompactAgent {
    Antigravity,
    OpenCode,
    Grok,
    /// A Native Claude chat only (CDXC:AgentProviders 2026-12-16 above).
    Claude,
}

impl IdleCompactAgent {
    const ALL: [Self; 4] = [Self::Antigravity, Self::OpenCode, Self::Grok, Self::Claude];

    /// From an agent id as the composer resolves it (a custom agent reads as the agent it works
    /// like).
    fn of_agent_id(agent: &str) -> Option<Self> {
        match agent {
            "antigravity" => Some(Self::Antigravity),
            "opencode" => Some(Self::OpenCode),
            "grok" => Some(Self::Grok),
            "claude" => Some(Self::Claude),
            _ => None,
        }
    }

    /// The session's agent, when it is one of these. A Terminal-based Claude chat is not: Claude
    /// Code compacts it itself (claude_idle_compaction.rs).
    pub(crate) fn of_session(session: &Value) -> Option<Self> {
        crate::session_chat_composer::session_chat_composer_agent_id(session)
            .or_else(|| {
                crate::session_chat_follower::session_chat_display_agent_for_session(session)
            })
            .as_deref()
            .and_then(Self::of_agent_id)
            .filter(|agent| *agent != Self::Claude || crate::acp::session_is_non_cli(session))
    }

    /// The agent id the screen readers know it by.
    pub(crate) fn agent_id(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Grok => "grok",
            Self::Claude => "claude",
        }
    }

    /// Its Compact idle chats switch.
    fn setting(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravityIdleCompaction",
            Self::OpenCode => "opencodeIdleCompaction",
            Self::Grok => "grokIdleCompaction",
            Self::Claude => super::claude_idle_compaction::IDLE_COMPACTION_SETTING,
        }
    }

    /// Its own Compact chats above, when it has one set.
    fn size_setting(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravityIdleCompactAbove",
            Self::OpenCode => "opencodeIdleCompactAbove",
            Self::Grok => "grokIdleCompactAbove",
            Self::Claude => super::claude_idle_compaction::OWN_IDLE_COMPACT_MIN_TOKENS_SETTING,
        }
    }

    /// What Ghostex sends to compact its chat.
    pub(crate) fn command(self) -> &'static str {
        "/compact"
    }

    /// Whether Ghostex types into this agent's terminal app to send to it. OpenCode's Terminal-based
    /// chat takes sends through OpenCode's own service, so nothing typed in its terminal is touched;
    /// a Claude chat is compacted here only when it is Native.
    pub(crate) fn sends_through_terminal(self) -> bool {
        !matches!(self, Self::OpenCode | Self::Claude)
    }

    /// Whether the compaction must find a 1-hour prompt cache (Claude's rule for its own).
    pub(crate) fn needs_one_hour_cache(self) -> bool {
        self == Self::Claude
    }

    /// Whether its idle chat sleeps until its compaction is due ([`RELEASED_AT_KEY`]). The others
    /// stay running for theirs.
    pub(crate) fn sleeps_until_due(self) -> bool {
        self == Self::Claude
    }

    /// Minutes idle before it is compacted, and after which it no longer is.
    fn idle_window_minutes(self) -> (i64, i64) {
        match self {
            Self::Claude => (CLAUDE_IDLE_MINUTES, CLAUDE_TOO_LATE_MINUTES),
            _ => (IDLE_MINUTES, TOO_LATE_MINUTES),
        }
    }
}

/// The switches and the size, read from this computer's settings file with the catalog's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IdleCompactionSettings {
    /// Each agent's switch, in `IdleCompactAgent::ALL`'s order.
    enabled: [bool; 4],
    /// Each agent's size, in `IdleCompactAgent::ALL`'s order: its own, or the shared one.
    min_tokens: [u64; 4],
    /// The size of Claude coordinators and their threads; `None` is Never.
    coordinator_tokens: Option<u64>,
}

/// The settings keys of every agent's own Compact chats above, Claude Code's first.
pub(crate) const OWN_SIZE_SETTINGS: [&str; 4] = [
    super::claude_idle_compaction::OWN_IDLE_COMPACT_MIN_TOKENS_SETTING,
    "antigravityIdleCompactAbove",
    "opencodeIdleCompactAbove",
    "grokIdleCompactAbove",
];

/// An agent's own Compact chats above from a settings file's value: `None` for Inherit, a missing
/// key or anything that is not a size, which all follow the shared setting.
///
/// CDXC:AgentProviders 2026-11-30 DECISION:
/// User (Q290, on Compact chats above shown in each agent's row): "it's not clear that this setting is global fam / if it's global has to be somewhere else in the same page / i think we need to do "inherit (200k)" for example by default and then you can change it for each agent if u want". So the shared size sits under Defaults on Settings > Agents, and each agent that compacts idle chats (Claude Code, Antigravity, OpenCode, Grok Build) has its own Compact chats above in its row, Inherit by default and showing the shared value. An agent's own size sets when its idle chats are compacted; offering to compact before sending and compacting before carrying a session on keep the shared size. The keys are new and optional (`claudeCodeIdleCompactAbove`, `antigravityIdleCompactAbove`, `opencodeIdleCompactAbove`, `grokIdleCompactAbove`): an older Ghostex or phone that does not know them keeps the shared size for everything.
pub(crate) fn own_min_tokens(settings: Option<&Value>, key: &str) -> Option<u64> {
    match settings?.get(key)? {
        Value::String(text) => text.trim().parse::<u64>().ok(),
        other => other.as_u64(),
    }
    .filter(|tokens| *tokens > 0)
}

impl IdleCompactionSettings {
    /// From a settings file's value (`None`: no file), each key falling back to its default.
    pub(crate) fn from_settings(settings: Option<&Value>) -> Self {
        let saved = |key: &str| settings.and_then(|settings| settings.get(key));
        let flag = |agent: IdleCompactAgent| {
            saved(agent.setting())
                .and_then(Value::as_bool)
                .unwrap_or_else(|| {
                    matches!(
                        ghostex_settings_catalog::default_value(agent.setting()),
                        Some(J::Bool(true))
                    )
                })
        };
        let min_tokens = saved(MIN_TOKENS_SETTING)
            .and_then(|value| match value {
                Value::String(text) => text.trim().parse::<u64>().ok(),
                other => other.as_u64(),
            })
            .or_else(
                || match ghostex_settings_catalog::default_value(MIN_TOKENS_SETTING) {
                    Some(J::Str(text)) => text.parse().ok(),
                    _ => None,
                },
            )
            .unwrap_or(DEFAULT_MIN_TOKENS);
        Self {
            enabled: IdleCompactAgent::ALL.map(flag),
            min_tokens: IdleCompactAgent::ALL.map(|agent| {
                own_min_tokens(settings, agent.size_setting())
                    .unwrap_or(min_tokens)
                    .max(MIN_TOKENS_FLOOR)
            }),
            coordinator_tokens: super::claude_idle_compaction::coordinator_compact_tokens(settings),
        }
    }

    fn index(agent: IdleCompactAgent) -> usize {
        IdleCompactAgent::ALL
            .iter()
            .position(|other| *other == agent)
            .unwrap_or(0)
    }

    /// The size at and above which this agent's idle chats are compacted.
    pub(crate) fn min_tokens(&self, agent: IdleCompactAgent) -> u64 {
        self.min_tokens[Self::index(agent)]
    }

    /// The size at and above which this idle chat is compacted; `None` when it never is.
    pub(crate) fn min_tokens_of(
        &self,
        db: &rusqlite::Connection,
        session: &Value,
        agent: IdleCompactAgent,
    ) -> Option<u64> {
        if agent == IdleCompactAgent::Claude
            && super::claude_idle_compaction::follows_coordinator_size(db, session)
        {
            return self.coordinator_tokens;
        }
        Some(self.min_tokens(agent))
    }

    /// This computer's settings.
    pub(crate) fn read(paths: &GxserverPaths) -> Self {
        Self::from_settings(crate::shared_settings_file::read_shared_settings(paths).as_ref())
    }

    pub(crate) fn enabled(&self, agent: IdleCompactAgent) -> bool {
        self.enabled[Self::index(agent)]
    }

    /// The switches of Antigravity, OpenCode and Grok under their settings keys, for the phone's
    /// Settings (Claude Code's switch goes there as `idleCompaction`).
    pub(crate) fn switches(&self) -> impl Iterator<Item = (&'static str, bool)> + '_ {
        IdleCompactAgent::ALL
            .into_iter()
            .filter(|agent| *agent != IdleCompactAgent::Claude)
            .map(|agent| (agent.setting(), self.enabled(agent)))
    }

    /// Whether any agent's switch is on, so the pass has anything to look at.
    pub(crate) fn any_enabled(&self) -> bool {
        IdleCompactAgent::ALL
            .into_iter()
            .any(|agent| self.enabled(agent))
    }
}

/// Where an idle chat stands against the two times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdleTiming {
    /// Not idle long enough yet.
    Early,
    /// Due at the next pass, for an agent whose idle chats sleep until then: time to start it.
    Soon,
    /// Idle 25 minutes or more and under 30 (a Native Claude chat: 52 and 58): compact it now.
    Due,
    /// Idle past the window, or never to be idle long enough inside it: left as it is.
    TooLate,
}

fn idle_ms(agent: IdleCompactAgent) -> i64 {
    crate::coordinators::test_scaled(agent.idle_window_minutes().0 * 60_000)
}

fn too_late_ms(agent: IdleCompactAgent) -> i64 {
    // On a test server's shortened clock the two times must still be apart by more than one pass.
    crate::coordinators::test_scaled(agent.idle_window_minutes().1 * 60_000)
        .max(idle_ms(agent) + 10_000)
}

fn wake_ahead_ms() -> i64 {
    crate::coordinators::test_scaled(WAKE_AHEAD_MINUTES * 60_000)
}

/// Whether a chat whose last turn ended at `turn_ended` (its row's `meaningfulActivityAt`) is past
/// its window by now, so a pass can leave its stored session unread.
pub(crate) fn window_is_over(
    turn_ended: Option<&str>,
    agent: IdleCompactAgent,
    now_ms: i64,
) -> bool {
    turn_ended
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .is_some_and(|at| now_ms >= at.timestamp_millis() + too_late_ms(agent))
}

/// How long after the command went out an automatic sleep still leaves the agent running, so a
/// compaction whose agent reports no activity for it is not cut off.
fn after_send_ms() -> i64 {
    crate::coordinators::test_scaled(AFTER_SEND_MINUTES * 60_000)
}

/// The two times an idle chat is measured from.
///
/// CDXC:AgentProviders 2026-11-30 WHY:
/// The 25 and 30 minutes count from the end of the chat's last turn, because that is when its agent last wrote the prompt cache. The stored activity's last change is not that: reading a finished reply and waking a sleeping chat both move it (session_status/transition.rs), so a chat read 41 seconds in was compacted about 43 minutes after its turn ended, and one slept and woken about 72 minutes after (PR #936 review). The meaningful-activity clock (`lastMeaningfulActivityAt`, session_status/model.rs) is set when a turn ends and is not moved by a read, a wake or a start. It is not moved by a turn shorter than 10 seconds that ends already read either, so the session's `lastActiveAt` (any start of work) is the second time: a chat is due only once both are 25 minutes old, and it is too late 30 minutes after the first. A start of work that is not a turn (a redraw after a wake) can only make a chat miss its compaction, never get one late.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IdleClock {
    /// When the last turn ended.
    turn_ended_ms: i64,
    /// The last time the agent started anything, when that is later.
    last_active_ms: i64,
}

impl IdleClock {
    /// From a stored session; `None` while its agent works, or when no turn has ended yet.
    pub(crate) fn of_session(session: &Value) -> Option<Self> {
        let time = |value: Option<&Value>| {
            value
                .and_then(Value::as_str)
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .map(|at| at.timestamp_millis())
        };
        let activity = session.pointer("/runtimeSettings/agentActivity")?;
        if activity["activity"] == "working" {
            return None;
        }
        let turn_ended_ms = time(activity.get("lastMeaningfulActivityAt"))?;
        Some(Self {
            turn_ended_ms,
            last_active_ms: time(session.get("lastActiveAt"))
                .unwrap_or(turn_ended_ms)
                .max(turn_ended_ms),
        })
    }

    /// Names the idle stretch: the next turn's end starts another.
    pub(crate) fn turn_ended_ms(self) -> i64 {
        self.turn_ended_ms
    }

    pub(crate) fn timing(self, agent: IdleCompactAgent, now_ms: i64) -> IdleTiming {
        let too_late_at = self.turn_ended_ms + too_late_ms(agent);
        let due_at = self.last_active_ms + idle_ms(agent);
        if now_ms >= too_late_at || due_at >= too_late_at {
            IdleTiming::TooLate
        } else if now_ms < due_at {
            if agent.sleeps_until_due() && now_ms >= due_at - wake_ahead_ms() {
                IdleTiming::Soon
            } else {
                IdleTiming::Early
            }
        } else {
            IdleTiming::Due
        }
    }
}

/// When Ghostex sent this session its compact command while it was idle, while that still counts.
pub(crate) fn sent_at(session: &Value) -> Option<&str> {
    session
        .pointer("/runtimeSettings")
        .and_then(|settings| settings.get(SENT_AT_KEY))
        .and_then(Value::as_str)
        .filter(|at| !at.trim().is_empty())
}

/// BLOCKING (the agent's status file or step log, or a request to OpenCode's service). The
/// session's last known context size; `None` when nothing says.
pub(crate) fn context_tokens(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    session: &Value,
    agent: IdleCompactAgent,
) -> Option<u64> {
    let known = crate::carry_on_compaction::context_tokens_in(paths, repository, session);
    if known.is_some() || agent != IdleCompactAgent::OpenCode {
        return known;
    }
    // A Terminal-based OpenCode chat has no channel and no status line: its size is in the
    // conversation OpenCode's service keeps, which the chat's context meter reads too.
    if crate::acp::session_is_non_cli(session) {
        return None;
    }
    let id = crate::session_chat_opencode::session_id(session).ok()?;
    let snapshot = crate::session_chat_opencode::snapshot(&id).ok()?;
    crate::session_chat_opencode::usage(&snapshot)?.used_tokens
}

type SessionKey = (String, String);

/// The chats the last pass found it would compact once they are due: every reason it skips a
/// chat for (a size under the setting, text typed in the terminal, offline, a usage limit, a
/// question) already keeps one out.
fn held() -> &'static Mutex<HashSet<SessionKey>> {
    static HELD: OnceLock<Mutex<HashSet<SessionKey>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashSet::new()))
}

/// The pass's newest list of chats it is about to compact.
pub(crate) fn set_waiting(sessions: HashSet<SessionKey>) {
    if let Ok(mut held) = held().lock() {
        *held = sessions;
    }
}

/// Whether an automatic sleep should leave this session running because Ghostex is about to
/// compact it (the pass listed it) or sent it the command in the last 5 minutes. Under memory
/// pressure nothing waits for a compaction still to come: freeing memory comes first.
///
/// CDXC:SessionSleep 2026-11-30 WHY:
/// Ghostex stops an idle Native chat nobody shows after 2 minutes and Auto Sleep can be set as low as 5, both before the 25 minutes at which an idle chat is compacted; a stopped agent cannot run the command, and waking one for it would start the agent again only to compact. So both wait for a chat that qualifies, as they wait for Claude Code's own idle compaction (CDXC:SessionSleep 2026-11-22 in claude_idle_compaction.rs), and for no longer than the 30 minutes after which it is not compacted at all. The wait reads the pass's own list instead of judging the chat again, so a chat the pass would skip (PR #936 review: text typed in its terminal, offline, at a usage limit) is not kept running for a compaction that will not come, and an old chat that was only opened or woken is not on it. An explicit Sleep from the user still goes through. Since 2027-01-01 a Native Claude chat is on the list only from the moment its agent is needed ([`RELEASED_AT_KEY`]).
pub(crate) fn session_waiting_for_idle_compaction(session: &Value, now_ms: i64) -> bool {
    if IdleCompactAgent::of_session(session).is_none() {
        return false;
    }
    // The command was just sent: the agent must stay up to run it, whatever its activity reads.
    if let Some(sent) = sent_at(session) {
        return chrono::DateTime::parse_from_rfc3339(sent)
            .is_ok_and(|sent| now_ms - sent.timestamp_millis() < after_send_ms());
    }
    if crate::memory_guard::read_pressure_level()
        .is_some_and(|level| level >= crate::memory_guard::PressureLevel::Warning)
    {
        return false;
    }
    let (Some(project_id), Some(session_id)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) else {
        return false;
    };
    held()
        .lock()
        .is_ok_and(|held| held.contains(&(project_id.to_string(), session_id.to_string())))
}

/// The session's runtime setting that says Ghostex itself stopped this idle Native chat, and when.
/// Any other stop takes it off, so a chat the user put to sleep or closed is never started for a
/// compaction.
///
/// CDXC:SessionSleep 2027-01-01 DECISION:
/// User (Q1 on the page "Less memory per chat", picked "compact"): "Sleep until it's time to compact. A finished Claude chat stops after 2 minutes like the others. Ghostex starts it again at 25 minutes, only to compact it. You notice nothing, and compacting works as before. One extra agent start per compacted chat, about half a second." So a Native Claude chat no longer stays running until its idle compaction: the release stops it like any idle chat, the pass starts it one minute before the compaction is due, and the release stops it again afterwards. "As before" includes the time, which for Claude is 52 minutes and not the page's 25 (CDXC:AgentProviders 2026-12-16 above). Every other agent's chat keeps running for its compaction.
/// CDXC:SessionSleep 2027-01-01 WHY:
/// A start that changes nothing the user sees needs three things an ordinary wake does not give: the finished turn nobody has read stays unread (a wake marks it read, and so does the idle a starting agent reports), the chat is started once per idle stretch however that start ends, and a chat that could not come back as it is (conversation or folder gone, account turned off or about to be swapped for another one, whose cache knows nothing of the chat) stays running for its compaction as it did before.
/// SEE-ALSO: server/src/server/session_idle_compaction_sweep.rs (the start), server/src/zmx/endpoint.rs (the mark, and `keepActivity` on a wake), server/src/session_native_release.rs (the release).
pub(crate) const RELEASED_AT_KEY: &str = "idleReleasedAt";

/// Whether Ghostex itself stopped this chat because it was idle.
pub(crate) fn released_by_ghostex(session: &Value) -> bool {
    session
        .pointer("/runtimeSettings")
        .and_then(|settings| settings.get(RELEASED_AT_KEY))
        .and_then(Value::as_str)
        .is_some_and(|at| !at.trim().is_empty())
}

/// Notes who stopped the chat. `by_release`: Ghostex's own idle release of a Native chat. A wake for
/// anything but the compaction takes the note off.
pub(crate) fn note_stop(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    by_release: bool,
) {
    let now = by_release.then(|| Value::String(crate::domain::now_iso()));
    write_member(db, project_id, session_id, RELEASED_AT_KEY, now.as_ref());
}

/// Whether `params` are the first report of an agent Ghostex started only for this chat's
/// compaction. It says idle, which would mark the finished turn nobody has read as read. A start
/// for any other reason has done that before its agent reports (`keepActivity` in zmx/endpoint.rs).
pub(crate) fn start_keeps_unread(session: &Value, params: &serde_json::Map<String, Value>) -> bool {
    params
        .get("eventName")
        .and_then(Value::as_str)
        .is_some_and(|event| event.eq_ignore_ascii_case("SessionStart"))
        && IdleCompactAgent::of_session(session).is_some_and(IdleCompactAgent::sleeps_until_due)
        && released_by_ghostex(session)
        && crate::session_status::is_turn_complete_attention(
            session.pointer("/runtimeSettings/agentActivity"),
        )
}

/// The session's runtime setting that marks the turn Ghostex's compact command starts, until that
/// turn ends: `{ "sentAt", "unreadEventId"?, "turnEndedAt"? }`.
pub(crate) const TURN_KEY: &str = "idleCompactionTurn";
/// How long after the send the turn it starts may begin, and how long its mark lasts when no
/// turn ever shows.
pub(crate) const TURN_START_WINDOW_MS: i64 = 60_000;

/// What the pass writes under `TURN_KEY` before it sends: when, the finished turn the user has
/// not read yet (its attention's id), and when the last turn ended.
pub(crate) fn turn_mark(session: &Value, sent_at: &str) -> Value {
    let activity = session.pointer("/runtimeSettings/agentActivity");
    let text = |key: &str| {
        activity
            .and_then(|activity| activity.get(key))
            .and_then(Value::as_str)
    };
    let mut mark = serde_json::json!({ "sentAt": sent_at });
    if crate::session_status::is_turn_complete_attention(activity) {
        if let Some(id) = text("attentionEventId") {
            mark["unreadEventId"] = serde_json::json!(id);
        }
    }
    if let Some(at) = text("lastMeaningfulActivityAt") {
        mark["turnEndedAt"] = serde_json::json!(at);
    }
    mark
}

/// The mark of the compaction turn in flight, while it is recent enough to be that turn's:
/// `started_at` is when the turn being judged began (`None`: judge by now).
fn turn_mark_for<'a>(session: &'a Value, started_at: Option<&str>) -> Option<&'a Value> {
    let mark = session
        .pointer("/runtimeSettings")
        .and_then(|settings| settings.get(TURN_KEY))
        .filter(|mark| mark.is_object())?;
    let ms = |at: &str| {
        chrono::DateTime::parse_from_rfc3339(at)
            .ok()
            .map(|at| at.timestamp_millis())
    };
    let sent = ms(mark.get("sentAt")?.as_str()?)?;
    let started = started_at
        .and_then(ms)
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
    // A turn that began before the send (by more than the clocks' slack) is not this one.
    (started >= sent - 2_000 && started <= sent + TURN_START_WINDOW_MS).then_some(mark)
}

/// Writes or removes the compaction turn's mark alone, in one statement, so a turn end stored at
/// the same moment keeps its own change (as `publish_marker` does for the marks it owns).
pub(crate) fn write_turn_mark(
    paths: &crate::paths::GxserverPaths,
    project_id: &str,
    session_id: &str,
    mark: Option<&Value>,
) {
    if let Ok(db) = crate::storage::open_gxserver_database(paths) {
        write_member(&db, project_id, session_id, TURN_KEY, mark);
    }
}

/// One member of the session's runtime settings alone, written or removed in one statement.
fn write_member(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    key: &str,
    value: Option<&Value>,
) {
    let path = format!("$.{key}");
    let _ = match value {
        Some(value) => db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, ?3, json(?4)) WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![project_id, session_id, path, value.to_string()],
        ),
        None => db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, ?3) WHERE projectId = ?1 AND sessionId = ?2 AND json_type(runtimeSettingsJson, ?3) IS NOT NULL",
            rusqlite::params![project_id, session_id, path],
        ),
    };
}

/// When the pass may drop a turn mark nothing used: its window is over and the agent is not in a
/// turn, so no compaction turn of this send can still end.
pub(crate) fn turn_mark_expired(session: &Value, now_ms: i64) -> bool {
    let Some(mark) = session
        .pointer("/runtimeSettings")
        .and_then(|settings| settings.get(TURN_KEY))
    else {
        return false;
    };
    let sent = mark
        .get("sentAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    let working = session.pointer("/runtimeSettings/agentActivity/activity")
        == Some(&Value::String("working".to_string()));
    sent.is_none_or(|sent| now_ms - sent > TURN_START_WINDOW_MS && !working)
}

/// Stores the end of the turn Ghostex's own compact command started so that nobody hears of it,
/// and returns whether `update` was that turn's end (the caller then drops the mark with
/// `forget_compaction_turn`).
///
/// CDXC:Notifications 2026-11-30 WHY:
/// Every idle compaction raised a second "finished" notification for a reply the user had already been told about (PR #936 review, all five test chats). A compaction Ghostex starts on its own is silent: it leaves the chat's read state and notifications as they were, with no new unread row, bell, badge or phone push. So the turn the command starts ends without entering a new attention. A chat whose reply was already read ends as read (the idle a click leaves). A chat whose reply was still unread goes back to that same unread turn: the attention keeps the id it had, so its Notifications row stays the one row, unread, and no client rings for it again (`compaction_turn_keeps_unread` keeps the row unread while the compaction runs). The end of the last real turn stays the chat's recency, so it does not jump up the sidebar either. A compaction that ends on a question or an approval is not a finished turn and is left alone, and so is every other turn the user starts (a `/compact` or `/clear` they send to a Native chat is marked the same way, CDXC:Notifications 2026-12-05 in agents/command_turns.rs): the mark names one turn, the one that begins within a minute of the send, and is gone once it ended.
/// SEE-ALSO: server/src/agents/activity.rs and server/src/agents/session_state_ingest.rs (where it is applied), server/src/notification_feed/producer.rs, server/src/coordinators/quiet_turn_end.rs (the same shape for coordinators).
pub(crate) fn quiet_compaction_turn_end(
    session: &Value,
    update: &mut crate::session_status::ActivityUpdate,
) -> bool {
    let finished = crate::session_status::update_enters_turn_complete_attention(update);
    // An agent whose turn ends already read reports idle straight from working.
    let ended_read = update.previous_activity == "working"
        && update.activity.get("activity").and_then(Value::as_str) == Some("idle");
    if !(finished || ended_read) || update.activity.get("sessionChatPrompt").is_some() {
        return false;
    }
    let started_at = session
        .pointer("/runtimeSettings/agentActivity/workingStartedAt")
        .and_then(Value::as_str);
    let Some(mark) = turn_mark_for(session, started_at).cloned() else {
        return false;
    };
    match mark.get("unreadEventId").and_then(Value::as_str) {
        // Back to the finished turn the user has not read: the same attention, not a new one.
        Some(id) => {
            if let Some(activity) = update.activity.as_object_mut() {
                activity.insert("activity".to_string(), serde_json::json!("attention"));
                activity.insert("attentionEventId".to_string(), serde_json::json!(id));
                activity.insert(
                    "attentionSource".to_string(),
                    serde_json::json!(crate::session_status::TURN_COMPLETE_ATTENTION_SOURCE),
                );
                activity.insert("isAcknowledged".to_string(), serde_json::json!(false));
            }
            update.entered_attention = false;
        }
        None if finished => crate::session_status::settle_entered_turn_end_as_seen(update),
        None => {}
    }
    if let (Some(activity), Some(turn_ended_at)) = (
        update.activity.as_object_mut(),
        mark.get("turnEndedAt").and_then(Value::as_str),
    ) {
        activity.insert(
            "lastMeaningfulActivityAt".to_string(),
            serde_json::json!(turn_ended_at),
        );
    }
    true
}

/// Drops the compaction turn's mark from the runtime settings a turn end is stored with.
pub(crate) fn forget_compaction_turn(runtime_settings: &mut serde_json::Map<String, Value>) {
    runtime_settings.remove(TURN_KEY);
}

/// Whether a session leaving its attention is an unread chat whose compaction Ghostex just
/// started, so its Notifications row stays unread (`session` as stored after the change).
pub(crate) fn compaction_turn_keeps_unread(session: &Value, previous: &str, next: &str) -> bool {
    previous == "attention"
        && next == "working"
        && turn_mark_for(session, None).is_some_and(|mark| mark.get("unreadEventId").is_some())
}
