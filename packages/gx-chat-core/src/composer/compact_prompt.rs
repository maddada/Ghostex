//! Ask-on-Enter compact-before-sending prompt for long chats whose prompt cache has expired.
//!
//! CDXC:SessionChat 2026-11-22 DECISION:
//! User (Q4396, "ask on enter"): when pressing Enter (or clicking Send) on a long, uncompacted
//! chat (context tokens at or above Settings > Agents > Claude Code > Compact chats above, default
//! 200K) whose prompt cache has expired, on any agent that supports Compact & Send, open a card
//! above the chat box offering to compact first to save usage (Option + Enter / Compact, then send)
//! or send as is (Enter again / Send now). Two "Don't ask again" options sit on the card:
//! - "This chat" (`scope: "session"`): stops asking for the rest of this chat.
//! - "Always" (`scope: "always"`): turns off `offerCompactBeforeSending` in Settings, which can be
//!   switched back on under Settings > Agents > Claude Code.
//!
//! CDXC:SessionChat 2026-12-07 DECISION:
//! User: "when u show the compact and send thing please keep it shown for 10 seconds if user
//! doesn't pick just do the last action he did when he saw this last time (save it accross all
//! projects and sessions once and use it, if he didn't do this action before then just do compact
//! and send)". The open card counts down 10 seconds and then runs the user's last pick, kept
//! app-wide in the computer's `compactBeforeSendingChoice` setting (Compact, then send when there
//! is none). Typing, any press on the card, or switching away stops the countdown; closing the
//! card ends it. Supersedes the 2026-11-22 card that waited for a pick indefinitely.
//!
//! Cache expiry rules:
//! - Claude Code: uses `claudeStatus.promptCache` (`warm == false` or `now_ms >= expiresAt * 1000`),
//!   falling back to 1 hour since the newest transcript row when `promptCache` is absent.
//! - Codex CLI and other compact-capable agents: uses 30 minutes since the newest transcript row
//!   (matching OpenAI's documented 30-minute default minimum prompt cache lifetime on GPT-5.6+).

use serde_json::json;

use crate::composer::compact_hint::CODEX_IDLE_CACHE_MS;
use crate::document::CompactBeforeSendOffer;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use ghostex_gx_protocol::ChatSource;

/// Default "Compact chats above" threshold when neither host settings nor gxserver supplied one.
pub const DEFAULT_COMPACT_CHATS_ABOVE: u64 = 200_000;

/// Lower bound for the threshold, matching Claude Code's own 100K floor.
const MIN_COMPACT_CHATS_ABOVE: u64 = 100_000;

/// Fallback cache lifetime for Claude chats whose statusline has not reported `promptCache`.
const CLAUDE_FALLBACK_CACHE_MS: i64 = 60 * 60 * 1000;

/// Default idle cache lifetime for other compact-capable agents (30 minutes).
const OTHER_AGENT_IDLE_CACHE_MS: i64 = CODEX_IDLE_CACHE_MS;

/// The timer that redraws an open chat when its prompt cache expires.
pub const COMPACT_PROMPT_TIMER: &str = "composer.compactPrompt";

/// Host action emitted when the user picks "Always" under "Don't ask again".
pub const DISABLE_OFFER_HOST_ACTION: &str = "disableOfferCompactBeforeSending";

/// The timer that steps the open card's countdown each second and runs the pick when it ends.
pub const COMPACT_COUNTDOWN_TIMER: &str = "composer.compactCountdown";

/// Host action that saves the user's pick app-wide (`compactBeforeSendingChoice`), with
/// `{ "choice": "compact" | "send" }`.
pub const REMEMBER_CHOICE_HOST_ACTION: &str = "rememberCompactBeforeSendingChoice";

/// The settings key holding the user's last pick.
pub const CHOICE_SETTING: &str = "compactBeforeSendingChoice";

/// How long the card waits for a pick before running the last one.
pub const COUNTDOWN_MS: f64 = 10_000.0;

/// The pick the countdown runs: the user's last one, or Compact, then send before any.
pub fn choice(state: &ChatState) -> &'static str {
    match state.core.compact_before_sending_choice.as_deref() {
        Some("send") => "send",
        _ => "compact",
    }
}

enum CacheStatus {
    /// Prompt cache is currently warm; `expires_at_ms` is when it will expire.
    Warm { expires_at_ms: Option<i64> },
    /// Prompt cache has expired; `idle_ms` is how long since the newest transcript row if known.
    Expired { idle_ms: Option<i64> },
    /// Not enough information to tell.
    Unknown,
}

/// Resolved canonical agent id for compact-before-sending checks.
fn resolved_agent(state: &ChatState) -> Option<&'static str> {
    crate::extras::agents::transcript_agent([
        state.session.agent.as_deref(),
        state.session.session_agent_id.as_deref(),
    ])
}

/// Whether this agent accepts `/compact` in Ghostex's Compact & Send flow.
pub fn agent_supports_compact(agent: Option<&str>) -> bool {
    matches!(
        agent,
        Some(
            "claude"
                | "openclaude"
                | "codex"
                | "cursor"
                | "grok"
                | "hermes"
                | "copilot"
                | "pi"
                | "omp"
        )
    )
}

/// Whether `offerCompactBeforeSending` is enabled (defaults to `true`).
pub fn is_enabled(state: &ChatState) -> bool {
    state.core.offer_compact_before_sending.unwrap_or(true)
}

/// The active token threshold (`claudeIdleCompactAbove`, default 200K, floor 100K).
pub fn threshold(state: &ChatState) -> u64 {
    state
        .core
        .compact_chats_above
        .unwrap_or(DEFAULT_COMPACT_CHATS_ABOVE)
        .max(MIN_COMPACT_CHATS_ABOVE)
}

/// Timestamp (epoch ms) of the newest transcript row in this chat.
fn newest_transcript_row_at(state: &ChatState) -> Option<i64> {
    state
        .messages
        .composed
        .iter()
        .filter(|row| row.source == ChatSource::Transcript)
        .filter_map(|row| row.timestamp)
        .max()
}

/// Last known context size in tokens from `selectedOptions.contextUsage`.
fn context_tokens(state: &ChatState) -> Option<u64> {
    let usage = state
        .session
        .selected_options
        .as_ref()?
        .get("contextUsage")?;
    let used = usage
        .get("usedTokens")
        .and_then(|v| {
            v.as_u64().or_else(|| {
                v.as_f64()
                    .filter(|n| n.is_finite() && *n >= 0.0)
                    .map(|n| n.round() as u64)
            })
        })
        .or_else(|| {
            let pct = usage.get("usedPercentage")?.as_f64()?;
            let win = usage.get("windowSize")?.as_f64()?;
            if pct.is_finite() && win.is_finite() && pct >= 0.0 && win > 0.0 {
                Some(((pct * win) / 100.0).round() as u64)
            } else {
                None
            }
        })?;
    (used > 0).then_some(used)
}

/// Determines whether the chat's prompt cache has expired (or when it will).
fn cache_status(state: &ChatState, agent: &str, now_ms: i64) -> CacheStatus {
    let newest = newest_transcript_row_at(state);
    let idle_ms = newest
        .map(|ts| now_ms.saturating_sub(ts))
        .filter(|ms| *ms >= 0);

    if matches!(agent, "claude" | "openclaude") {
        if let Some(cache) = state
            .session
            .selected_options
            .as_ref()
            .and_then(|opts| opts.get("claudeStatus"))
            .and_then(|status| status.get("promptCache"))
        {
            if cache.get("warm").and_then(|v| v.as_bool()) == Some(false) {
                return CacheStatus::Expired { idle_ms };
            }
            if let Some(expires_at_secs) = cache
                .get("expiresAt")
                .and_then(|v| v.as_f64())
                .filter(|n| n.is_finite() && *n > 0.0)
            {
                let expires_at_ms = (expires_at_secs * 1000.0).round() as i64;
                if now_ms >= expires_at_ms {
                    return CacheStatus::Expired { idle_ms };
                }
                return CacheStatus::Warm {
                    expires_at_ms: Some(expires_at_ms),
                };
            }
        }
        return match newest {
            Some(ts) => {
                if now_ms.saturating_sub(ts) > CLAUDE_FALLBACK_CACHE_MS {
                    CacheStatus::Expired { idle_ms }
                } else {
                    CacheStatus::Warm {
                        expires_at_ms: Some(ts.saturating_add(CLAUDE_FALLBACK_CACHE_MS)),
                    }
                }
            }
            None => CacheStatus::Unknown,
        };
    }

    match newest {
        Some(ts) => {
            if now_ms.saturating_sub(ts) > OTHER_AGENT_IDLE_CACHE_MS {
                CacheStatus::Expired { idle_ms }
            } else {
                CacheStatus::Warm {
                    expires_at_ms: Some(ts.saturating_add(OTHER_AGENT_IDLE_CACHE_MS)),
                }
            }
        }
        None => CacheStatus::Unknown,
    }
}

/// "330K" for 330,200 tokens, "1.1M" for 1,120,000 tokens.
fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else {
        format!("{}K", (tokens + 500) / 1_000)
    }
}

/// Concise human idle time, e.g. "45m", "1h 40m", "2d 3h".
fn format_idle_duration(idle_ms: i64) -> Option<String> {
    if idle_ms < 60_000 {
        return None;
    }
    let total_minutes = idle_ms / 60_000;
    let days = total_minutes / (24 * 60);
    let hours = (total_minutes % (24 * 60)) / 60;
    let minutes = total_minutes % 60;
    if days > 0 {
        if hours > 0 {
            Some(format!("{days}d {hours}h"))
        } else {
            Some(format!("{days}d"))
        }
    } else if hours > 0 {
        if minutes > 0 {
            Some(format!("{hours}h {minutes}m"))
        } else {
            Some(format!("{hours}h"))
        }
    } else {
        Some(format!("{minutes}m"))
    }
}

/// Checks everything except cache expiry (returning `(agent, tokens)` when the chat qualifies).
fn eligible_base(state: &ChatState) -> Option<(&'static str, u64)> {
    if !is_enabled(state)
        || state.composer.compact_prompt_dismissed_session
        || crate::session::working::is_working(state)
        || !crate::composer::document::queue(state)
            .capabilities
            .can_queue
    {
        return None;
    }
    let agent = resolved_agent(state)?;
    if !agent_supports_compact(Some(agent)) {
        return None;
    }
    let tokens = context_tokens(state)?;
    if tokens < threshold(state) {
        return None;
    }
    Some((agent, tokens))
}

/// The offer projected into `Document::compact_before_send`, or `None` when the chat does not
/// qualify for Ask-on-Enter compaction right now.
pub fn compact_before_send(
    state: &ChatState,
    context: &ChatContext,
) -> Option<CompactBeforeSendOffer> {
    let (agent, tokens) = eligible_base(state)?;
    let CacheStatus::Expired { idle_ms } = cache_status(state, agent, context.now_ms as i64) else {
        return None;
    };
    let tokens_label = format_tokens(tokens);
    let idle_label = idle_ms.and_then(format_idle_duration);
    let open = state.composer.compact_prompt_open;
    let choice = choice(state);
    let countdown_seconds = state
        .composer
        .compact_prompt_countdown_until
        .filter(|_| open)
        .map(|until| ((until - context.now_ms) / 1000.0).ceil().clamp(1.0, 10.0) as u32);
    let countdown_label = countdown_seconds.map(|seconds| match choice {
        "send" => format!("Sending in {seconds}s"),
        _ => format!("Compacting in {seconds}s"),
    });
    Some(CompactBeforeSendOffer {
        open,
        tokens,
        tokens_label,
        idle_label,
        title: "Compact this chat first?".to_string(),
        detail: "This chat is long and its prompt cache has expired. Compacting first shrinks it before sending, which saves usage.".to_string(),
        choice: choice.to_string(),
        countdown_seconds,
        countdown_label,
        auto_run: state.composer.compact_prompt_auto_run.filter(|_| open),
    })
}

/// Opens the confirmation prompt when the user presses Enter or Send on a qualifying chat.
pub fn open(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    if compact_before_send(state, context).is_some() {
        state.composer.compact_prompt_open = true;
        state.composer.compact_prompt_opens += 1;
        state.composer.compact_prompt_auto_run = None;
        state.composer.compact_prompt_countdown_until = Some(context.now_ms + COUNTDOWN_MS);
        state.core.request_publish();
    }
    Vec::new()
}

/// Closes the confirmation prompt without changing the "Don't ask again" preferences.
pub fn close(state: &mut ChatState) -> Vec<Effect> {
    if state.composer.compact_prompt_open {
        state.composer.compact_prompt_open = false;
        state.core.request_publish();
    }
    hold(state);
    Vec::new()
}

/// Stops the card's countdown (typing, a press on the card, switching away); the card stays.
pub fn hold(state: &mut ChatState) {
    if state
        .composer
        .compact_prompt_countdown_until
        .take()
        .is_some()
    {
        state.core.request_publish();
    }
    state.core.timers.cancel(COMPACT_COUNTDOWN_TIMER);
}

/// Keeps a Send or Compact made while the card is open as the app-wide pick, saving it through
/// the host when it differs from the one already kept.
pub fn remember_pick(
    state: &mut ChatState,
    kind: &crate::action::ActionKind,
    text: &str,
) -> Vec<Effect> {
    use crate::action::ActionKind;
    // A slash command goes past the card and is not a pick.
    if !state.composer.compact_prompt_open || text.trim_start().starts_with('/') {
        return Vec::new();
    }
    let picked = match *kind {
        ActionKind::Compact => "compact",
        ActionKind::Send => "send",
        _ => return Vec::new(),
    };
    let unchanged = state.core.compact_before_sending_choice.as_deref() == Some(picked);
    state.core.compact_before_sending_choice_from_host = true;
    state.core.compact_before_sending_choice = Some(picked.to_string());
    if unchanged {
        return Vec::new();
    }
    vec![Effect::HostAction {
        action: REMEMBER_CHOICE_HOST_ACTION.to_string(),
        params: Box::new(json!({ "choice": picked })),
    }]
}

/// Steps the open card's countdown: a redraw each whole second, and the pick once it ends.
fn settle_countdown(state: &mut ChatState, context: &ChatContext) {
    if state.core.timer_fired(COMPACT_COUNTDOWN_TIMER) {
        state.core.request_publish();
    }
    if !state.composer.compact_prompt_open {
        hold(state);
        return;
    }
    let Some(until) = state.composer.compact_prompt_countdown_until else {
        state.core.timers.cancel(COMPACT_COUNTDOWN_TIMER);
        return;
    };
    let left = until - context.now_ms;
    if left <= 0.0 {
        state.composer.compact_prompt_countdown_until = None;
        state.composer.compact_prompt_auto_run = Some(state.composer.compact_prompt_opens);
        state.core.timers.cancel(COMPACT_COUNTDOWN_TIMER);
        state.core.request_publish();
        return;
    }
    // Due when the shown whole-second count next drops, or when the countdown ends.
    let next_step = left - ((left / 1000.0).ceil() - 1.0) * 1000.0;
    state
        .core
        .timers
        .arm(COMPACT_COUNTDOWN_TIMER, context.now_ms, next_step.max(1.0));
}

/// Handles "Don't ask again": `"session"` suppresses for this chat only; `"always"` turns off
/// `offerCompactBeforeSending` globally via a host action.
pub fn dismiss(state: &mut ChatState, scope: &str) -> Vec<Effect> {
    state.composer.compact_prompt_open = false;
    hold(state);
    state.composer.compact_prompt_dismissed_session = true;
    state.core.request_publish();
    if scope == "always" {
        state.core.offer_compact_before_sending_from_host = true;
        state.core.offer_compact_before_sending = Some(false);
        vec![Effect::HostAction {
            action: DISABLE_OFFER_HOST_ACTION.to_string(),
            params: Box::new(json!({})),
        }]
    } else {
        Vec::new()
    }
}

/// Settles the offer and the open card's countdown.
pub fn settle(state: &mut ChatState, context: &ChatContext) {
    settle_offer(state, context);
    settle_countdown(state, context);
}

/// Arms the redraw timer for when an open qualifying chat's cache expires, and closes an open
/// prompt if the chat is no longer eligible.
fn settle_offer(state: &mut ChatState, context: &ChatContext) {
    if state.core.timer_fired(COMPACT_PROMPT_TIMER) {
        state.core.request_publish();
    }
    let now_ms = context.now_ms as i64;
    let Some((agent, _)) = eligible_base(state) else {
        if state.composer.compact_prompt_open {
            state.composer.compact_prompt_open = false;
            state.core.request_publish();
        }
        state.core.timers.cancel(COMPACT_PROMPT_TIMER);
        return;
    };
    match cache_status(state, agent, now_ms) {
        CacheStatus::Expired { .. } => {
            state.core.timers.cancel(COMPACT_PROMPT_TIMER);
        }
        CacheStatus::Warm { expires_at_ms } => {
            if state.composer.compact_prompt_open {
                state.composer.compact_prompt_open = false;
                state.core.request_publish();
            }
            let due = expires_at_ms
                .map(|at| (at.saturating_add(1)) as f64)
                .filter(|due| *due > context.now_ms);
            match due {
                Some(due) => state.core.timers.arm(
                    COMPACT_PROMPT_TIMER,
                    context.now_ms,
                    due - context.now_ms,
                ),
                None => {
                    state.core.timers.cancel(COMPACT_PROMPT_TIMER);
                }
            }
        }
        CacheStatus::Unknown => {
            if state.composer.compact_prompt_open {
                state.composer.compact_prompt_open = false;
                state.core.request_publish();
            }
            state.core.timers.cancel(COMPACT_PROMPT_TIMER);
        }
    }
}
