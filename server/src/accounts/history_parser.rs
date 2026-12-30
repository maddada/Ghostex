use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::model::Provider;

/// Which agent's log a record came from, in the order Usage lists the agents. Only Claude and
/// Codex are a `Provider` (accounts run, switch and pick sessions only for them); the Usage window
/// counts the others' tokens beside them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Source {
    Claude,
    Codex,
    Antigravity,
    OpenCode,
    Grok,
    OpenClaude,
    Pi,
    Omp,
    Kimi,
    CommandCode,
    CodeBuddy,
    Dsh,
    ZCode,
    Hermes,
    Empryo,
    Amp,
    Cursor,
    Copilot,
    Goose,
    Mux,
}

impl Source {
    /// Every agent the Usage window reads, in its order (usage_summary.rs).
    pub const ALL: [Source; 20] = [
        Source::Claude,
        Source::Codex,
        Source::Antigravity,
        Source::OpenCode,
        Source::Grok,
        Source::OpenClaude,
        Source::Pi,
        Source::Omp,
        Source::Kimi,
        Source::CommandCode,
        Source::CodeBuddy,
        Source::Dsh,
        Source::ZCode,
        Source::Hermes,
        Source::Empryo,
        Source::Amp,
        Source::Cursor,
        Source::Copilot,
        Source::Goose,
        Source::Mux,
    ];

    /// The provider id clients see; for the newer agents, the agent id Ghostex launches them by.
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::OpenCode => "opencode",
            Self::Grok => "grok",
            Self::OpenClaude => "openclaude",
            Self::Pi => "pi",
            Self::Omp => "omp",
            Self::Kimi => "kimi",
            Self::CommandCode => "command-code",
            Self::CodeBuddy => "codebuddy",
            Self::Dsh => "dsh",
            Self::ZCode => "zcode",
            Self::Hermes => "hermes-agent",
            Self::Empryo => "empryo",
            Self::Amp => "amp",
            Self::Cursor => "cursor",
            Self::Copilot => "copilot",
            Self::Goose => "goose",
            Self::Mux => "mux",
        }
    }

    /// The name Usage shows for the agent.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::OpenCode => "OpenCode",
            Self::Grok => "Grok Build",
            Self::OpenClaude => "OpenClaude",
            Self::Pi => "Pi",
            Self::Omp => "OMP",
            Self::Kimi => "Kimi Code",
            Self::CommandCode => "Command Code",
            Self::CodeBuddy => "CodeBuddy",
            Self::Dsh => "DeepSeek Harness",
            Self::ZCode => "ZCode",
            Self::Hermes => "Hermes",
            Self::Empryo => "Empryo",
            Self::Amp => "Amp",
            Self::Cursor => "Cursor",
            Self::Copilot => "Copilot",
            Self::Goose => "Goose",
            Self::Mux => "Mux",
        }
    }

    /// Whether its records are Claude Code transcript lines (OpenClaude writes Claude's format).
    pub fn claude_format(self) -> bool {
        matches!(self, Self::Claude | Self::OpenClaude)
    }

    /// Whether its records are Pi session lines (OMP is a Pi fork with the same format).
    pub fn pi_format(self) -> bool {
        matches!(self, Self::Pi | Self::Omp)
    }

    /// Whether its files are read whole whenever they change (a database, a file rewritten in
    /// place, or a log whose rewound answers are known only from its end), not line by line.
    pub fn read_whole(self) -> bool {
        matches!(
            self,
            Self::OpenCode
                | Self::Grok
                | Self::CommandCode
                | Self::Dsh
                | Self::ZCode
                | Self::Hermes
                | Self::Amp
                | Self::Cursor
                | Self::Copilot
                | Self::Goose
                | Self::Mux
        )
    }

    /// Whether its records sit in one store for every conversation, so a scoped answer keeps
    /// only the records of conversations it counts (usage_summary.rs).
    pub fn shared_store(self) -> bool {
        matches!(
            self,
            Self::OpenCode | Self::ZCode | Self::Hermes | Self::Cursor | Self::Goose
        )
    }

    /// Whether what was read stays when the files no longer hold it: ZCode and Hermes delete old
    /// usage, so gxserver keeps what it read while it runs.
    pub fn keeps_pruned(self) -> bool {
        matches!(self, Self::ZCode | Self::Hermes)
    }

    /// The agent's line, dot and bar colour in Usage's Cost and Tokens: (dark theme, light theme).
    ///
    /// CDXC:AgentProviders 2026-12-05 WHY:
    /// The computer's Usage window and the phone used to hard-code each agent's name and colour, so
    /// every new agent also needed a phone update. The server now sends them with each agent
    /// (`name`, `color`, `colorLight`, `icon` in `totals.agents`), and both clients list the agents
    /// it sends, in its order. Claude #d97757, Codex #8cbbe8 (2026-09-12) and Antigravity #5bbf7a
    /// (2026-12-04) keep the colours the clients drew them with.
    /// SEE-ALSO: apps/desktop/src/app/window/usage_window/data.rs (`agents`), the phone's
    /// src/usage/costSummary.ts (`usageAgents`).
    pub fn colors(self) -> (&'static str, &'static str) {
        match self {
            Self::Claude => ("#d97757", "#b85a3a"),
            Self::Codex => ("#8cbbe8", "#285b8c"),
            Self::Antigravity => ("#5bbf7a", "#2f8a4e"),
            Self::OpenCode => ("#c792ea", "#7e4fa6"),
            Self::Grok => ("#e5c07b", "#9a7413"),
            Self::OpenClaude => ("#e06c9f", "#a8336a"),
            Self::Pi => ("#56c8d8", "#1d7f91"),
            Self::Omp => ("#b5d65a", "#5f7f12"),
            Self::Kimi => ("#8f7bff", "#5a45d6"),
            Self::CommandCode => ("#3cc7a8", "#16806a"),
            Self::CodeBuddy => ("#5b8cff", "#2b5cc9"),
            Self::Dsh => ("#ef6b6b", "#b33a3a"),
            Self::ZCode => ("#c8ccd4", "#5b6170"),
            Self::Hermes => ("#e879f9", "#a21caf"),
            Self::Empryo => ("#d4a373", "#8a5a2b"),
            Self::Amp => ("#f26d5b", "#c0392b"),
            Self::Cursor => ("#4a90e2", "#2563eb"),
            Self::Copilot => ("#8957e5", "#6e40c9"),
            Self::Goose => ("#38bdf8", "#0284c7"),
            Self::Mux => ("#f59e0b", "#b45309"),
        }
    }

    /// The agent's logo, as the apps' agent icon ids name it (`agent-icons/<icon>.svg`).
    pub fn icon(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity-cli",
            Self::OpenCode => "opencode",
            Self::Grok => "grok-build",
            Self::OpenClaude => "openclaude",
            Self::Pi => "pi",
            Self::Omp => "omp",
            Self::Kimi => "kimi",
            Self::CommandCode => "command-code",
            Self::CodeBuddy => "codebuddy",
            Self::Dsh => "dsh",
            Self::ZCode => "zcode",
            Self::Hermes => "hermes-agent",
            Self::Empryo => "empryo",
            Self::Amp => "amp-cli",
            Self::Cursor => "cursor-cli",
            Self::Copilot => "copilot",
            Self::Goose => "goose",
            Self::Mux => "mux",
        }
    }
}

impl From<Provider> for Source {
    fn from(provider: Provider) -> Self {
        match provider {
            Provider::Claude => Self::Claude,
            Provider::Codex => Self::Codex,
            Provider::Grok => Self::Grok,
        }
    }
}

#[derive(Clone)]
pub(super) struct Entry {
    pub key: String,
    pub day: NaiveDate,
    pub tokens: u64,
    pub sidechain: bool,
    /// When the record was written (Unix seconds), for the Usage window's hourly and daily buckets.
    pub at: i64,
    /// The model that answered, as the transcript names it ("" when the transcript has none).
    pub model: String,
    /// The conversation the record belongs to, for the Usage window's session counts.
    pub session: String,
    pub parts: Parts,
    /// The dollars the agent itself recorded for the answer, where it records one; Usage uses it
    /// only for a model with no known price (usage_summary.rs `aggregate`).
    pub own_cost: Option<f64>,
}

/// One record's tokens by type, priced separately (usage_summary.rs). Codex counts its cached input
/// inside `input_tokens`; here `input` is always the uncached part, so the four add up.
#[derive(Clone, Copy, Default)]
pub(super) struct Parts {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
}

#[derive(Default)]
pub(super) struct Parser {
    session: Option<String>,
    saw_meta: bool,
    replay: bool,
    created: Option<i64>,
    previous: Option<u64>,
    detailed: bool,
    /// Codex names the model in each turn's `turn_context`; its usage records don't.
    model: String,
    /// Kimi Code names the real model on the request line before each usage line.
    kimi: super::history_kimi::State,
    /// Empryo's ledger lines read so far, which key its id-less lines.
    ledger_lines: u64,
}

/// What the parser of a Claude or Codex transcript has to remember between two starts to count on
/// (history_kept.rs). Without the model, which only the Usage window shows.
#[derive(Serialize, Deserialize)]
pub(super) struct KeptParser<S> {
    session: Option<S>,
    saw_meta: bool,
    replay: bool,
    created: Option<i64>,
    previous: Option<u64>,
    detailed: bool,
}

fn stamp(value: &Value) -> Option<DateTime<chrono::FixedOffset>> {
    DateTime::parse_from_rfc3339(value.as_str()?).ok()
}

fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

fn codex_tokens(value: &Value) -> u64 {
    // Cached input and reasoning output are subsets, not additional tokens.
    number(value, "input_tokens").saturating_add(number(value, "output_tokens"))
}

fn codex_parts(value: &Value) -> Parts {
    let cache_read = number(value, "cached_input_tokens");
    let cache_write = number(value, "cache_write_input_tokens");
    Parts {
        input: number(value, "input_tokens")
            .saturating_sub(cache_read)
            .saturating_sub(cache_write),
        cache_read,
        cache_write,
        output: number(value, "output_tokens"),
    }
}

fn present(value: &Value) -> bool {
    !value.is_null() && value.as_str().is_none_or(|s| !s.trim().is_empty())
}

impl Parser {
    pub fn kept(&self) -> KeptParser<&str> {
        KeptParser {
            session: self.session.as_deref(),
            saw_meta: self.saw_meta,
            replay: self.replay,
            created: self.created,
            previous: self.previous,
            detailed: self.detailed,
        }
    }

    pub fn from_kept(kept: KeptParser<String>) -> Self {
        Self {
            session: kept.session,
            saw_meta: kept.saw_meta,
            replay: kept.replay,
            created: kept.created,
            previous: kept.previous,
            detailed: kept.detailed,
            ..Self::default()
        }
    }

    pub fn relevant(source: Source, line: &[u8]) -> bool {
        let prefix = &line[..line.len().min(220)];
        match source {
            // CDXC:AgentProviders 2026-11-05 WHY: sliding a 7-byte window over every byte of every
            // line (tool output lines run to megabytes) was most of gxserver's first minute after a
            // start, about 27 of 38 CPU-seconds (measured 2026-11-05, issues-1027/macos-perf); the
            // standard library's substring search finds the same answer many times faster.
            Source::Claude | Source::OpenClaude | Source::Pi | Source::Omp => {
                match std::str::from_utf8(line) {
                    Ok(text) => text.contains("\"usage\""),
                    Err(_) => line.windows(7).any(|w| w == b"\"usage\""),
                }
            }
            Source::Antigravity => super::history_antigravity::relevant(line),
            Source::Kimi => super::history_kimi::relevant(line),
            Source::CodeBuddy => super::history_codebuddy::relevant(line),
            Source::Empryo => super::history_empryo::relevant(line),
            // Read whole (`Source::read_whole`), never line by line.
            Source::OpenCode
            | Source::Grok
            | Source::CommandCode
            | Source::Dsh
            | Source::ZCode
            | Source::Hermes
            | Source::Amp
            | Source::Cursor
            | Source::Copilot
            | Source::Goose
            | Source::Mux => false,
            Source::Codex => [
                b"session_meta".as_slice(),
                b"turn_context",
                b"task_started",
                b"token_count",
                b"token_usage_record",
            ]
            .iter()
            .any(|s| prefix.windows(s.len()).any(|w| w == *s)),
        }
    }

    /// CDXC:AgentProviders 2026-09-11 WHY:
    /// Shared homes and copied conversations repeat usage records. Claude message IDs and Codex response IDs deduplicate them across files; cumulative counters deduplicate older Codex logs.
    /// Codex forks replay parent counters with new timestamps, so those counters seed the baseline until the child's first live task. Detailed response records replace the subsequent summary counters.
    ///
    /// A change to how Claude's or Codex's records count needs a new `VERSION` in history_kept.rs.
    pub fn observe(&mut self, source: Source, line: &[u8], file: &str) -> Option<Entry> {
        // Most transcript bytes are tool output. Avoid parsing their JSON trees.
        if !Self::relevant(source, line) {
            return None;
        }
        if source == Source::Antigravity {
            return super::history_antigravity::observe(line, file);
        }
        if source.pi_format() {
            return super::history_pi::observe(line, file);
        }
        match source {
            Source::Kimi => return super::history_kimi::observe(&mut self.kimi, line, file),
            Source::CodeBuddy => return super::history_codebuddy::observe(line, file),
            Source::Empryo => {
                self.ledger_lines += 1;
                return super::history_empryo::observe(line, file, self.ledger_lines);
            }
            _ => {}
        }
        let record: Value = serde_json::from_slice(line).ok()?;
        let timestamp = stamp(&record["timestamp"]);
        if source.claude_format() {
            if record["type"] != "assistant" || record["message"]["model"] == "<synthetic>" {
                return None;
            }
            let usage = &record["message"]["usage"];
            let tokens = [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .iter()
            .fold(0u64, |sum, key| sum.saturating_add(number(usage, key)));
            if tokens == 0 {
                return None;
            }
            let key = record["message"]["id"]
                .as_str()
                .or_else(|| record["uuid"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| hex::encode(Sha256::digest(line)));
            let timestamp = timestamp?;
            return Some(Entry {
                key,
                day: timestamp.with_timezone(&Local).date_naive(),
                tokens,
                sidechain: record["isSidechain"] == true,
                at: timestamp.timestamp(),
                model: record["message"]["model"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                session: record["sessionId"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| file.to_owned()),
                parts: Parts {
                    input: number(usage, "input_tokens"),
                    cache_read: number(usage, "cache_read_input_tokens"),
                    cache_write: number(usage, "cache_creation_input_tokens"),
                    output: number(usage, "output_tokens"),
                },
                own_cost: None,
            });
        }
        let payload = &record["payload"];
        let kind = record["type"].as_str()?;
        if kind == "session_meta" && !self.saw_meta {
            self.saw_meta = true;
            self.session = payload["id"].as_str().map(str::to_owned);
            self.created = timestamp.map(|t| t.timestamp());
            self.replay = present(&payload["forked_from_id"])
                || present(&payload["parent_thread_id"])
                || payload["thread_source"] == "subagent"
                || present(&payload["source"]["subagent"]);
            return None;
        }
        if kind == "turn_context" {
            if let Some(model) = payload["model"].as_str().filter(|m| !m.is_empty()) {
                self.model = model.to_owned();
            }
            return None;
        }
        if kind == "event_msg" && payload["type"] == "task_started" {
            if let (Some(started), Some(created)) = (
                payload["started_at"].as_f64(),
                self.created.or_else(|| timestamp.map(|t| t.timestamp())),
            ) {
                if started >= created as f64 {
                    self.replay = false;
                }
            }
            return None;
        }
        let (key, tokens, parts) = if kind == "token_usage_record" {
            self.detailed = true;
            if self.replay {
                return None;
            }
            let response = payload["response_id"].as_str()?;
            (
                format!("response:{response}"),
                codex_tokens(&payload["usage"]),
                codex_parts(&payload["usage"]),
            )
        } else if kind == "event_msg" && payload["type"] == "token_count" && !self.detailed {
            let info = &payload["info"];
            if !info.is_object() {
                return None;
            }
            let totals = info["total_token_usage"]
                .as_object()
                .map(|_| codex_tokens(&info["total_token_usage"]));
            let previous = self.previous;
            if let Some(total) = totals {
                self.previous = Some(total);
            }
            if self.replay || totals.is_some_and(|t| Some(t) == previous) {
                return None;
            }
            let last = &info["last_token_usage"];
            let (tokens, parts) = if last.is_object() {
                (codex_tokens(last), codex_parts(last))
            } else {
                // An old log with only running totals: its type split is unknown, so the whole
                // step counts as uncached input (priced at the input rate).
                let tokens = totals?.saturating_sub(previous.unwrap_or(0));
                (
                    tokens,
                    Parts {
                        input: tokens,
                        ..Parts::default()
                    },
                )
            };
            let session = self.session.as_deref().unwrap_or(file);
            let snapshot = totals
                .map(|t| t.to_string())
                .unwrap_or_else(|| hex::encode(Sha256::digest(line)));
            (format!("{session}:{snapshot}"), tokens, parts)
        } else {
            return None;
        };
        if tokens == 0 {
            return None;
        }
        let timestamp = timestamp?;
        Some(Entry {
            key,
            day: timestamp.with_timezone(&Local).date_naive(),
            tokens,
            sidechain: false,
            at: timestamp.timestamp(),
            model: self.model.clone(),
            session: self.session.clone().unwrap_or_else(|| file.to_owned()),
            parts,
            own_cost: None,
        })
    }
}
