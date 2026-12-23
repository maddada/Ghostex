//! Ask-on-Enter compact-before-sending prompt for long chats whose prompt cache has expired.
//!
//! CDXC:SessionChat 2026-11-22 DECISION:
//! User (Q4396, "ask on enter"): when pressing Enter (or clicking Send) on a long, uncompacted
//! chat whose prompt cache has expired, on any agent that supports Compact & Send, open a card
//! above the chat box offering to compact first to save usage (Option + Enter / Compact, then send)
//! or send as is (Enter again / Send now). Two "Don't ask again" options sit on the card:
//! - "This chat" (`scope: "session"`): stops asking in this chat, kept across restarts.
//! - "Always" (`scope: "always"`): turns off `offerCompactBeforeSending`, which Settings > Agents >
//!   Defaults > Offer to compact before sending shows as Never and can turn back on.
//!
//! CDXC:SessionChat 2026-12-22 DECISION:
//! User (Q2246 to Q2249, the "Compact card" page, after a tester got the card at 20% of a 1M chat):
//! "Automatic but changes per agent lets see what's best for each", "Automatic should be default
//! for everyone. Let's please figure out best values for each context window", "for claude and
//! Codex let's use what they do internally themselves", then on the sizes built from that (Q2258,
//! 80% for every agent) "I like B but please make claude compact at the actual number they do not
//! 294k". So what counts as long is [`automatic_above`]: the size the agent compacts at by itself
//! in that window ([`agent_compacts_at`]), all of it for Claude and 80% of it for the others,
//! never under 100K, where compacting costs more than it saves, nor over 500K. The setting `compactBeforeSendingAbove` can name a size instead. The card says how full
//! the chat is and why it asks. Supersedes Compact chats above (200K for every agent) deciding
//! this card; that size still decides idle chats and workers.
//!
//! CDXC:SessionChat 2026-12-22 DECISION:
//! User: "5s not more please. Unless user hovers on the card before sending the we pause the timer.
//! Very first time we send without compacting if he didn't pick compact." The open card counts down
//! 5 seconds and then runs the user's last pick, kept app-wide in `compactBeforeSendingChoice`
//! (Send now when there is none). The pointer over the card pauses the countdown; typing, a press
//! on the card, or switching away stops it; closing the card ends it. Only a pick the user made is
//! kept, never one the countdown ran. Supersedes the 2026-12-07 card, which counted 10 seconds and
//! compacted when nothing had been picked before.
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
use crate::event::StorageKey;
use crate::questions::drafts::NOTICES_STORE;
use crate::state::{ChatContext, ChatState};
use ghostex_gx_protocol::ChatSource;

/// The setting that names the size, `"auto"` ([`automatic_above`]) unless the user picked one.
pub const ABOVE_SETTING: &str = "compactBeforeSendingAbove";

/// The smallest chat the card asks about: under it, compacting costs more than it saves.
const MIN_ABOVE: u64 = 100_000;

/// The most Automatic waits for, which is also the largest size the setting offers.
const MAX_AUTOMATIC_ABOVE: u64 = 500_000;

/// Automatic's size in a chat whose agent never reported its window.
const UNKNOWN_WINDOW_ABOVE: u64 = 200_000;

/// How far along the way to the agent's own compaction Automatic asks, in percent. Claude's is its
/// own size (the user's decision above).
fn automatic_percent(agent: &str) -> u64 {
    match agent {
        "claude" | "openclaude" => 100,
        _ => 80,
    }
}

/// The largest window Claude Code fills before it compacts, whatever the model's window is.
const CLAUDE_AUTO_WINDOW: u64 = 400_000;
/// What Claude Code keeps free under that window.
const CLAUDE_RESERVE: u64 = 33_000;
/// What Pi and Oh My Pi keep free for the reply.
const PI_RESERVE: u64 = 16_384;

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
/// `{ "choice": "compact-picked" | "send" }`.
pub const REMEMBER_CHOICE_HOST_ACTION: &str = "rememberCompactBeforeSendingChoice";

/// The settings key holding the user's last pick.
pub const CHOICE_SETTING: &str = "compactBeforeSendingChoice";

/// How long the card waits for a pick before running the last one.
pub const COUNTDOWN_MS: f64 = 5_000.0;

/// The saved value of a Compact, then send the user picked.
///
/// CDXC:SessionChat 2026-12-22 WHY:
/// Until Ghostex 14.0.0 the countdown compacted when nothing had been picked and then saved
/// "compact" as if the user had, so a saved "compact" does not say the user picked it. It counts as
/// no pick, and a real one is saved under this value. An older Ghostex reads anything but "send" as
/// Compact, so it needs no second key. A saved "send" was always a press.
/// SEE-ALSO: the hosts that pass the value on: server/src/session_chat_read.rs,
/// apps/desktop/src/app/gx_chat/boot.rs, apps/desktop/src/app/session_chat/host_actions.rs,
/// apps/gpui-web/src/app/chat_host.rs, apps/mobile/app/src/chat/rust/host.ts.
pub const PICKED_COMPACT: &str = "compact-picked";

/// True for a value the card's pick is saved as today.
pub fn is_saved_pick(value: &str) -> bool {
    matches!(value, PICKED_COMPACT | "send")
}

/// The pick the countdown runs: the user's last one, or Send now before any.
pub fn choice(state: &ChatState) -> &'static str {
    match state.core.compact_before_sending_choice.as_deref() {
        Some(PICKED_COMPACT) => "compact",
        _ => "send",
    }
}

const DISMISSED_KEY_PREFIX: &str = "compactCard:";

/// Where "Don't ask again: This chat" is kept: the `notices` store, under its own key.
pub fn dismissed_key(session_key: &str) -> StorageKey {
    StorageKey {
        store: NOTICES_STORE.to_string(),
        suffix: format!("{DISMISSED_KEY_PREFIX}{session_key}"),
    }
}

/// True for this module's record, which the notices family must leave alone.
pub fn is_dismissed_key(key: &StorageKey) -> bool {
    key.store == NOTICES_STORE && key.suffix.starts_with(DISMISSED_KEY_PREFIX)
}

/// Asks once per session whether this chat said "Don't ask again".
pub fn read_dismissed(state: &mut ChatState) -> Option<Effect> {
    let session_key = state.identity.session_key.clone();
    if session_key.is_empty()
        || state.composer.compact_prompt_dismissed_read_for.as_deref() == Some(session_key.as_str())
        || !agent_supports_compact(resolved_agent(state))
    {
        return None;
    }
    state.composer.compact_prompt_dismissed_session = false;
    let key = dismissed_key(&session_key);
    state.composer.compact_prompt_dismissed_read_for = Some(session_key);
    Some(Effect::ReadStorage { key })
}

/// Adopts the stored answer for this session. A "This chat" pressed while the read was on its way
/// stays.
pub fn dismissed_loaded(state: &mut ChatState, key: &StorageKey, value: Option<&str>) {
    if *key != dismissed_key(&state.identity.session_key)
        || !value.is_some_and(|value| !value.is_empty())
    {
        return;
    }
    state.composer.compact_prompt_dismissed_session = true;
    state.core.request_publish();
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

/// The size at which `agent` compacts a chat by itself in a window of `window` tokens, as the
/// window is reported to Ghostex.
///
/// CDXC:SessionChat 2026-12-22 WHY:
/// Read from each agent on 2026-12-22. Claude Code 2.1.354 answered `get_context_usage` with
/// `autoWindow` 400,000 and `autoCompactThreshold` 367,000 on its 1M models, and always 33,000
/// under a smaller window. Codex 0.179.0 compacts at 90% of the model's window
/// (`protocol/src/openai_models.rs`) and reports 95% of that window as its size, so 258,400
/// reported is 244,800; 115 real compactions on this window had a median of 244,611. Grok Build
/// 1.0.116 documents 85%. Hermes takes half the window, or three quarters of one under 512K. Pi
/// and Oh My Pi keep 16,384 tokens free. Cursor and Copilot name no size, so theirs is the window.
pub fn agent_compacts_at(agent: &str, window: u64) -> u64 {
    match agent {
        "claude" | "openclaude" => window
            .min(CLAUDE_AUTO_WINDOW)
            .saturating_sub(CLAUDE_RESERVE),
        "codex" => window * 90 / 95,
        "grok" => window * 85 / 100,
        "hermes" if window < 512_000 => window * 75 / 100,
        "hermes" => window / 2,
        "pi" | "omp" => window.saturating_sub(PI_RESERVE),
        _ => window,
    }
}

/// Automatic: the size at which the card starts asking for `agent` in a window of `window` tokens.
///
/// CDXC:SessionChat 2026-12-22 WHY:
/// At the agent's own size the card seldom shows, since the agent has mostly compacted by then,
/// which is what the user wants for Claude. For the others 80% was measured on a month of real
/// chats: 93% of the Codex chats that got that far were compacted later anyway, so asking there
/// after a break costs little; at 65% it was 88%.
pub fn automatic_above(agent: &str, window: Option<u64>) -> u64 {
    let Some(window) = window.filter(|window| *window > 0) else {
        return UNKNOWN_WINDOW_ABOVE;
    };
    (agent_compacts_at(agent, window) * automatic_percent(agent) / 100)
        .clamp(MIN_ABOVE, MAX_AUTOMATIC_ABOVE)
}

/// The size at which the card asks in this chat: the one the user picked, or Automatic's.
pub fn threshold(state: &ChatState, agent: &str) -> u64 {
    state
        .core
        .compact_before_sending_above
        .as_deref()
        .and_then(|above| above.trim().parse::<u64>().ok())
        .map(|above| above.max(MIN_ABOVE))
        .unwrap_or_else(|| automatic_above(agent, context_window(state)))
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

/// The agent's context window in tokens from `selectedOptions.contextUsage`, when it reports one.
fn context_window(state: &ChatState) -> Option<u64> {
    state
        .session
        .selected_options
        .as_ref()?
        .get("contextUsage")?
        .get("windowSize")?
        .as_f64()
        .filter(|size| size.is_finite() && *size >= 1.0)
        .map(|size| size.round() as u64)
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

/// "330K" for 330,200 tokens, "1M" for 1,000,000, "1.1M" for 1,120,000.
pub fn format_tokens(tokens: u64) -> String {
    if tokens >= 999_500 {
        let millions = format!("{:.1}", tokens as f64 / 1_000_000.0);
        format!("{}M", millions.trim_end_matches(".0"))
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
    if tokens < threshold(state, agent) {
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
    let window = context_window(state);
    let percent = window.map(|window| ((tokens * 100 + window / 2) / window).min(100));
    let size_label = match (window, percent) {
        (Some(window), Some(percent)) => {
            format!(
                "{tokens_label} of {} tokens ({percent}%)",
                format_tokens(window)
            )
        }
        _ => format!("{tokens_label} tokens"),
    };
    let label = state
        .session
        .agent
        .as_deref()
        .or(state.session.session_agent_id.as_deref());
    let name = crate::extras::welcome::chat_agent_name(state, label)
        .unwrap_or_else(|| "the agent".to_string());
    // Under half full, the card says first that it is not about running out of room.
    let reason = if percent.is_some_and(|percent| percent < 50) {
        format!("There is room left, but after a long break {name} reads the whole chat again.")
    } else {
        format!("After a long break {name} reads the whole chat again.")
    };
    let open = state.composer.compact_prompt_open;
    let choice = choice(state);
    // Paused under the pointer, the count stands still at what is left.
    let countdown_seconds = state
        .composer
        .compact_prompt_countdown_left
        .or_else(|| {
            state
                .composer
                .compact_prompt_countdown_until
                .map(|until| until - context.now_ms)
        })
        .filter(|_| open)
        .map(|left| (left / 1000.0).ceil().clamp(1.0, COUNTDOWN_MS / 1000.0) as u32);
    let countdown_label = countdown_seconds.map(|seconds| match choice {
        "send" => format!("Sending in {seconds}s"),
        _ => format!("Compacting in {seconds}s"),
    });
    Some(CompactBeforeSendOffer {
        open,
        tokens,
        tokens_label,
        size_label: Some(size_label),
        idle_label,
        title: "Compact before sending?".to_string(),
        detail: format!("{reason} Compacting takes about a minute and uses less on long tasks, but some detail is lost."),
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
        state.composer.compact_prompt_countdown_left = None;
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
    let running = state.composer.compact_prompt_countdown_until.take();
    let paused = state.composer.compact_prompt_countdown_left.take();
    if running.or(paused).is_some() {
        state.core.request_publish();
    }
    state.core.timers.cancel(COMPACT_COUNTDOWN_TIMER);
}

/// The pointer came over the card (`over`) or left it: the countdown stands still under it and
/// goes on from there afterwards. One already stopped stays stopped.
pub fn hover(state: &mut ChatState, context: &ChatContext, over: bool) {
    let composer = &mut state.composer;
    if over {
        let Some(until) = composer.compact_prompt_countdown_until.take() else {
            return;
        };
        composer.compact_prompt_countdown_left = Some((until - context.now_ms).max(1.0));
        state.core.timers.cancel(COMPACT_COUNTDOWN_TIMER);
    } else {
        let Some(left) = composer.compact_prompt_countdown_left.take() else {
            return;
        };
        composer.compact_prompt_countdown_until = Some(context.now_ms + left);
    }
    state.core.request_publish();
}

/// Keeps a Send or Compact made while the card is open as the app-wide pick, saving it through
/// the host when it differs from the one already kept.
pub fn remember_pick(
    state: &mut ChatState,
    kind: &crate::action::ActionKind,
    text: &str,
) -> Vec<Effect> {
    use crate::action::ActionKind;
    // A slash command goes past the card and is not a pick, and neither is what the countdown ran.
    if !state.composer.compact_prompt_open
        || state.composer.compact_prompt_auto_run.is_some()
        || text.trim_start().starts_with('/')
    {
        return Vec::new();
    }
    let picked = match *kind {
        ActionKind::Compact => PICKED_COMPACT,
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

/// Handles "Don't ask again": `"session"` stops asking in this chat for good; `"always"` turns off
/// `offerCompactBeforeSending` through a host action.
pub fn dismiss(state: &mut ChatState, scope: &str) -> Vec<Effect> {
    state.composer.compact_prompt_open = false;
    hold(state);
    state.core.request_publish();
    if scope == "always" {
        state.core.offer_compact_before_sending_from_host = true;
        state.core.offer_compact_before_sending = Some(false);
        return vec![Effect::HostAction {
            action: DISABLE_OFFER_HOST_ACTION.to_string(),
            params: Box::new(json!({})),
        }];
    }
    state.composer.compact_prompt_dismissed_session = true;
    vec![Effect::WriteStorage {
        key: dismissed_key(&state.identity.session_key),
        value: Some("1".to_string()),
        durable: true,
    }]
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
