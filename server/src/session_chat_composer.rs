/*
CDXC:SessionChat 2026-08-26:
POSITIVE evidence that an agent CLI's input box is on screen and accepting
input, as opposed to the negative evidence session_chat_notice/ collects.

The two are not the same question and cannot be answered by one detector. A
notice rule says "this specific screen — a trust dialog, an expired login, a
usage limit — is known to eat input". Silence from that catalog is not proof
that a composer exists: a CLI that is still booting, painting an auth screen we
have no rule for, or sitting on a dialog shipped after our last catalog update
looks exactly like a healthy idle agent to it. Every one of those swallowed a
chat message, and the user only learned about it from a delivery-failed banner
minutes later.

So this module asks the opposite question and requires an answer: WHERE is the
composer? Each supported CLI paints identifying chrome around its input box.
Codex also needs VT styles to distinguish its enabled composer from menu rows
and disabled placeholders. Three outcomes:

  - `Ready`    — the composer's own chrome is on screen.
  - `NotReady` — the agent HAS a known signature and it is absent, so something
                 else owns the screen. Refuse the send.
  - `Unknown`  — no signature for this agent, or the screen could not be read.
                 FAIL OPEN for unmeasured agents; Grok and Codex require positive evidence.
                 Other callers proceed, because a detector that
                 cannot see must never be the thing that blocks a message.

Signatures were measured on 2026-08-26 against live CLIs, in three states each
(just launched, trust accepted, one message exchanged). Two rules came out of
that measurement and are load-bearing:

  - Scan the WHOLE visible capture, not the bottom rows. opencode paints its
    composer MID-SCREEN on a fresh start and only migrates downward after the
    first reply, and Claude/pi/omp all sit above a user-customizable statusline
    whose height this daemon cannot know. Nothing here may index from the
    bottom row.
  - A marker glyph alone is never a signature. codex's trust dialog draws its
    selected option with the same `›` its composer uses (`› 1. Yes, continue`),
    and copilot's draws `❯ 1. Yes` with the same `❯`. Every marker match is
    therefore filtered against the numbered-option shape, and most are further
    required to sit inside the frame the composer draws around itself.

A blocking notice always wins over a matched signature: cursor keeps its
answered trust dialog scrolled above a live composer, and grok paints its
composer while the start menu is still up, so "the box exists" and "the box is
what the next keystroke reaches" are different claims.
*/

use std::time::{Duration, Instant};

use crate::agents::identity::normalize_agent_id;
use crate::domain::DomainRepository;
use crate::paths::GxserverPaths;
use crate::session_chat_notice::SessionChatTerminalNotice;
use crate::session_chat_options::{normalize_spaces, strip_ansi_sgr};
use crate::storage::open_gxserver_database;

#[path = "session_chat_composer_input.rs"]
mod input;
pub(crate) use input::antigravity_composer_lines;
pub(crate) use input::claude_frame_without_marker;
pub(crate) use input::omp_composer::{omp_paste_chip_shown, OMP_NAV_CURSOR_GLYPHS};
pub use input::{claude_composer_draft, session_chat_composer_input, SessionChatComposerInput};
pub(crate) use input::{
    empryo_composer_busy, empryo_input_head, empryo_input_unfocused, empryo_tab_bar,
};

/// The row Hermes's live composer starts on, the one readiness reads, or `None` when it is not on screen.
pub(crate) fn hermes_composer_row(screen_text: &str) -> Option<usize> {
    let raw_lines: Vec<_> = screen_text.lines().map(strip_ansi_sgr).collect();
    input::hermes_input_region(&raw_lines).map(|region| region.start)
}

/// The first row OMP's live composer draws on an untrimmed, ANSI-stripped screen (its top chrome, or its input's first row for the shapes without any), found by the shapes `omp_input_region` reads, or `None` when it is not on screen.
pub(crate) fn omp_composer_top_row(lines: &[String]) -> Option<usize> {
    input::omp_composer::omp_composer_top(lines)
}

/// Non-blank lines kept from the bottom of a capture. Wide enough to hold
/// opencode's mid-screen composer plus the banner above it on an 80x24 pane.
const SESSION_CHAT_COMPOSER_SCAN_LINES: usize = 120;

/// Screen tail attached to a readiness verdict, so a client can show WHAT is in
/// the terminal instead of asking for a second capture.
pub const SESSION_CHAT_COMPOSER_TAIL_LINES: usize = 30;

/// Shortest line that can be a full-width rule or block frame. Below this a run
/// of `─` is a inline separator inside prose, not composer chrome.
const SESSION_CHAT_COMPOSER_MIN_RULE_CHARS: usize = 20;

/// Poll cadence for every composer wait. Matches the paste-verification poll:
/// fast enough that a composer that paints in 300ms is not made to wait a
/// second, slow enough that a stuck CLI costs a handful of socket reads.
pub const SESSION_CHAT_COMPOSER_POLL_MS: u64 = 150;

// ---------------------------------------------------------------------------
// Verdict
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionChatComposerState {
    /// The composer's chrome is on screen.
    Ready,
    /// This agent has a signature and it is absent, or a blocking notice owns
    /// the screen.
    NotReady,
    /// Nothing can be concluded — no signature for this agent, or no readable
    /// screen. Callers FAIL OPEN on this.
    #[default]
    Unknown,
}

impl SessionChatComposerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NotReady => "notReady",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionChatComposerReadiness {
    pub state: SessionChatComposerState,
    /// User-facing sentence, set only for `NotReady`.
    pub reason: Option<String>,
    /// Newest `SESSION_CHAT_COMPOSER_TAIL_LINES` non-blank screen lines,
    /// ANSI-stripped, oldest first — the evidence behind the verdict.
    pub screen_tail: Vec<String>,
    /// This exact blocking screen is navigation chrome the send path safely
    /// closes (Escape for Claude's panels, Ctrl+C for Codex's side
    /// conversation), rather than a question or decision the user must answer.
    dismissible: bool,
    /// The agent's input box is not drawn at all: no dialog, panel or notice stands in its place.
    input_box_absent: bool,
    /// The panel is Claude's self-drafted feedback card (session_chat_claude_feedback_card.rs),
    /// which gxserver also closes when no send is waiting.
    claude_feedback_card: bool,
    /// The agent's own question dialog stands where its input box goes: the box comes back only
    /// once the question is answered, so no repaint is asked for and a queued message waits for
    /// the answer. See CDXC:SessionChat on `claude_question_picker_on_screen`.
    question_open: bool,
}

impl SessionChatComposerReadiness {
    /// CDXC:SessionChat 2026-09-08 DECISION:
    /// User: do not send while Grok is not ready. Missing capture evidence must hold its message just like a missing input box.
    /// CDXC:AgentScreenDetection 2026-10-06 DECISION:
    /// "Composer readiness. A send waits for a readable Empryo input box under the existing AgentScreenDetection decisions. A send into an unrecognised screen is refused." Ctrl+C on Empryo's empty input quits it, so nothing is typed until its input box is proven.
    pub fn blocks_message_for(&self, agent_id: Option<&str>) -> bool {
        self.is_not_ready()
            || (requires_ready_composer(normalize_agent_id(agent_id).as_deref())
                && self.state != SessionChatComposerState::Ready)
    }

    pub fn is_not_ready(&self) -> bool {
        self.state == SessionChatComposerState::NotReady
    }

    pub fn should_dismiss(&self) -> bool {
        self.dismissible
    }

    pub(crate) fn shows_claude_feedback_card(&self) -> bool {
        self.claude_feedback_card
    }

    /// The agent is waiting on its own question instead of showing its input box.
    pub(crate) fn waits_on_question(&self) -> bool {
        self.question_open
    }

    /// CDXC:SessionChat 2026-10-24 WHY:
    /// A blank screen, a booting CLI or a shell prompt (the agent never started, or its start command sits unrun at the prompt) is not a dialog the user can answer: nothing of the agent is on screen. A model pick or draft handoff waiting on it must not type into the shell, and a pick that waits on it for minutes stops and says why (GitHub #290), while a pick waiting behind an open dialog keeps waiting.
    /// Only meaningful for an agent with a composer signature.
    pub fn input_box_missing(&self) -> bool {
        self.input_box_absent
            || (self.state == SessionChatComposerState::Unknown && self.screen_tail.is_empty())
    }

    fn unknown(screen_tail: Vec<String>) -> Self {
        Self {
            state: SessionChatComposerState::Unknown,
            reason: None,
            screen_tail,
            dismissible: false,
            input_box_absent: false,
            claude_feedback_card: false,
            question_open: false,
        }
    }

    /// An input box the agent itself reports open (Pi and OMP through their chat channel), with
    /// no screen behind the verdict.
    pub(crate) fn ready_by_agent() -> Self {
        Self::ready(Vec::new())
    }

    fn ready(screen_tail: Vec<String>) -> Self {
        Self {
            state: SessionChatComposerState::Ready,
            reason: None,
            screen_tail,
            dismissible: false,
            input_box_absent: false,
            claude_feedback_card: false,
            question_open: false,
        }
    }

    fn not_ready(reason: String, screen_tail: Vec<String>) -> Self {
        Self {
            state: SessionChatComposerState::NotReady,
            reason: Some(reason),
            screen_tail,
            dismissible: false,
            input_box_absent: false,
            claude_feedback_card: false,
            question_open: false,
        }
    }

    fn not_ready_dismissible(reason: String, screen_tail: Vec<String>) -> Self {
        Self {
            state: SessionChatComposerState::NotReady,
            reason: Some(reason),
            screen_tail,
            dismissible: true,
            input_box_absent: false,
            claude_feedback_card: false,
            question_open: false,
        }
    }

    fn not_on_screen(reason: String, screen_tail: Vec<String>) -> Self {
        Self {
            input_box_absent: true,
            ..Self::not_ready(reason, screen_tail)
        }
    }
}

/// The agents whose sends wait for positive evidence of the input box, never failing open.
fn requires_ready_composer(agent: Option<&str>) -> bool {
    matches!(agent, Some("grok" | "codex" | "zcode" | "empryo"))
}

// ---------------------------------------------------------------------------
// Signature table
// ---------------------------------------------------------------------------

/// The chrome one agent CLI draws around its input box. Every variant is a
/// SHAPE, never a phrase: placeholder copy ("Ask Codex to do anything") is
/// localized and rewritten between releases, while the frame is what the TUI's
/// layout code draws and does not move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ComposerSignature {
    /// A marker line sandwiched between two full-width `─` rules.
    ///
    /// ```text
    /// ────────────────────────────── conversation-summary ─
    /// ❯
    /// ──────────────────────────────────────────────────────
    /// ```
    ///
    /// The TOP rule may carry a right-aligned session title, and BELOW the
    /// bottom rule sits a statusline of user-chosen height — which is why the
    /// composer is found by the sandwich and never by counting rows up from the
    /// bottom.
    RuleSandwich { markers: &'static [char] },
    /// hermes's rule sandwich. Same frame, but the marker line carries the
    /// active profile name when one is selected: `hermes -p harry` prompts
    /// with `harry ❯`, the default profile with a bare `❯` (its
    /// `_get_tui_prompt_symbols` prepends any non-default profile). The
    /// 2026-08-29 measurement ran the default profile and missed this, so
    /// every profiled session read NotReady with its composer on screen.
    /// At most ONE leading word is accepted: profile names are single CLI
    /// tokens, and prose that happens to contain the marker has more.
    ProfiledRuleSandwich { marker: char },
    /// An empty input row between two full-width `─` rules. Blank rows are
    /// removed before matching, so the two rules are adjacent in `lines`.
    EmptyRuleSandwich,
    /// A bare marker line with no frame at all: `› Ask Codex to do anything`.
    /// The weakest signature here, so it is the one that most needs the
    /// numbered-option filter — codex's own trust dialog draws `› 1. Yes,
    /// continue` with this exact marker.
    BareMarkers { markers: &'static [char] },
    /// A marker line INSIDE a `│ … │` box: `│ ❯                          │`.
    BoxedMarker { marker: char },
    /// A marker line between half-block rules, `▄▄▄▄…` above and `▀▀▀▀…` below.
    HalfBlockFrame { marker: char },
    /// opencode's heavy left bar (`┃` rows) closed by a `╹▀▀▀▀…` foot. It has
    /// no right or top border and no marker glyph, so the foot plus at least
    /// one bar row above it IS the signature.
    HeavyBarFoot,
    /// A rounded box at the very bottom of the screen, at most
    /// `ROUNDED_FOOT_MAX_BOX_LINES` tall, whose borders carry the statusline:
    ///
    /// ```text
    /// ╭── π  > ⬢ GPT-5.6-Sol · … ▶────────────╮
    /// ╰─                                    ─╯
    /// ```
    ///
    /// Height is the discriminator: omp's dialogs are full-screen boxes.
    TrailingRoundedFoot,
    /// The last rounded box above a fixed footer, holding no nested box (Freebuff).
    FooteredRoundedBox,
    /// The lowest rounded box on screen, its first row opening with Empryo's prompt glyph or
    /// spinner, with only the statusline below it.
    EmpryoInputBox,
    /// Antigravity's `>` rule sandwich, which may have its active-items list (one
    /// `● [HH:MM:SS] … running` row per background task) framed by rules below it.
    AntigravityInputBox,
    /// dsh-tui's lowest rounded box with `❯` opening its first row (DeepSeek Harness).
    DshInputBox,
}

/// Tallest rounded box `TrailingRoundedFoot` will accept as a composer. Two
/// lines is what an empty omp composer draws; the slack covers one wrapped
/// input row before the shape stops being distinguishable from a dialog.
const ROUNDED_FOOT_MAX_BOX_LINES: usize = 4;

/// How far above a `╹▀▀▀` foot a `┃` bar row may sit and still belong to it.
const HEAVY_BAR_LOOKBACK_LINES: usize = 8;

/*
The table. Keys are `normalize_agent_id` output, so every alias the rest of the
daemon accepts (`claude code`, `cursor-agent`, `openai codex`, `π`) arrives here
already folded.

Agents deliberately absent, each for a stated reason rather than because nobody
got to them:

  - **amp, droid, kiro, codebuddy, qoder, rovodev** and every
    custom agent were not measured. An unmeasured guess would be the same
    failure as pi's, so they read Unknown until someone captures them.
*/
/// Return the measured composer chrome signature for a normalized agent id.
fn composer_signature(agent: &str) -> Option<ComposerSignature> {
    Some(match agent {
        // `❯` or shell-mode `!` between two full-width rules, statusline below.
        "claude" | "openclaude" => ComposerSignature::RuleSandwich {
            markers: input::CLAUDE_COMPOSER_MARKERS,
        },
        // Identical shape to claude's, measured independently.
        "copilot" => ComposerSignature::RuleSandwich {
            markers: &['\u{276f}'],
        },
        // `❯ Ask your question...` between two full-width rules, `» permission …` and
        // `? for shortcuts` below. Measured 2026-11-28, Command Code 1.88.0.
        "command-code" => ComposerSignature::RuleSandwich {
            markers: &['\u{276f}'],
        },
        // `>` between two full-width rules, statusline below (`? for
        // shortcuts` idle, `esc to cancel` while working). Measured
        // 2026-09-02, Antigravity CLI 1.1.24; the active-items list under
        // it measured 2026-10-11 on 1.3.3.
        "antigravity" => ComposerSignature::AntigravityInputBox,
        // `❯` (or `<profile> ❯`) between two full-width rules, statusline
        // above the top rule (measured 2026-08-29, Hermes Agent v0.20.4;
        // profile prefix confirmed against v0.20.5 source on 2026-08-30).
        "hermes-agent" => ComposerSignature::ProfiledRuleSandwich { marker: '\u{276f}' },
        // `› ` with no frame.
        // CDXC:AgentScreenDetection 2026-09-05 WHY:
        // Codex Ultra draws » instead of ›, so recognizing only the normal marker blocks option changes and prompt delivery after selecting Ultra.
        "codex" => ComposerSignature::BareMarkers {
            markers: &['\u{203a}', '\u{00bb}'],
        },
        // Empty row bounded by two full-width rules, statusline below.
        "pi" | "zcode" => ComposerSignature::EmptyRuleSandwich,
        // `│ ❯ … │`, model/mode drawn into the bottom border.
        "grok" => ComposerSignature::BoxedMarker { marker: '\u{276f}' },
        // `▄▄▄▄` / `→ placeholder` / `▀▀▀▀`.
        "cursor" => ComposerSignature::HalfBlockFrame { marker: '\u{2192}' },
        // `┃` rows over a `╹▀▀▀▀` foot; mid-screen when fresh.
        "opencode" => ComposerSignature::HeavyBarFoot,
        // Two-line rounded box at the bottom with the statusline in its border;
        // readiness reads every `composer.shape` through `omp_input_region`.
        "omp" => ComposerSignature::TrailingRoundedFoot,
        // Rounded box over `<model> · <folder> · /model to change` and `← for history · ? for
        // help`. Measured 2026-10-04, Freebuff 0.2.12.
        "freebuff" => ComposerSignature::FooteredRoundedBox,
        // Measured 2026-10-28, dsh-tui 0.17.0 (session_chat_dsh_composer.rs).
        "dsh" => ComposerSignature::DshInputBox,
        // `╭─╮ / │ ◈ … │ / ╰─╯` with the statusline below. Measured 2026-10-06, Empryo 3.9.0-beta.
        "empryo" => ComposerSignature::EmpryoInputBox,
        _ => return None,
    })
}

/// Whether this agent is one the composer table can say anything about. The
/// screen-capture funnel uses it to decide that a capture is worth taking for
/// an agent whose statusline grammar it does not know.
pub fn has_session_chat_composer_signature(agent_id: Option<&str>) -> bool {
    normalize_agent_id(agent_id)
        .as_deref()
        .and_then(composer_signature)
        .is_some()
}

/// The agent id composer detection keys off. Broader than
/// `session_chat_agent_for_session`, which answers "whose transcript format is
/// this?" and so knows only the four agents with a transcript decoder.
pub fn session_chat_composer_agent_id(session: &serde_json::Value) -> Option<String> {
    let launch_icon_agent = || {
        normalize_agent_id(
            session
                .get("launchSettings")
                .and_then(serde_json::Value::as_object)
                .and_then(|settings| settings.get("icon"))
                .and_then(serde_json::Value::as_str),
        )
    };
    match normalize_agent_id(crate::server::first_prompt_agent_name(session).as_deref()) {
        // A `custom-…` id names a sidebar agent CONFIGURATION, not the CLI in
        // the terminal; the CLI family it runs is declared by its icon — the
        // same contract available_draft_agents and session_chat_agent_for_session
        // read. Without this, every terminal classifier (composer signature,
        // statusline options, notices, activity) sees an unknown agent and the
        // chat's option pills never leave their loading skeleton.
        // A Settings "Any ACP agent" (icon `acp`) runs as its own local family (`acp-<id>`).
        Some(agent_id) if agent_id.starts_with("custom-") => match launch_icon_agent() {
            Some(icon) if icon == "acp" => {
                crate::acp::local_command::family_for_custom_agent(&agent_id).or(Some(icon))
            }
            // Neon Hub's logo names no CLI of its own: it runs OpenCode.
            Some(icon) if icon == ghostex_gx_protocol::agent_presets::NEON_HUB_ICON => {
                Some(ghostex_gx_protocol::agent_presets::NEON_HUB_FAMILY.to_string())
            }
            icon => icon.or(Some(agent_id)),
        },
        // Neon Hub's terminal is OpenCode's.
        Some(agent_id) => ghostex_gx_protocol::agent_presets::preset_agent_family(&agent_id)
            .map(str::to_string)
            .or(Some(agent_id)),
        None => launch_icon_agent(),
    }
}

/// The rows of `lines` (non-blank capture lines, oldest first, as `composer_lines` prepares them)
/// that hold the input box of an agent whose dialogs replace that box, read by the same region
/// reader its readiness and draft use: the draft rows from the first under the top rule (a
/// scrolled Claude box included) up to the bottom rule.
pub(crate) fn session_chat_input_box_rows(
    agent_id: &str,
    lines: &[String],
) -> Option<std::ops::Range<usize>> {
    match agent_id {
        "claude" | "openclaude" => input::claude_input_region(lines),
        "antigravity" => input::antigravity_input_region(lines),
        _ => None,
    }
}

/// The rows of `lines` (prepared as for `session_chat_input_box_rows`) that hold the list an agent
/// draws under its own input box for its running tasks: Antigravity's active-items list, read by
/// the region reader that finds its input box above that list.
pub(crate) fn session_chat_active_items_rows(
    agent_id: &str,
    lines: &[String],
) -> Option<std::ops::Range<usize>> {
    match agent_id {
        "antigravity" => input::antigravity_active_items_rows(lines),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Line preparation
// ---------------------------------------------------------------------------

/// Non-blank capture lines, ANSI-stripped and whitespace-folded, OLDEST FIRST.
///
/// Blank rows are dropped rather than kept, which is what makes the adjacency
/// tests below survive a TUI that pads its frame with an empty row: the pieces
/// of one frame stay neighbours either way, and no signature here is defined by
/// the blank between two parts.
fn composer_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines().rev() {
        let line = normalize_spaces(&strip_ansi_sgr(raw))
            .trim_end()
            .to_string();
        if line.trim().is_empty() {
            continue;
        }
        lines.push(line);
        if lines.len() >= SESSION_CHAT_COMPOSER_SCAN_LINES {
            break;
        }
    }
    lines.reverse();
    lines
}

fn composer_screen_tail(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .skip(lines.len().saturating_sub(SESSION_CHAT_COMPOSER_TAIL_LINES))
        .map(|line| line.trim_end().to_string())
        .collect()
}

/// CDXC:AgentScreenDetection 2026-09-22 WHY:
/// Claude 2.1.278's agents dashboard draws the same input frame as a conversation, but its prompt creates a new session. After /exit detaches a background conversation, treating this dashboard as its composer makes account switching try to clear the dashboard placeholder.
/// CDXC:AgentScreenDetection 2026-10-16 WHY:
/// The dashboard draws its "Needs input", "Working" and "Completed" headings only for groups that have agents, so requiring all three missed an empty dashboard (no agents yet) and one with nothing working: Claude 2.1.296's empty dashboard read as an input box and an error retry was typed into "describe a task for a new session" (throwaway G8yfk, 2026-10-15). What every dashboard keeps is its key-hint footer under the input frame ("enter to return · space to reply · ctrl+x to delete · ? for shortcuts", or "enter to create · esc to clear · ctrl+f to find" once something is typed); a conversation's footer says "← for agents" instead. Only the bottom lines count, so a transcript that quotes those hints is not the dashboard.
pub(crate) fn is_claude_code_agents_screen(screen_text: &str) -> bool {
    const FOOTER_LINES: usize = 4;
    let lines = composer_lines(screen_text);
    // The second form is the footer once something is typed in its input box.
    let dashboard_hints = |line: &String| {
        (line.contains("space to reply") && line.contains("ctrl+x to delete"))
            || (line.contains("enter to create") && line.contains("esc to clear"))
    };
    lines.iter().rev().take(FOOTER_LINES).any(dashboard_hints)
        || (lines.iter().any(|line| {
            dashboard_hints(line) || line.starts_with("A different way to work with Claude:")
        }) && ["Needs input", "Working", "Completed"]
            .iter()
            .all(|heading| lines.iter().any(|line| line.trim() == *heading)))
}

/// CDXC:AgentScreenDetection 2026-09-22 WHY:
/// Claude's usage-limit choice dialog covers its composer and blocks /exit during account switching. Escape cancels the dialog without selecting paid usage credits.
/// CDXC:AgentScreenDetection 2026-11-22 WHY:
/// Claude Code changed the dialog footer from "Enter to confirm · Esc to cancel" to "Enter to confirm · n to cancel", which caused Ghostex to classify the usage-limit menu as a generic claudeInputBlocked dialog instead of usageLimit. Match any "Enter to confirm ... to cancel" footer near the bottom alongside the menu heading and distinctive limit choices.
pub(crate) fn is_claude_usage_limit_dialog(screen_text: &str) -> bool {
    let lines = composer_lines(screen_text);
    let has_footer = lines.iter().rev().take(2).any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("Enter to confirm") && trimmed.contains("to cancel")
    });
    let has_limit_choices = lines
        .iter()
        .any(|line| line.contains("Stop and wait for limit to reset"))
        && lines.iter().any(|line| {
            line.contains("Wait here, then continue automatically")
                || line.contains("Switch to usage credits")
                || line.contains("Switch to extra usage")
        });
    has_footer
        && lines
            .iter()
            .any(|line| line.trim() == "What do you want to do?")
        && has_limit_choices
}

/*
Claude Code's `/config` screen owns the keyboard until Escape closes it. Its
full-width upper-eighth-block rule scales with the terminal width, while the
tab row below it is stable:

    ▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔▔
       Settings  Status  Config  Usage  Stats

Match the shape rather than a fixed rule length. Requiring both adjacent rows
keeps ordinary transcript prose that names the tabs from becoming an input-
blocking screen.
*/
pub fn is_claude_code_settings_screen(agent_id: Option<&str>, screen_text: &str) -> bool {
    let Some(agent) = normalize_agent_id(agent_id) else {
        return false;
    };
    if !matches!(agent.as_str(), "claude" | "openclaude") {
        return false;
    }
    let lines = composer_lines(screen_text);
    lines.windows(2).any(|pair| {
        let rule = pair[0].trim();
        rule.chars().count() >= SESSION_CHAT_COMPOSER_MIN_RULE_CHARS
            && rule.chars().all(|character| character == '\u{2594}')
            && pair[1]
                .split_whitespace()
                .eq(["Settings", "Status", "Config", "Usage", "Stats"])
    })
}

/*
CDXC:SessionChat 2026-09-04 WHY:
The text Claude Code's input box holds, read off the same rule sandwich the
readiness signature matches: the lowest full-width rule is the composer's
foot, the titled rule above it is its head, and the rows between them are the
input, the first one behind the `❯` marker or including the shell-mode `!`.
A wrapped draft continues on the following rows, so they are joined with single spaces.
`None` for an empty normal box (a lone `❯`, or Claude's grey placeholder is not distinguishable from text
here and is left to the caller's comparison) and for any screen without the
sandwich. Used by the returned-prompt detector, which compares this against
the message it just sent.
*/
pub fn claude_composer_input_text(screen_text: &str) -> Option<String> {
    claude_composer_draft(screen_text).filter(|text| !text.is_empty())
}

/// The text inside Grok Build's boxed `❯` composer, including wrapped rows.
pub fn grok_composer_input_text(screen_text: &str) -> Option<String> {
    grok_composer_draft(screen_text).filter(|text| !text.is_empty())
}

pub(super) fn grok_composer_draft(screen_text: &str) -> Option<String> {
    let lines = composer_lines(screen_text);
    let start = lines
        .iter()
        .rposition(|line| is_boxed_marker_line(line, '\u{276f}'))?;
    let mut parts = Vec::new();
    for (index, line) in lines[start..].iter().enumerate() {
        let Some(inner) = line
            .trim()
            .strip_prefix('\u{2502}')
            .and_then(|inner| inner.strip_suffix('\u{2502}'))
        else {
            break;
        };
        let inner = inner.trim();
        let text = if index == 0 {
            inner.strip_prefix('\u{276f}')?.trim()
        } else {
            inner
        };
        if !text.is_empty() {
            parts.push(text);
        }
    }
    Some(parts.join(" "))
}

/// Display rows for terminal-preview clients, OLDEST FIRST.
///
/// Readiness matching needs whitespace-folded non-blank lines, but a visual
/// preview must retain indentation, blank rows, and full-width frame rules.
/// Omit only empty padding below the last painted row, then bound the physical
/// rows to the same small tail size used by the endpoint today.
pub(crate) fn composer_terminal_preview_tail(text: &str) -> Vec<String> {
    let lines: Vec<String> = text
        .lines()
        .map(|raw| strip_ansi_sgr(raw).trim_end().to_string())
        .collect();
    let Some(end) = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map(|index| index + 1)
    else {
        return Vec::new();
    };
    lines[end.saturating_sub(SESSION_CHAT_COMPOSER_TAIL_LINES)..end].to_vec()
}

/// A run of one frame character wide enough to be composer chrome. `ratio_num`
/// / `ratio_den` is the share of non-space characters the run must own: rules
/// that carry a title (`──── conversation-summary ─`) are still rules, half
/// block frames never carry text at all.
fn is_frame_rule(line: &str, frame: char, ratio_num: usize, ratio_den: usize) -> bool {
    let mut frame_chars = 0usize;
    let mut solid_chars = 0usize;
    for ch in line.chars() {
        if ch.is_whitespace() {
            continue;
        }
        solid_chars += 1;
        if ch == frame {
            frame_chars += 1;
        }
    }
    solid_chars >= SESSION_CHAT_COMPOSER_MIN_RULE_CHARS
        && frame_chars * ratio_den >= solid_chars * ratio_num
}

/// `────────── title ─` counts; `│ … │` and `╭ … ╮` do not, because a vertical
/// border means this row belongs to a box rather than being a rule.
fn is_horizontal_rule(line: &str) -> bool {
    !line
        .chars()
        .any(|ch| matches!(ch, '\u{2502}' | '\u{2503}' | '\u{256d}' | '\u{2570}'))
        && is_frame_rule(line, '\u{2500}', 3, 5)
}

/*
The TOP rule of a sandwich, which may carry a right-aligned session title:

    ───────────────────────────────── posthog-privacy-tracking-setup ─

A ratio test cannot recognize this row: the title's length is fixed while the
`─` fill shrinks with the pane, so on a narrow pane the dashes fall under any
proportion threshold and the composer reads as absent (seen live on 2026-08-28
with the title above in a ~66-column pane). So this is a SHAPE test instead —
a leading `─` run, a trailing `─`, no box verticals — and the discrimination
against transcript prose stays where it belongs, in the sandwich adjacency the
caller also requires. The leading-run floor is deliberately small and FIXED:
the fill is `pane width − title − 2`, so any width-scaled minimum recreates the
ratio failure at some width/title pair (a 30-char title in a 40-column pane
leaves 8 dashes).
*/
const TITLED_RULE_MIN_LEAD: usize = 4;

fn is_titled_horizontal_rule(line: &str) -> bool {
    if line
        .chars()
        .any(|ch| matches!(ch, '\u{2502}' | '\u{2503}' | '\u{256d}' | '\u{2570}'))
    {
        return false;
    }
    let trimmed = line.trim();
    trimmed.ends_with('\u{2500}')
        && trimmed.chars().take_while(|&ch| ch == '\u{2500}').count() >= TITLED_RULE_MIN_LEAD
}

/*
The filter that keeps a dialog's SELECTED row from reading as a composer. Both
codex and copilot draw the highlighted option with the very glyph their composer
uses:

    › 1. Yes, continue          ❯ 1. Yes
      2. No, quit                 2. Yes, and remember this folder

Anything of the form `<digit>. ` or `<digit>) ` after the marker is that row.
A composer holding user text that happens to start with a digit and a period is
the false negative this accepts; it costs one extra readiness poll, while the
false positive costs a message delivered into a trust dialog.
*/
fn is_numbered_option(rest: &str) -> bool {
    let mut chars = rest.trim_start().chars();
    let mut digits = 0usize;
    for ch in chars.by_ref() {
        if ch.is_ascii_digit() {
            digits += 1;
            continue;
        }
        return digits > 0 && matches!(ch, '.' | ')');
    }
    false
}

/// True when `line` is an input row for `marker`: it starts with the marker and
/// what follows is not a numbered dialog option.
fn is_marker_line(line: &str, marker: char) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix(marker) else {
        return false;
    };
    !is_numbered_option(rest)
}

/// The marker test that admits hermes's profile prefix: `harry ❯ hi` matches,
/// `❯ hi` matches, and anything with two or more words before the marker is
/// prose quoting the glyph rather than a prompt.
fn is_profiled_marker_line(line: &str, marker: char) -> bool {
    if is_marker_line(line, marker) {
        return true;
    }
    let trimmed = line.trim();
    let mut words = trimmed.splitn(2, char::is_whitespace);
    let Some(_profile) = words.next().filter(|word| !word.is_empty()) else {
        return false;
    };
    words
        .next()
        .map(str::trim_start)
        .is_some_and(|tail| is_marker_line(tail, marker))
}

/// The same test for a row drawn inside a `│ … │` box: the marker follows the
/// left border rather than the start of the line.
fn is_boxed_marker_line(line: &str, marker: char) -> bool {
    let trimmed = line.trim();
    let Some(inner) = trimmed.strip_prefix('\u{2502}') else {
        return false;
    };
    is_marker_line(inner, marker)
}

// ---------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------

/*
Every matcher scans BOTTOM-UP. On a screen that shows the composer twice — the
codex transcript echoes each submitted prompt with the same `›` the composer
draws — the lowest match is the live one. Both would answer "ready", so this is
about picking the honest witness rather than about correctness of the verdict.
*/
/// Whether the captured non-blank lines contain the requested composer shape.
fn signature_matches(signature: ComposerSignature, lines: &[String]) -> bool {
    match signature {
        // In both sandwiches the BOTTOM rule stays strict (it is always solid
        // and spans the pane) and only the top rule is allowed to be the
        // titled kind.
        ComposerSignature::RuleSandwich { markers } => {
            if markers == input::CLAUDE_COMPOSER_MARKERS {
                input::claude_input_region(lines).is_some()
            } else {
                input::rule_input_region(lines, markers).is_some()
            }
        }
        ComposerSignature::ProfiledRuleSandwich { marker } => {
            (0..lines.len().saturating_sub(2)).rev().any(|index| {
                is_horizontal_rule(&lines[index + 2])
                    && is_profiled_marker_line(&lines[index + 1], marker)
                    && is_titled_horizontal_rule(&lines[index])
            })
        }
        ComposerSignature::EmptyRuleSandwich => {
            (0..lines.len().saturating_sub(1)).rev().any(|index| {
                is_horizontal_rule(&lines[index + 1]) && is_titled_horizontal_rule(&lines[index])
            })
        }
        ComposerSignature::BareMarkers { markers } => lines
            .iter()
            .rev()
            .find(|line| line.starts_with('!') || markers.iter().any(|m| line.starts_with(*m)))
            .is_some_and(|line| {
                !line.contains('\u{2502}')
                    && markers.iter().any(|marker| is_marker_line(line, *marker))
            }),
        ComposerSignature::BoxedMarker { marker } => lines
            .iter()
            .rev()
            .any(|line| is_boxed_marker_line(line, marker)),
        ComposerSignature::HalfBlockFrame { marker } => {
            (0..lines.len().saturating_sub(2)).rev().any(|index| {
                is_frame_rule(&lines[index], '\u{2584}', 9, 10)
                    && is_marker_line(&lines[index + 1], marker)
                    && is_frame_rule(&lines[index + 2], '\u{2580}', 9, 10)
            })
        }
        ComposerSignature::HeavyBarFoot => (0..lines.len()).rev().any(|index| {
            is_heavy_bar_foot(&lines[index])
                && lines[index.saturating_sub(HEAVY_BAR_LOOKBACK_LINES)..index]
                    .iter()
                    .any(|line| line.trim_start().starts_with('\u{2503}'))
        }),
        ComposerSignature::TrailingRoundedFoot => {
            let Some(foot) = lines.len().checked_sub(1) else {
                return false;
            };
            if !lines[foot].trim_start().starts_with('\u{2570}') {
                return false;
            }
            let head = foot.saturating_sub(ROUNDED_FOOT_MAX_BOX_LINES - 1);
            lines[head..foot]
                .iter()
                .any(|line| line.trim_start().starts_with('\u{256d}'))
        }
        ComposerSignature::FooteredRoundedBox => input::freebuff_input_region(lines).is_some(),
        ComposerSignature::EmpryoInputBox => input::empryo_input_region(lines).is_some(),
        ComposerSignature::AntigravityInputBox => input::antigravity_input_region(lines).is_some(),
        ComposerSignature::DshInputBox => input::dsh_composer::dsh_input_region(lines).is_some(),
    }
}

/// `╹▀▀▀▀▀▀…` — opencode's composer foot: one corner glyph followed by a run of
/// upper half blocks.
fn is_heavy_bar_foot(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix('\u{2579}') else {
        return false;
    };
    is_frame_rule(rest, '\u{2580}', 9, 10)
}

// ---------------------------------------------------------------------------
// Public detection
// ---------------------------------------------------------------------------

/// Signature-only readiness for one capture. `agent_id` is any spelling the
/// daemon uses; it is normalized here.
pub fn detect_session_chat_composer_ready(
    agent_id: Option<&str>,
    screen_text: &str,
) -> SessionChatComposerReadiness {
    let lines = composer_lines(screen_text);
    let screen_tail = composer_screen_tail(&lines);
    if lines.is_empty() {
        return SessionChatComposerReadiness::unknown(screen_tail);
    }
    let Some(agent) = normalize_agent_id(agent_id) else {
        return SessionChatComposerReadiness::unknown(screen_tail);
    };
    let Some(signature) = composer_signature(&agent) else {
        return SessionChatComposerReadiness::unknown(screen_tail);
    };
    if agent == "codex"
        && crate::session_chat_codex_side::codex_side_conversation_on_screen(screen_text)
    {
        return SessionChatComposerReadiness::not_ready_dismissible(
            "Codex's side conversation is open instead of the main thread.".to_string(),
            screen_tail,
        );
    }
    if agent == "codex"
        && crate::session_chat_codex_async_answer::question_editor_on_screen(screen_text)
    {
        return SessionChatComposerReadiness::not_ready_dismissible(
            "Codex's question editor has the keyboard instead of its input box.".to_string(),
            screen_tail,
        );
    }
    if agent == "codex" {
        let blocked = crate::session_chat_codex_dialog::detect_codex_dialog(screen_text)
            .map(|dialog| format!("Codex's {} dialog is open.", dialog.title))
            .or_else(|| {
                crate::session_chat_codex_blocking::detect_codex_blocking_screen(screen_text)
                    .map(|screen| screen.title.to_string())
            });
        if let Some(reason) = blocked {
            return SessionChatComposerReadiness::not_ready(reason, screen_tail);
        }
    }
    if agent == "empryo" {
        if crate::session_chat_empryo_question::detect_empryo_choice_panel(screen_text).is_some() {
            return SessionChatComposerReadiness::not_ready(
                "Empryo is waiting for an answer to its question. Answer it in chat before sending."
                    .to_string(),
                screen_tail,
            );
        }
        // Escape closes every Empryo panel without applying anything (verified live 2026-10-06
        // on `/router`, `/models`, `/settings`, `/effort`, `/git status` and the Ctrl+K palette).
        if empryo_input_unfocused(screen_text) {
            return SessionChatComposerReadiness::not_ready_dismissible(
                "An Empryo panel has the keyboard instead of the input box.".to_string(),
                screen_tail,
            );
        }
    }
    if is_claude_code_settings_screen(agent_id, screen_text) {
        return SessionChatComposerReadiness::not_ready_dismissible(
            "Claude Code settings are open instead of the input box.".to_string(),
            screen_tail,
        );
    }
    // CDXC:SessionChat 2026-09-27 DECISION: User: sending a message while a side answer card is open closes the card first, then sends; the answer is already kept in the chat. Claude's `/btw` panel takes Escape like the popups below.
    if matches!(agent.as_str(), "claude" | "openclaude")
        && crate::session_chat_claude_panel::side_question_on_screen(screen_text)
    {
        return SessionChatComposerReadiness::not_ready_dismissible(
            "Claude Code's side question is open instead of the input box.".to_string(),
            screen_tail,
        );
    }
    if matches!(agent.as_str(), "claude" | "openclaude")
        && crate::session_chat_claude_feedback_card::feedback_card_on_screen(screen_text)
    {
        return SessionChatComposerReadiness {
            claude_feedback_card: true,
            ..SessionChatComposerReadiness::not_ready_dismissible(
                "Claude Code's self-drafted feedback card is open over the input box.".to_string(),
                screen_tail,
            )
        };
    }
    if matches!(agent.as_str(), "claude" | "openclaude")
        && crate::session_chat_claude_chrome_intro::chrome_intro_on_screen(screen_text)
    {
        return SessionChatComposerReadiness::not_ready_dismissible(
            "Claude Code's Claude in Chrome intro is open instead of the input box.".to_string(),
            screen_tail,
        );
    }
    if matches!(agent.as_str(), "claude" | "openclaude")
        && crate::session_chat_claude_rating_survey::rating_survey_on_screen(screen_text)
    {
        return SessionChatComposerReadiness::not_ready_dismissible(
            "Claude Code's rating survey has pushed its input box off the screen.".to_string(),
            screen_tail,
        );
    }
    if matches!(agent.as_str(), "claude" | "openclaude") {
        if let Some(popup) =
            crate::session_chat_claude_popups::claude_escape_safe_popup(screen_text)
        {
            return SessionChatComposerReadiness::not_ready_dismissible(
                format!("Claude Code's {popup} is open instead of the input box."),
                screen_tail,
            );
        }
    }
    if agent == "claude" && is_claude_usage_limit_dialog(screen_text) {
        return SessionChatComposerReadiness::not_ready_dismissible(
            "Claude Code's usage-limit dialog is open instead of the input box.".to_string(),
            screen_tail,
        );
    }
    if matches!(agent.as_str(), "claude" | "openclaude")
        && is_claude_code_agents_screen(screen_text)
    {
        return SessionChatComposerReadiness::not_ready(
            "Claude Code's agents dashboard is open instead of this conversation. Return to the conversation in the terminal before sending.".to_string(),
            screen_tail,
        );
    }
    let matches = if agent == "codex" && screen_text.contains('\u{1b}') {
        session_chat_composer_input("codex", screen_text).is_some()
    } else if matches!(
        agent.as_str(),
        "cursor" | "hermes-agent" | "pi" | "omp" | "zcode"
    ) {
        let raw_lines: Vec<_> = screen_text.lines().map(strip_ansi_sgr).collect();
        match agent.as_str() {
            "cursor" => input::cursor_input_region(&raw_lines).is_some(),
            "hermes-agent" => input::hermes_input_region(&raw_lines).is_some(),
            "pi" => input::unmarked_rule_input_region(&raw_lines).is_some(),
            "zcode" => input::zcode_input_region(&raw_lines).is_some(),
            "omp" => input::omp_composer::omp_input_region(&raw_lines).is_some(),
            _ => unreachable!(),
        }
    } else {
        signature_matches(signature, &lines)
    };
    if matches
        && matches!(agent.as_str(), "claude" | "openclaude")
        && crate::session_chat_claude_popups::claude_agents_list_focused(screen_text)
    {
        SessionChatComposerReadiness::not_ready_dismissible(
            "Claude Code's background-agents list has the keyboard instead of the input box."
                .to_string(),
            screen_tail,
        )
    } else if matches {
        SessionChatComposerReadiness::ready(screen_tail)
    } else if matches!(agent.as_str(), "claude" | "openclaude")
        && crate::session_chat_question_liveness::claude_question_picker_on_screen(screen_text)
    {
        // Not "answer it in chat before sending" (`holds_until_agent_takes_input`): a message sent
        // now is queued behind the answer.
        SessionChatComposerReadiness {
            question_open: true,
            ..SessionChatComposerReadiness::not_ready(
                "Claude is waiting for you to answer its question.".to_string(),
                screen_tail,
            )
        }
    } else {
        SessionChatComposerReadiness::not_on_screen(
            format!("The {agent} input box is not on screen yet."),
            screen_tail,
        )
    }
}

/// The full verdict: signature plus the notice detector's veto.
///
/// A blocking notice outranks a matched signature because the two answer
/// different questions. cursor keeps its ANSWERED trust dialog scrolled above a
/// live composer, and grok paints its composer while the start-menu panel is
/// still up; in both the box exists and is still not what the next keystroke
/// reaches.
pub fn detect_session_chat_composer_readiness(
    agent_id: Option<&str>,
    screen_text: &str,
    notice: Option<&SessionChatTerminalNotice>,
) -> SessionChatComposerReadiness {
    let readiness = detect_session_chat_composer_ready(agent_id, screen_text);
    // A notice read off the same panel must not erase this verdict: the panel is the one Escape
    // closes, and the send path closes it instead of refusing.
    if readiness.should_dismiss() {
        return readiness;
    }
    match notice.filter(|notice| notice.blocks_input()) {
        Some(notice) => SessionChatComposerReadiness::not_ready(
            format!("{}. Clear it in the terminal before sending.", notice.title),
            readiness.screen_tail,
        ),
        None => readiness,
    }
}

// ---------------------------------------------------------------------------
// Waiting
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionChatComposerWaitPolicy {
    /// One settle before the first capture, so a composer the CLI has already
    /// painted costs no poll at all.
    pub settle_ms: u64,
    /// Hard ceiling on the whole wait.
    pub timeout_ms: u64,
    /*
    How long an UNKNOWN verdict is allowed to hold the caller.

    Zero is the send path for agents that allow unknown captures. Grok and Codex
    require positive evidence and use timeout_ms instead. The launch paths pass
    the blind delay they used to sleep unconditionally, so an agent with no
    signature keeps its existing behaviour while a signed one can proceed as
    soon as its composer appears.
    */
    pub unknown_hold_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionChatComposerWait {
    Ready,
    /// Nothing could be concluded within `unknown_hold_ms`. Callers proceed.
    Unknown,
    /// The signature stayed absent (or a blocking notice stayed up) until the
    /// deadline.
    NotReady(SessionChatComposerReadiness),
    /// The caller's generation was superseded mid-wait.
    Cancelled,
}

/// Polls the session's screen until its composer appears, the deadline passes,
/// or `cancelled` says the work was superseded.
#[crate::one_copy]
pub async fn wait_for_session_chat_composer(
    zmx_name: &str,
    agent_id: Option<&str>,
    policy: SessionChatComposerWaitPolicy,
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> SessionChatComposerWait {
    /*
    An agent with no signature can only ever answer Unknown, so polling it would
    be a socket read every 150ms to re-learn that. Serve the hold as a plain
    sleep instead — which for the send path (`unknown_hold_ms: 0`) is no wait at
    all, and for the provider-startup paths is exactly the blind delay they used
    to take unconditionally.
    */
    if !has_session_chat_composer_signature(agent_id) {
        tokio::time::sleep(Duration::from_millis(
            policy.settle_ms.saturating_add(policy.unknown_hold_ms),
        ))
        .await;
        return SessionChatComposerWait::Unknown;
    }
    let started = Instant::now();
    tokio::time::sleep(Duration::from_millis(policy.settle_ms)).await;
    // CDXC:AgentScreenDetection 2026-09-14 DECISION:
    // User: cover Codex's input-owning states so we know when we can type. Require a readable, enabled composer before releasing a write, including when the terminal capture is unavailable.
    let agent = normalize_agent_id(agent_id);
    let codex = agent.as_deref() == Some("codex");
    let require_ready = requires_ready_composer(agent.as_deref());
    let mut last_not_ready = require_ready.then(|| {
        SessionChatComposerReadiness::not_ready(
            format!(
                "Waiting for a readable {} input box before sending.",
                agent.as_deref().unwrap()
            ),
            Vec::new(),
        )
    });
    loop {
        if cancelled() {
            return SessionChatComposerWait::Cancelled;
        }
        let capture = if codex {
            crate::session_chat_send::capture_session_terminal_text_vt(zmx_name).await
        } else {
            crate::session_chat_send::capture_session_terminal_text(zmx_name).await
        };
        match capture {
            Some(screen) => {
                let notice = (require_ready || agent.as_deref() == Some("claude"))
                    .then(|| {
                        crate::session_chat_notice::classify_session_chat_terminal_notice(
                            agent_id, &screen,
                        )
                    })
                    .flatten();
                let readiness =
                    detect_session_chat_composer_readiness(agent_id, &screen, notice.as_ref());
                match readiness.state {
                    SessionChatComposerState::Ready => return SessionChatComposerWait::Ready,
                    SessionChatComposerState::NotReady => last_not_ready = Some(readiness),
                    SessionChatComposerState::Unknown => {
                        if !require_ready
                            && started.elapsed() >= Duration::from_millis(policy.unknown_hold_ms)
                        {
                            return SessionChatComposerWait::Unknown;
                        }
                    }
                }
            }
            None => {
                if !require_ready
                    && started.elapsed() >= Duration::from_millis(policy.unknown_hold_ms)
                {
                    return SessionChatComposerWait::Unknown;
                }
            }
        }
        if started.elapsed() >= Duration::from_millis(policy.timeout_ms) {
            return match last_not_ready {
                Some(readiness) => SessionChatComposerWait::NotReady(readiness),
                None => SessionChatComposerWait::Unknown,
            };
        }
        tokio::time::sleep(Duration::from_millis(SESSION_CHAT_COMPOSER_POLL_MS)).await;
    }
}

/// The same wait for a caller that holds ids rather than a resolved zmx name —
/// the provider-startup paths, which used to sleep a flat four seconds here.
/// A session whose zmx name cannot be resolved is Unknown, and still costs the
/// `unknown_hold_ms` the blind sleep used to cost.
pub async fn wait_for_session_chat_composer_by_ids(
    paths: &GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    policy: SessionChatComposerWaitPolicy,
) -> SessionChatComposerWait {
    let Some((zmx_name, agent)) =
        resolve_session_chat_composer_target(paths, server_id, project_id, session_id).await
    else {
        tokio::time::sleep(Duration::from_millis(policy.unknown_hold_ms)).await;
        return SessionChatComposerWait::Unknown;
    };
    wait_for_session_chat_composer(&zmx_name, agent.as_deref(), policy, &|| false).await
}

// ---------------------------------------------------------------------------
// /api/readSessionTerminalTail
// ---------------------------------------------------------------------------

/*
CDXC:SessionChat 2026-08-26:
"What is actually in the terminal", for a client that just got `composerNotReady`
back from a send.

It is a separate endpoint rather than a payload on the error because
`DomainStateError` is `{ code: &'static str, message: String }` and nothing
else, built with struct literals at 169 sites across this crate; widening it to
carry evidence would touch every one of them to serve one caller. `rpc_error`
has the same fixed shape on the wire.

It is also not `/api/readSessionText`, which is the whole-history consumer: that
call serializes the entire scrollback (measured at 686 KB on a working session)
and caps it, where this one wants the last thirty lines and the verdict that
goes with them.
*/
/// The capture the input-box verdict is judged on: the one the send gate waits on
/// (`capture_session_terminal_text`, VT-styled for Codex), screen and scrollback tail together.
/// A capture that lost its tail cannot answer, so it reads as unreadable (`None`), never as an
/// empty screen.
pub(crate) fn read_session_composer_verdict_capture(
    zmx_name: &str,
    agent_id: Option<&str>,
) -> Option<crate::zmx::ZmxHistoryCapture> {
    if normalize_agent_id(agent_id).as_deref() == Some("codex") {
        crate::zmx::read_zmx_session_screen_capture_vt(zmx_name)
    } else {
        crate::zmx::read_zmx_session_screen_capture(zmx_name)
    }
    .ok()
    .filter(|capture| !capture.truncated)
}

/// The input-box verdict with the notice detector's veto, as the Terminal View glyph, the
/// not-ready card and Copy Report all state it.
pub(crate) fn session_composer_verdict(
    agent_id: Option<&str>,
    screen_text: &str,
) -> SessionChatComposerReadiness {
    detect_session_chat_composer_readiness(
        agent_id,
        screen_text,
        crate::session_chat_notice::classify_session_chat_terminal_notice(agent_id, screen_text)
            .as_ref(),
    )
}

pub fn read_session_terminal_tail(
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    agent_id: Option<&str>,
) -> Result<serde_json::Value, crate::domain::DomainStateError> {
    let session = repository
        .get_session(project_id, session_id)?
        .ok_or_else(|| {
            crate::domain::DomainStateError::not_found(format!(
                "Session {session_id} does not exist."
            ))
        })?;
    let agent = agent_id
        .map(str::to_string)
        .or_else(|| session_chat_composer_agent_id(&session));
    // Native (Non-CLI) sessions run `ghostex acp-host`, not an interactive CLI with a terminal
    // input box. Judging their zmx pane as a CLI composer returns `notReady` and triggers red
    // readiness / Copy Report UI on desktop, web and older phones.
    if crate::acp::session_is_non_cli(&session) {
        return Ok(serde_json::json!({
            "agentId": agent,
            "captured": false,
            "composerState": SessionChatComposerState::Unknown.as_str(),
            "lines": [],
            "reason": serde_json::Value::Null,
            "sessionId": session_id,
            "projectId": project_id,
        }));
    }
    let zmx_name = crate::zmx::provider_zmx_session_name(&session)?;
    let capture = read_session_composer_verdict_capture(&zmx_name, agent.as_deref());
    let readiness = match capture.as_ref() {
        Some(capture) => session_composer_verdict(agent.as_deref(), &capture.text),
        None => SessionChatComposerReadiness::default(),
    };
    // A half-drawn Claude frame on an idle session is repaired before it is reported, so the
    // Terminal View light and Copy Report do not accuse a session that only needed a repaint
    // (CDXC:SessionChat 2026-10-29 in session_chat_queue_runtime/held_redraw.rs).
    let (capture, readiness) = crate::session_chat_queue_runtime::repair_unreadable_frame(
        &session,
        project_id,
        session_id,
        &zmx_name,
        agent.as_deref(),
        (capture, readiness),
    );
    let lines = capture
        .as_ref()
        .map(|capture| composer_terminal_preview_tail(&capture.text))
        .unwrap_or_default();
    Ok(serde_json::json!({
        "agentId": agent,
        "captured": capture.is_some(),
        "composerState": readiness.state.as_str(),
        "lines": lines,
        "reason": readiness.reason,
        "sessionId": session_id,
        "projectId": project_id,
    }))
}

async fn resolve_session_chat_composer_target(
    paths: &GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
) -> Option<(String, Option<String>)> {
    let paths = paths.clone();
    let server_id = server_id.to_string();
    let project_id = project_id.to_string();
    let session_id = session_id.to_string();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&paths).ok()?;
        let repository = DomainRepository::new(&db, server_id.as_str());
        let session = repository.get_session(&project_id, &session_id).ok()??;
        let zmx_name = crate::zmx::provider_zmx_session_name(&session).ok()?;
        Some((zmx_name, session_chat_composer_agent_id(&session)))
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod agents_dashboard_tests {
    use super::is_claude_code_agents_screen;

    const RULE: &str = "────────────────────────────────────────";

    fn screen(lines: &[&str]) -> String {
        lines.join("\n")
    }

    /// Screens Claude 2.1.296 painted during the 2026-10-16 reproduction, trimmed to their lines.
    #[test]
    fn every_dashboard_is_recognised_and_a_conversation_is_not() {
        let empty = screen(&[
            "",
            RULE,
            "❯ describe a task for a new session",
            RULE,
            "  ⏵⏵ auto mode · enter to return · space to reply · ctrl+x to delete · ? for shortcuts",
            "Update available! Run: mise upgrade claude",
        ]);
        let nothing_working = screen(&[
            " ▝▝   ▝▝   1 awaiting input · 0 working · 4 completed",
            "Your conversation moved to the background — enter opens it · esc returns to it · ctrl+c twice quits",
            "Needs input",
            " ✻ current session                    sandbox                5m",
            "Completed",
            " ✻ bg                                 Replied with the word 'two' as requested.   10s",
            RULE,
            "❯ describe a task for a new session",
            RULE,
            "  ⏵⏵ auto mode · enter to return · space to reply · ctrl+x to delete · ? for shortcuts",
        ]);
        let typed = screen(&[
            RULE,
            "❯ fix the flaky login test",
            RULE,
            "  ⏵⏵ auto mode · enter to create · esc to clear · ctrl+f to find",
            "Update available! Run: mise upgrade claude",
        ]);
        for dashboard in [&empty, &nothing_working, &typed] {
            assert!(is_claude_code_agents_screen(dashboard), "{dashboard}");
        }
        let conversation = screen(&[
            "⏺ The dashboard footer says: enter to return · space to reply · ctrl+x to delete · ? for shortcuts",
            "",
            RULE,
            "❯ ",
            RULE,
            "  Sonnet 5.5 | medium | $0.00",
            "  9434a088-65fb-4de1-ad82-e32d3a00aa50 | …/sandbox",
            "  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents",
        ]);
        assert!(!is_claude_code_agents_screen(&conversation));
    }
}
