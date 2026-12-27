//! Whether somebody is using this computer, and since when: the last keyboard or mouse input that
//! was not an agent's own, a locked or sleeping screen, and the signs that count without input
//! (a full-screen film or game with sound, a call, a game controller, Remote screen).

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde_json::Value;

/// What the operating system says about input right now.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) enum Input {
    /// The last input, by any device or program, at this time (epoch milliseconds).
    At(i64),
    /// No input since this program began watching; earlier input is unknown.
    NoneYet,
    /// No screen here (a server, SSH only): the last time someone typed over SSH, if anyone did.
    NoScreen(Option<i64>),
    /// There is a screen, but nothing here can read its input.
    Unknown,
}

/// One look at the computer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    pub(crate) input: Input,
    /// The last input from a real keyboard or mouse, where the system tells them apart (macOS).
    pub(crate) hardware_at: Option<i64>,
    /// Since when every input has been seen here; with no input of the user's in all that time,
    /// they have been away at least that long.
    pub(crate) watching_since: i64,
    /// The screen is locked or asleep.
    pub(crate) screen_off: bool,
    /// In use without input. Why stays on this computer.
    pub(crate) busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    InUse,
    Away,
    /// Missing or unreliable: never reported as free.
    NotSure,
}

impl Use {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Use::InUse => "inUse",
            Use::Away => "away",
            Use::NotSure => "notSure",
        }
    }

    pub(crate) fn from_word(word: &str) -> Self {
        match word {
            "inUse" => Use::InUse,
            "away" => Use::Away,
            _ => Use::NotSure,
        }
    }
}

/// An agent's tool that types or clicks on this computer, while it runs.
struct AgentInput {
    key: String,
    from: i64,
    /// `None` while the tool still runs.
    to: Option<i64>,
}

/// An input this soon after the tool ended still counts as the tool's: the reading and the hook
/// arrive a moment after the click.
const AGENT_INPUT_TAIL_MS: i64 = 2_000;
/// The hook that starts the span arrives before the click, but the two clocks are read apart.
const AGENT_INPUT_LEAD_MS: i64 = 300;
/// A tool whose end never arrived stops hiding input after this long.
const AGENT_INPUT_OPEN_MAX_MS: i64 = 10 * 60 * 1_000;
const AGENT_INPUT_KEPT: usize = 64;

/// How long a quick touch counts as somebody being here.
const TOUCH_COUNTS_MS: i64 = 2 * 60 * 1_000;
/// Input that goes on for this long, with no gap as long as the above, is real use.
const REAL_USE_AFTER_MS: i64 = 60 * 1_000;

/// CDXC:FreeComputers 2026-12-26 DECISION:
/// User, about a MacBook they only touch from time to time while they work on another Mac ("i do touch it from time to time but maybe that's messing up the agents speed thinking i'm there"), picked "Short touch 2 minutes, real use 15": a quick touch counts for 2 minutes; once the computer has been used for a minute or more, it stays the user's until "I'm away after" (15 minutes) has passed since their last touch. It decides both when heavy work may start and when running work is slowed. Before this, every touch counted for the full 15 minutes.
#[derive(Default)]
pub(crate) struct Tracker {
    /// The last input that was the user's.
    user_at: Option<i64>,
    /// When the current stretch of use began.
    used_since: Option<i64>,
    /// That stretch is real use, not a quick touch.
    real_use: bool,
    /// When the screen went off; only input after it counts as somebody being back.
    screen_off_at: Option<i64>,
    busy_at: Option<i64>,
    agent_input: VecDeque<AgentInput>,
    /// The newest input that was an agent's. It stays theirs after its span is dropped above.
    agent_at: Option<i64>,
}

impl Tracker {
    fn agent_began(&mut self, key: &str, now: i64) {
        self.agent_ended(key, now);
        self.agent_input.push_back(AgentInput {
            key: key.to_string(),
            from: now,
            to: None,
        });
        while self.agent_input.len() > AGENT_INPUT_KEPT {
            self.agent_input.pop_front();
        }
    }

    fn agent_ended(&mut self, key: &str, now: i64) {
        for span in &mut self.agent_input {
            if span.to.is_none() && span.key == key {
                span.to = Some(now);
            }
        }
    }

    fn was_agent(&self, at: i64) -> bool {
        self.agent_input.iter().any(|span| {
            let end = span
                .to
                .unwrap_or(span.from + AGENT_INPUT_OPEN_MAX_MS)
                .saturating_add(AGENT_INPUT_TAIL_MS);
            at >= span.from - AGENT_INPUT_LEAD_MS && at <= end
        })
    }

    /// How long after the last input the user still counts as here.
    fn counts_for(&self, away_after_ms: i64) -> i64 {
        if self.real_use {
            away_after_ms
        } else {
            away_after_ms.min(TOUCH_COUNTS_MS)
        }
    }

    fn user_input(&mut self, at: i64, watching_since: i64, away_after_ms: i64) {
        if self.user_at.is_some_and(|last| at <= last) {
            return;
        }
        let continues = self.user_at.is_some_and(|last| {
            at - last < self.counts_for(away_after_ms) && self.screen_off_at.is_none()
        });
        if !continues {
            // Right after gxserver starts nobody knows what came before the first input, so it
            // may well be the end of an hour's work.
            self.real_use = self.user_at.is_none() && at - watching_since < away_after_ms;
        }
        let since = match self.used_since {
            Some(since) if continues => since,
            _ => at,
        };
        self.used_since = Some(since);
        self.real_use |= at - since >= REAL_USE_AFTER_MS;
        self.user_at = Some(at);
        if self.screen_off_at.is_some_and(|off| at > off) {
            self.screen_off_at = None;
        }
    }

    /// When the newest input of `look` came, unless an agent made it.
    pub(super) fn person_input(&self, look: Look) -> Option<i64> {
        match look.input {
            Input::At(at) | Input::NoScreen(Some(at)) if !self.was_agent(at) => Some(at),
            _ => None,
        }
    }

    /// Takes one look in and answers the state and since when (epoch milliseconds, `None` when
    /// only a lower bound or nothing is known).
    pub(crate) fn look(&mut self, look: Look, now: i64, away_after_ms: i64) -> (Use, Option<i64>) {
        if let Some(at) = look.hardware_at {
            self.user_input(at, look.watching_since, away_after_ms);
        }
        if let Input::At(at) | Input::NoScreen(Some(at)) = look.input {
            if self.was_agent(at) {
                self.agent_at = self.agent_at.max(Some(at));
            } else if self.agent_at < Some(at) {
                self.user_input(at, look.watching_since, away_after_ms);
            }
        }
        if look.screen_off {
            let off_at = *self.screen_off_at.get_or_insert(now);
            // Input that comes while the screen is still off (a key that is about to wake it)
            // clears `screen_off_at` above and is set again here, so the time stays honest.
            self.busy_at = None;
            self.used_since = None;
            return (Use::Away, Some(off_at));
        }
        if look.busy {
            let since = self.busy_at.or(self.used_since).unwrap_or(now);
            self.busy_at = Some(since);
            self.used_since = Some(since);
            // The film or call counts as being here until it ends, and as real use.
            self.real_use = true;
            self.user_at = Some(self.user_at.unwrap_or(now).max(now));
            self.screen_off_at = None;
            return (Use::InUse, Some(since));
        }
        self.busy_at = None;
        if let Some(at) = self.user_at {
            let left = self.screen_off_at.is_some_and(|off| at <= off);
            if now - at < self.counts_for(away_after_ms) && !left {
                return (Use::InUse, self.used_since.or(Some(at)));
            }
            self.used_since = None;
            if look.input == Input::Unknown {
                return (Use::NotSure, None);
            }
            return (Use::Away, Some(self.screen_off_at.unwrap_or(at)));
        }
        match look.input {
            Input::Unknown => (Use::NotSure, None),
            // No input of the user's since the watch began; what came before is unknown.
            Input::At(_) | Input::NoneYet => match self.screen_off_at {
                Some(off) => (Use::Away, Some(off)),
                None if now - look.watching_since >= away_after_ms => {
                    (Use::Away, Some(look.watching_since))
                }
                None => (Use::NotSure, None),
            },
            Input::NoScreen(_) => (Use::Away, None),
        }
    }
}

pub(super) fn tracker() -> MutexGuard<'static, Tracker> {
    static TRACKER: OnceLock<Mutex<Tracker>> = OnceLock::new();
    TRACKER
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether the program at `path` is the Ghostex app, in any of its builds.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn is_ghostex_program(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.to_ascii_lowercase().starts_with("ghostex"))
}

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// An agent's tool call as its hook reports it: input made while a tool that drives this computer
/// runs is the agent's, not the user's.
///
/// CDXC:FreeComputers 2026-12-23 WHY:
/// "Real keyboards only" can't be the rule on Linux: m7-arch has no keyboard or mouse of its own, all of the user's input comes in through TwinDesk and Remote screen as virtual devices, so it would read as free all day. The desktop also never says which program made an input. The agent's own hook does say when a tool that clicks or types starts and ends, so input inside that span is left out. An agent driven outside Ghostex has no hook here and reads as the user, which errs on the side of "in use". macOS also tells hardware input apart, which always counts (input_macos.rs).
pub(crate) fn note_agent_tool(params: &serde_json::Map<String, Value>) {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let event = text("eventName")
        .to_ascii_lowercase()
        .replace(['_', '-'], "");
    let began = matches!(event.as_str(), "pretooluse" | "beforetool");
    let ended = matches!(
        event.as_str(),
        "posttooluse" | "posttoolusefailure" | "aftertool"
    );
    let over = matches!(event.as_str(), "stop" | "sessionend" | "stopfailure");
    if !(began || ended || over) {
        return;
    }
    let session = format!("{}/{}", text("projectId"), text("sessionId"));
    let now = now_ms();
    if over {
        // Nothing of this session still drives the computer.
        let prefix = format!("{session}/");
        for span in &mut tracker().agent_input {
            if span.to.is_none() && span.key.starts_with(&prefix) {
                span.to = Some(now);
            }
        }
        return;
    }
    if !drives_this_computer(text("toolName"), params.get("toolInput")) {
        return;
    }
    let key = format!("{session}/{}", text("toolUseId"));
    if began {
        tracker().agent_began(&key, now);
    } else {
        tracker().agent_ended(&key, now);
    }
}

/// The same from a Native agent's host, which has no hooks (acp/screen_input.rs): it reports only
/// tools that drive the screen, with the time it saw them start and end.
pub(crate) fn note_native_tool(
    project_id: &str,
    session_id: &str,
    params: &serde_json::Map<String, Value>,
) {
    let tool = params
        .get("toolUseId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let now = now_ms();
    let at = params
        .get("at")
        .and_then(Value::as_i64)
        .map_or(now, |at| at.clamp(now - 10_000, now));
    let key = format!("{project_id}/{session_id}/{tool}");
    if params.get("began").and_then(Value::as_bool) == Some(true) {
        tracker().agent_began(&key, at);
    } else {
        tracker().agent_ended(&key, at);
    }
}

/// Tools that move the pointer or press keys on this computer's own screen.
pub(crate) fn drives_this_computer(tool: &str, input: Option<&Value>) -> bool {
    let tool = tool.to_ascii_lowercase();
    if [
        "cua-driver",
        "cua_driver",
        "computer-use",
        "computer_use",
        "spaceo",
        "peekaboo",
    ]
    .iter()
    .any(|name| tool.contains(name))
        || tool == "computer"
    {
        return true;
    }
    let Some(command) = input
        .and_then(|input| input.get("command").or_else(|| input.get("cmd")))
        .map(|command| match command {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
    else {
        return false;
    };
    command
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .any(|word| {
            matches!(
                word,
                "cua-driver"
                    | "spaceo"
                    | "wtype"
                    | "ydotool"
                    | "dotool"
                    | "xdotool"
                    | "wlrctl"
                    | "cliclick"
                    | "osascript"
                    | "SendKeys"
                    | "SendInput"
                    | "sendshortcut"
            )
        })
}
