//! Idle compaction for the agents that can compact a chat but never do it to an idle one:
//! Antigravity, OpenCode and Grok. Which sessions qualify and when; the pass that sends the
//! command is server/src/server/session_idle_compaction_sweep.rs.
//!
//! CDXC:AgentProviders 2026-11-30 DECISION:
//! GitHub #892 ("Can we get the auto compaction settings that are working for Claude Code also for the other agents? Antigravity, Copilot, OpenCode, and Grok could all use it"), which the user answered: "For Claude Code, Ghostex switches on Claude's own idle compaction. We'll do the same for Antigravity, Copilot, OpenCode and Grok, for each one that can compact a chat".
//! User (Q281, shipping the three switches, 2026-11-30): "i want this for native chats not just terminal based". A chat is compacted on either interface: a Native chat takes the command through its channel, a Terminal-based one has it typed into its terminal app (OpenCode's through OpenCode's own service).
//! CDXC:AgentProviders 2026-11-30 WHY:
//! Claude Code compacts an idle chat itself and Ghostex only sets that feature (claude_idle_compaction.rs). None of these CLIs has one (checked on agy 1.5.20, opencode 2.4.2, grok 1.0.92 and Copilot CLI 1.0.117, in their help, bundled docs and public docs: each compacts only on its command or when its context window fills), so here Ghostex sends the agent's own compact command: `/compact` to Antigravity and Grok (their terminal app and their Native interface both run it), and to OpenCode, where Ghostex turns it into OpenCode's compact request. Each agent's row in Settings > Agents has a Compact idle chats switch, on by default as Claude's is, and the size is the one Compact chats above every agent shares (server/src/carry_on_compaction.rs, Q3239).
//! Copilot has a `/compact` too but gets no switch: Ghostex has no reading of a Copilot chat's size (its footer names only the model and mode, and its session log records token counts only around Copilot's own compactions), so "at or above Compact chats above" cannot be decided for it.
//! A chat is compacted once it has been idle 25 minutes and not after 30. No provider behind these agents publishes one prompt cache life, and Ghostex already counts 30 minutes for agents other than Claude (packages/gx-chat-core/src/composer/compact_prompt.rs), so the compaction starts while that cache is still counted warm and reads the conversation at the cached price. After 30 minutes it would re-read the whole chat at full price for a user who may not come back, which is the cost the feature exists to avoid; Claude Code likewise never compacts an idle chat once its cache is gone.
//! A chat is compacted once per size reading: the send leaves `idleCompactionSentAt` on the session, and it comes off when the size reads below Compact chats above again. Antigravity's size comes from its last model step, so it still reads large after the compaction until the next message; without the mark the chat would be compacted again every time it sat idle.
//! SEE-ALSO: packages/settings-catalog/src/data/defaults.rs (the three keys), apps/desktop/src/app/window/settings_modal/tabs/agents/idle_compaction.rs (the rows), server/src/zmx/endpoint.rs and server/src/server/session_auto_sleep_sweep.rs (automatic sleeps wait for it).

use serde_json::Value;

use ghostex_settings_catalog::J;

use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;

/// Minutes a chat sits idle before it is compacted.
const IDLE_MINUTES: i64 = 25;
/// Minutes of idle after which a chat is no longer compacted: its prompt cache is counted gone.
const TOO_LATE_MINUTES: i64 = 30;
/// Minutes an automatic sleep waits after the command was sent.
const AFTER_SEND_MINUTES: i64 = 5;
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
}

impl IdleCompactAgent {
    const ALL: [Self; 3] = [Self::Antigravity, Self::OpenCode, Self::Grok];

    /// From an agent id as the composer resolves it (a custom agent reads as the agent it works
    /// like).
    fn of_agent_id(agent: &str) -> Option<Self> {
        match agent {
            "antigravity" => Some(Self::Antigravity),
            "opencode" => Some(Self::OpenCode),
            "grok" => Some(Self::Grok),
            _ => None,
        }
    }

    /// The session's agent, when it is one of these.
    pub(crate) fn of_session(session: &Value) -> Option<Self> {
        crate::session_chat_composer::session_chat_composer_agent_id(session)
            .or_else(|| {
                crate::session_chat_follower::session_chat_display_agent_for_session(session)
            })
            .as_deref()
            .and_then(Self::of_agent_id)
    }

    /// The agent id the screen readers know it by.
    pub(crate) fn agent_id(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Grok => "grok",
        }
    }

    /// Its Compact idle chats switch.
    fn setting(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravityIdleCompaction",
            Self::OpenCode => "opencodeIdleCompaction",
            Self::Grok => "grokIdleCompaction",
        }
    }

    /// What Ghostex sends to compact its chat.
    pub(crate) fn command(self) -> &'static str {
        "/compact"
    }

    /// Whether Ghostex types into this agent's terminal app to send to it. OpenCode's Terminal-based
    /// chat takes sends through OpenCode's own service, so nothing typed in its terminal is touched.
    pub(crate) fn sends_through_terminal(self) -> bool {
        !matches!(self, Self::OpenCode)
    }
}

/// The switches and the size, read from this computer's settings file with the catalog's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IdleCompactionSettings {
    antigravity: bool,
    opencode: bool,
    grok: bool,
    pub(crate) min_tokens: u64,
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
            .unwrap_or(DEFAULT_MIN_TOKENS)
            .max(MIN_TOKENS_FLOOR);
        Self {
            antigravity: flag(IdleCompactAgent::Antigravity),
            opencode: flag(IdleCompactAgent::OpenCode),
            grok: flag(IdleCompactAgent::Grok),
            min_tokens,
        }
    }

    /// This computer's settings.
    pub(crate) fn read(paths: &GxserverPaths) -> Self {
        Self::from_settings(crate::shared_settings_file::read_shared_settings(paths).as_ref())
    }

    pub(crate) fn enabled(&self, agent: IdleCompactAgent) -> bool {
        match agent {
            IdleCompactAgent::Antigravity => self.antigravity,
            IdleCompactAgent::OpenCode => self.opencode,
            IdleCompactAgent::Grok => self.grok,
        }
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
    /// Idle 25 minutes or more and under 30: compact it now.
    Due,
    /// Idle 30 minutes or more: left as it is.
    TooLate,
}

fn idle_ms() -> i64 {
    crate::coordinators::test_scaled(IDLE_MINUTES * 60_000)
}

fn too_late_ms() -> i64 {
    // On a test server's shortened clock the two times must still be apart by more than one pass.
    crate::coordinators::test_scaled(TOO_LATE_MINUTES * 60_000).max(idle_ms() + 10_000)
}

/// How long after the command went out an automatic sleep still leaves the agent running, so a
/// compaction whose agent reports no activity for it is not cut off.
fn after_send_ms() -> i64 {
    crate::coordinators::test_scaled(AFTER_SEND_MINUTES * 60_000)
}

pub(crate) fn idle_timing(idle_since_ms: i64, now_ms: i64) -> IdleTiming {
    let idle = now_ms - idle_since_ms;
    if idle < idle_ms() {
        IdleTiming::Early
    } else if idle < too_late_ms() {
        IdleTiming::Due
    } else {
        IdleTiming::TooLate
    }
}

/// When the session last did anything: the later of its last turn's start and the last change of
/// its agent's activity (a turn's end). `None` while its agent works, or when nothing says.
pub(crate) fn idle_since_ms(session: &Value) -> Option<i64> {
    let time = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .map(|at| at.timestamp_millis())
    };
    let activity = session.pointer("/runtimeSettings/agentActivity");
    if activity.is_some_and(|activity| activity["activity"] == "working") {
        return None;
    }
    [
        time(session.get("lastActiveAt")),
        time(activity.and_then(|activity| activity.get("lastChangedAt"))),
    ]
    .into_iter()
    .flatten()
    .max()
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

/// BLOCKING (as `context_tokens`). Whether an automatic sleep should leave this session running
/// because Ghostex is about to compact it (its agent's switch is on, it has not been idle 30
/// minutes yet, and its size is at or above Compact chats above) or sent it the command in the
/// last 5 minutes. Under memory pressure nothing waits for a compaction still to come: freeing
/// memory comes first.
///
/// CDXC:SessionSleep 2026-11-30 WHY:
/// Ghostex stops an idle Native chat nobody shows after 10 minutes and Auto Sleep can be set as low as 5, both before the 25 minutes at which an idle chat is compacted; a stopped agent cannot run the command, and waking one for it would start the agent again only to compact. So both wait for a chat that qualifies, as they wait for Claude Code's own idle compaction (CDXC:SessionSleep 2026-11-22 in claude_idle_compaction.rs), and for no longer than the 30 minutes after which it is not compacted at all. An explicit Sleep from the user still goes through.
pub(crate) fn session_waiting_for_idle_compaction(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    session: &Value,
    now_ms: i64,
) -> bool {
    let Some(agent) = IdleCompactAgent::of_session(session) else {
        return false;
    };
    // The command was just sent: the agent must stay up to run it, whatever its activity reads.
    if let Some(sent) = sent_at(session) {
        return chrono::DateTime::parse_from_rfc3339(sent)
            .is_ok_and(|sent| now_ms - sent.timestamp_millis() < after_send_ms());
    }
    let settings = IdleCompactionSettings::read(paths);
    if !settings.enabled(agent) {
        return false;
    }
    let Some(idle_since) = idle_since_ms(session) else {
        return false;
    };
    if idle_timing(idle_since, now_ms) == IdleTiming::TooLate {
        return false;
    }
    if crate::memory_guard::read_pressure_level()
        .is_some_and(|level| level >= crate::memory_guard::PressureLevel::Warning)
    {
        return false;
    }
    context_tokens(paths, repository, session, agent)
        .is_some_and(|tokens| tokens >= settings.min_tokens)
}
