use std::ops::Range;

use super::{is_horizontal_rule, is_titled_horizontal_rule, strip_ansi_sgr};
use crate::session_chat_options::skip_non_csi_escape;

/// CDXC:SessionChat 2026-09-15 DECISION:
/// User: support sending ! shell commands from Chat for Claude agents, like Codex.
/// Claude replaces its normal prompt glyph with !, so readiness and draft readers must accept both inside the input frame.
pub(super) const CLAUDE_COMPOSER_MARKERS: &[char] = &['❯', '!'];

/// CDXC:SessionChat 2026-09-08 WHY:
/// Rewind restores wrapped drafts in both Claude and Codex. Claude's former three-row signature rejected those drafts before Send could clear them.
/// Readiness, rewind and replacement must agree on the whole input region, including empty and continued rows.
pub(super) fn rule_input_region(lines: &[String], markers: &[char]) -> Option<Range<usize>> {
    let foot = lines.iter().rposition(|line| is_horizontal_rule(line))?;
    let head = lines[..foot]
        .iter()
        .rposition(|line| is_titled_horizontal_rule(line))?;
    let start = (head + 1..foot).find(|&i| !lines[i].trim().is_empty())?;
    lines[start]
        .trim_start()
        .starts_with(markers)
        .then_some(start..foot)
}

/// Claude Code's input box, including one that scrolled (`claude_scrolled_input_region`).
pub(super) fn claude_input_region(lines: &[String]) -> Option<Range<usize>> {
    claude_scrolled_input_region(lines)
        .or_else(|| rule_input_region(lines, CLAUDE_COMPOSER_MARKERS))
}

/// CDXC:SessionChat 2026-11-18 WHY:
/// GitHub #654: once a draft has more rows than Claude Code's input box shows (758 CJK characters on one line at 24 x 200, reproduced on Claude Code 2.1.326), the box scrolls to its cursor: its top rule reads `─── ↑ 2 more ───` and its first visible row is a continuation with no `❯`. Every reader asked for the `❯`, so the box read as missing: the pasted message was never confirmed and never submitted, and it and every later message waited as "The claude input box is not on screen yet." while the text sat in the box. A box under that rule is still the input box, so readiness, the paste check (whose #643 tail rule needs the box's text) and clearing all read it. Checked before `rule_input_region`, whose head search skips this three-dash rule and could reach an older rule above it.
fn claude_scrolled_input_region(lines: &[String]) -> Option<Range<usize>> {
    let foot = lines.iter().rposition(|line| is_horizontal_rule(line))?;
    let head = lines[..foot]
        .iter()
        .rposition(|line| is_claude_scrolled_top_rule(line) || is_titled_horizontal_rule(line))?;
    if !is_claude_scrolled_top_rule(&lines[head]) {
        return None;
    }
    let start = (head + 1..foot).find(|&i| !lines[i].trim().is_empty())?;
    Some(start..foot)
}

/// `─── ↑ 2 more ─────…`: the top rule Claude Code draws over an input box whose first rows
/// scrolled out of it.
fn is_claude_scrolled_top_rule(line: &str) -> bool {
    if line
        .chars()
        .any(|ch| matches!(ch, '\u{2502}' | '\u{2503}' | '\u{256d}' | '\u{2570}'))
    {
        return false;
    }
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix('\u{2500}') else {
        return false;
    };
    let Some(rest) = rest
        .trim_start_matches('\u{2500}')
        .trim_start()
        .strip_prefix('\u{2191}')
    else {
        return false;
    };
    let rest = rest.trim_start();
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0
        && rest[digits..]
            .strip_prefix(" more")
            .is_some_and(|rest| rest.trim_start().starts_with('\u{2500}'))
        && trimmed.ends_with('\u{2500}')
}

/// CDXC:AgentScreenDetection 2026-10-11 WHY:
/// While any background task runs, Antigravity CLI (measured on 1.3.3) draws its active-items list between rules under the input box, one `● [09:47:11] ping -n 900 127.0.0.1 running` row per task. The last rule pair then framed the task rows, so the input box read as missing: every chat send was refused ("The antigravity input box is not on screen yet"), and a model change, and every message held behind it or behind a waking session, waited forever while the terminal took input normally (a 2026-10-11 customer report, reproduced with a dev-server task). The input box is the sandwich above that list; any other block under it still reads as no input box.
pub(super) fn antigravity_input_region(lines: &[String]) -> Option<Range<usize>> {
    rule_input_region(lines, &['>'])
        .or_else(|| antigravity_input_box_and_active_items(lines).map(|(input_box, _)| input_box))
}

/// The rows of Antigravity's active-items list, when it is drawn under its input box
/// (`antigravity_input_region`).
pub(super) fn antigravity_active_items_rows(lines: &[String]) -> Option<Range<usize>> {
    antigravity_input_box_and_active_items(lines).map(|(_, active_items)| active_items)
}

/// Antigravity's input box and the active-items list framed by the last rule pair under it.
fn antigravity_input_box_and_active_items(
    lines: &[String],
) -> Option<(Range<usize>, Range<usize>)> {
    let foot = lines.iter().rposition(|line| is_horizontal_rule(line))?;
    let head = lines[..foot]
        .iter()
        .rposition(|line| is_horizontal_rule(line))?;
    let mut rows = lines[head + 1..foot]
        .iter()
        .filter(|line| !line.trim().is_empty())
        .peekable();
    if rows.peek().is_none() || !rows.all(|line| is_antigravity_active_item(line)) {
        return None;
    }
    Some((rule_input_region(&lines[..=head], &['>'])?, head + 1..foot))
}

/// The plain ANSI-stripped screen lines (via `strip_ansi_sgr`, preserving `ESC[nC]` cursor-forward
/// spaces and skipping OSC-8 resets), the top rule row, the input row range (`start..bottom_rule`),
/// and the first footer row below the bottommost horizontal rule of Antigravity CLI's live
/// composer, or `None` when the composer is not on screen.
pub(crate) fn antigravity_composer_lines(
    screen: &str,
) -> Option<(Vec<String>, usize, Range<usize>, usize)> {
    let plain: Vec<String> = screen
        .lines()
        .map(crate::session_chat_options::strip_ansi_sgr)
        .collect();
    let region = antigravity_input_region(&plain)?;
    let head = plain[..region.start]
        .iter()
        .rposition(|line| is_titled_horizontal_rule(line))?;
    let footer_start = plain
        .iter()
        .rposition(|line| is_horizontal_rule(line))
        .map_or(region.end + 1, |foot| foot + 1);
    Some((plain, head, region, footer_start))
}

/// The hints Antigravity CLI 1.4.9 shows in its empty input row after Shift+Tab leaves Default
/// mode (Default shows none). Read from the shipped binary and checked live on 2026-10-29.
const ANTIGRAVITY_MODE_HINTS: &[&str] = &[
    "Accept-edits mode: file edits auto-approved (shift+tab to cycle)",
    "Auto mode: edits & safe commands auto-approved (shift+tab to cycle)",
    "Plan mode: research & plan only (shift+tab to cycle)",
    "Best-of-N mode: fork into parallel arms and pick a winner (shift+tab to cycle)",
];

/// CDXC:AgentScreenDetection 2026-10-29 WHY:
/// Antigravity CLI 1.4.7 and 1.4.9 show a mode hint where typed text goes (`> Accept-edits mode: file edits auto-approved (shift+tab to cycle)`, cut to `(shif...` on a narrow pane), drawn in a muted colour rather than SGR faint (256-colour 109, which zmx's capture serializes as RGB 154,160,166). Read as a draft, it could never be cleared, so every chat or queued send to a fresh Accept-edits session failed after about 6 s with composerNotCleared (issue #349). The hint is empty input when it spells a known mode hint, whole or cut with `...`, or the `<Name> mode: … (shift+tab to cycle)` shape of a newer mode, and every character carries an explicit colour: typed text is drawn in the terminal's default colour, so a draft with the same words stays a draft.
fn is_antigravity_mode_hint(text: &str, body: &[&(char, Style)]) -> bool {
    let text = text.trim();
    let spelled = ANTIGRAVITY_MODE_HINTS.iter().any(|hint| {
        *hint == text
            || text
                .strip_suffix("...")
                .or_else(|| text.strip_suffix('…'))
                .is_some_and(|cut| !cut.trim().is_empty() && hint.starts_with(cut))
    }) || (text.ends_with("(shift+tab to cycle)")
        && text
            .split_once(" mode: ")
            .is_some_and(|(name, _)| !name.is_empty() && !name.contains(' ')));
    spelled
        && !body.is_empty()
        && body
            .iter()
            .all(|(_, style)| style.foreground_index.is_some() || style.foreground_rgb.is_some())
}

/// CDXC:AgentScreenDetection 2026-11-04 WHY:
/// While `/ide` is connected, Claude Code (2.1.312, read from the shipped binary's `leadingPill`) draws the editor's context at the start of its input row, before any typed text: `❯ [⧉ In main.rs] ` for the open file, `❯ [⧉ 3 lines selected] ` or `[⧉ 3 lines from main.rs] ` for a selection, the label cut in the middle with `…` past 32 columns. Kill-line keys cannot remove it (only Backspace on an empty box dismisses it), so read as a draft it made every chat send fail with composerNotCleared and restart the agent for nothing (issue #406). It is not typed text: both Claude readers skip it, and the styled reader also requires its explicit `ide` colour, since typed text keeps the terminal's default colour.
/// Returns the pill's length in chars when `text` (the row after the `❯`, leading spaces removed) starts with one.
fn claude_ide_pill_len(text: &str) -> Option<usize> {
    let label = text.strip_prefix("[⧉ ")?;
    let close = label.find(']')?;
    let after = &label[close + 1..];
    let inner = &label[..close];
    let is_file = inner.starts_with("In ");
    let is_selection = inner
        .split_once(' ')
        .is_some_and(|(count, _)| !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()));
    ((is_file || is_selection) && (after.is_empty() || after.starts_with(' ')))
        .then(|| "[⧉ ".chars().count() + inner.chars().count() + 1)
}

/// The char range of Claude's IDE pill in `chars` (a row after its marker), when it is drawn in a
/// colour of its own.
fn claude_ide_pill(chars: &[(char, Style)]) -> Option<Range<usize>> {
    let start = chars.iter().position(|(ch, _)| !ch.is_whitespace())?;
    let text: String = chars[start..].iter().map(|(ch, _)| *ch).collect();
    let end = start + claude_ide_pill_len(&text)?;
    chars[start..end]
        .iter()
        .all(|(_, style)| style.foreground_index.is_some() || style.foreground_rgb.is_some())
        .then_some(start..end)
}

/// CDXC:AgentScreenDetection 2026-12-17 WHY:
/// GitHub #1754: Claude Code 2.1.348+ shows an example in its empty input box (`❯ Try "how do I log an error?"`, `Try "refactor <filepath>"`). Its dark themes draw it faint, which already reads as empty, but its light themes (and `auto` on a light background) draw it in a muted grey instead: `light` and `light-daltonized` as RGB 95,95,95, `light-ansi` as SGR 90, which zmx's capture serializes as 256-colour 8 (measured on 2.1.350). Read as a draft, it came back after every clear, so every first send to a fresh Claude failed with composerNotCleared. Claude draws typed text in the terminal's default colour and slash commands in blue, so input drawn wholly in this grey is the hint (or a next-message suggestion in the same style), whatever it says, and a draft with the same words stays a draft. Without truecolor `light` draws it as 256-colour 240.
fn is_claude_light_theme_hint(style: &Style) -> bool {
    style.foreground_rgb == Some([95, 95, 95]) || matches!(style.foreground_index, Some(8 | 240))
}

/// Claude's example (`Try "refactor <filepath>"`) alone in its input box, drawn wholly in one
/// colour of its own.
///
/// CDXC:AgentScreenDetection 2026-12-26 WHY:
/// GitHub #2347: the example takes the theme's `inactive` colour, which a custom theme
/// (`~/.claude/themes/*.json`) sets to anything, so the known greys above missed it: with
/// `inactive` at #8a6f3c on a light base Claude Code 2.1.358 draws it as RGB 138,111,60 (256-colour
/// 137 without truecolor), and every first send to a fresh Claude failed with composerNotCleared
/// and restarted it. A typed draft keeps the terminal's default colour whatever the theme says, so
/// both the words and one explicit colour are required, and the same words typed by the user stay a
/// draft. With `NO_COLOR` the example has no colour either and cannot be told from a draft; it
/// stays one, because reading a draft as empty would write over it.
fn is_claude_example_hint(text: &str, body: &[&(char, Style)]) -> bool {
    let example = text
        .strip_prefix("Try \"")
        .and_then(|rest| rest.strip_suffix('"'))
        .is_some_and(|words| !words.trim().is_empty() && !words.contains(['"', '\n']));
    // The cursor may sit on the first character, inverted.
    let mut drawn = body
        .iter()
        .enumerate()
        .filter(|(index, (_, style))| !(*index == 0 && style.inverse))
        .map(|(_, (_, style))| (style.foreground_index, style.foreground_rgb));
    let Some(colour) = drawn.next() else {
        return false;
    };
    example && colour != (None, None) && drawn.all(|other| other == colour)
}

/// One row of Antigravity's active-items list: a status glyph, the task's start time in brackets,
/// then its command and state.
fn is_antigravity_active_item(line: &str) -> bool {
    let mut chars = line.trim_start().chars();
    if chars.next().is_none_or(|glyph| glyph.is_ascii()) {
        return false;
    }
    let Some(rest) = chars.as_str().strip_prefix(" [") else {
        return false;
    };
    let time = rest.as_bytes();
    time.len() > 9
        && time[8] == b']'
        && time[2] == b':'
        && time[5] == b':'
        && [0, 1, 3, 4, 6, 7]
            .iter()
            .all(|&index| time[index].is_ascii_digit())
}

/// CDXC:SessionChat 2026-09-11 WHY:
/// Clearing must read every logical row: Hermes can prefix its marker with a profile, Pi has no marker, and OMP paints its final input row inside the bottom corners.
/// Readiness uses these same regions so a populated multiline draft remains eligible for clearing.
pub(super) fn unmarked_rule_input_region(lines: &[String]) -> Option<Range<usize>> {
    let foot = lines.iter().rposition(|line| is_horizontal_rule(line))?;
    let head = lines[..foot]
        .iter()
        .rposition(|line| is_titled_horizontal_rule(line))?;
    Some(head + 1..foot)
}

/// Claude's input box drawn without its `❯` (or `!`) marker: the last pair of rules frames at
/// least one row, none of them starting with the marker, and only Claude's indented footer rows
/// follow the bottom rule. Not an input box Ghostex may type into; evidence only that the frame
/// is Claude's own, so a full redraw (Ctrl+L) may bring the marker back.
///
/// CDXC:SessionChat 2026-11-12 WHY:
/// On the user's Windows computer a coordinator's queued message was pasted into Claude Code (2.1.322) at a 200-column grid, and Claude's repaint of the now three-row input box left the first row as `\u{a0}<message>` with its `❯` gone, while the rules around the box and the footer under it stayed whole (the shape was logged at 07:13:46 and was still on screen at 07:17:31 UTC). Every reader rightly refused it as an input box, but the held message's Ctrl+L asked for a visible `❯` too, so it never ran and the message waited four minutes for the agent to be reloaded. This frame is what the redraw is for.
pub(crate) fn claude_frame_without_marker(lines: &[String]) -> bool {
    let Some(region) = unmarked_rule_input_region(lines) else {
        return false;
    };
    let mut rows = lines[region.clone()]
        .iter()
        .filter(|line| !line.trim().is_empty())
        .peekable();
    if rows.peek().is_none()
        || rows.any(|line| line.trim_start().starts_with(CLAUDE_COMPOSER_MARKERS))
    {
        return false;
    }
    let mut footer = lines[region.end + 1..]
        .iter()
        .filter(|line| !line.trim().is_empty())
        .peekable();
    footer.peek().is_some() && footer.all(|line| line.starts_with("  "))
}

/// ZCode 3.11.2-24 uses Pi's unmarked editor, followed by its model/mode footer.
/// Require that footer immediately after the editor so a rule inside a picker cannot qualify.
/// CDXC:AgentScreenDetection 2026-10-16 WHY:
/// Only the footer's `◈ <model>` and `◉ <mode>` fields are required in ZCode's TUI; `⚡ <thinking level>` appears only when the model has one and is the first field dropped on a narrow pane. Requiring `⚡` made a ZCode 3.15.3 session on `account:zai-individual-coding-plan/GLM-5.3` (footer `◈ … ─ ◉ build ─ ctx 100% left ─ session 0 tokens`) read as having no input box, so every chat send was held forever while typing in the terminal worked.
pub(super) fn zcode_input_region(lines: &[String]) -> Option<Range<usize>> {
    let region = unmarked_rule_input_region(lines)?;
    let footer = lines.get(region.end + 1)?.trim();
    (footer.starts_with('◈')
        && footer.contains("◉")
        && lines[region.end + 2..]
            .iter()
            .all(|line| line.trim().is_empty()))
    .then_some(region)
}

/// CDXC:AgentScreenDetection 2026-10-04 WHY:
/// Freebuff 0.2.12 draws its input as the last rounded box above its footer (`<model> · <folder> · /model to change · Chat: …`, then `← for history · ? for help`), but its ads and its `ask_user` form use the same rounded box. The form puts a nested Submit box and an `↑↓ navigate` hint inside, so a box holding either is not the input.
pub(super) fn freebuff_input_region(lines: &[String]) -> Option<Range<usize>> {
    let help = lines
        .iter()
        .rposition(|line| line.contains("for history") && line.contains("for help"))?;
    let foot = lines[..help].iter().rposition(|line| {
        let line = line.trim();
        line.starts_with('╰') && line.ends_with('╯')
    })?;
    if lines[foot + 1..help]
        .iter()
        .any(|line| line.trim_start().starts_with(['│', '╭', '╰']))
    {
        return None;
    }
    let head = lines[..foot].iter().rposition(|line| {
        let line = line.trim();
        line.starts_with('╭') && line.ends_with('╮')
    })?;
    lines[head + 1..foot]
        .iter()
        .all(|line| {
            let line = line.trim();
            line.starts_with('│')
                && line.ends_with('│')
                && !line[3..].contains(['╭', '╰'])
                && !line.contains("↑↓ navigate")
        })
        .then_some(head + 1..foot)
}

#[path = "session_chat_dsh_composer.rs"]
pub(super) mod dsh_composer;

/// Command Code draws its placeholder in plain grey (the caret inverts its first letter), not
/// faint, so the style cannot tell it from a draft. Measured 2026-11-28, Command Code 1.88.0.
const COMMANDCODE_PLACEHOLDERS: &[&str] = &["Ask your question..."];

const FREEBUFF_PLACEHOLDERS: &[&str] = &[
    "enter a coding task or / for commands",
    "enter a coding task",
    "add to the current task (/ for commands)",
    "add to the current task",
    "ctrl-c to cancel queued messages",
    "enter bash command...",
    "describe a feature/bug or other request to be fleshed out...",
    "add instructions for this skill, or press enter to run it as-is...",
    "describe what you want to plan...",
    "describe what to review...",
    "enter image path or ctrl+v to paste",
];

/// The typed text of Freebuff's input box. An empty input shows the cursor `▍` followed by a
/// dim placeholder; typed text shows the cursor where it was left.
fn freebuff_composer_input(lines: &[String]) -> Option<SessionChatComposerInput> {
    let region = freebuff_input_region(lines)?;
    let rows: Vec<String> = lines[region.clone()]
        .iter()
        .map(|line| box_interior(line).to_string())
        .collect();
    let first = rows.iter().position(|row| !row.is_empty());
    let last = rows.iter().rposition(|row| !row.is_empty());
    let rows = match (first, last) {
        (Some(first), Some(last)) => &rows[first..=last],
        _ => &rows[..0],
    };
    let placeholder = rows.len() == 1
        && rows[0].starts_with('▍')
        && FREEBUFF_PLACEHOLDERS
            .contains(&rows[0]['▍'.len_utf8()..].trim().to_lowercase().as_str());
    let text = if placeholder {
        String::new()
    } else {
        rows.iter()
            .map(|row| row.replace('▍', ""))
            .collect::<Vec<_>>()
            .join(
                "
",
            )
    };
    Some(SessionChatComposerInput {
        text,
        rows: region.len(),
        shell_mode: false,
        placeholder,
        attachments: 0,
        text_unreadable: false,
    })
}

#[path = "session_chat_empryo_composer.rs"]
mod empryo_composer;

use empryo_composer::empryo_composer_input;
pub(super) use empryo_composer::empryo_input_region;
pub(crate) use empryo_composer::{
    empryo_composer_busy, empryo_input_head, empryo_input_unfocused, empryo_tab_bar,
};

/// A box row's text between its `│` borders, trimmed.
fn box_interior(line: &str) -> &str {
    let line = line.trim();
    let line = line.strip_prefix('\u{2502}').unwrap_or(line);
    line.strip_suffix('\u{2502}').unwrap_or(line).trim()
}

/// The cursor a VT capture ends on (`ESC[row;colH`), as a 0-based line of `screen.lines()` and a
/// 0-based column. The row counts from the top of the live screen, which follows the last clear
/// when the capture carries scrollback before it.
fn vt_capture_cursor(screen: &str) -> Option<(usize, usize)> {
    let (row, col) = screen.rmatch_indices("\u{1b}[").find_map(|(at, _)| {
        let rest = &screen[at + 2..];
        let end = rest.find(|ch: char| !ch.is_ascii_digit() && ch != ';')?;
        let (row, col) = rest[..end].split_once(';')?;
        rest[end..].starts_with('H').then_some(())?;
        Some((row.parse::<usize>().ok()?, col.parse::<usize>().ok()?))
    })?;
    let top = screen
        .rfind("\u{1b}[2J")
        .map_or(0, |clear| screen[..clear].matches('\n').count());
    Some((top + row.checked_sub(1)?, col.checked_sub(1)?))
}

pub(super) fn hermes_input_region(lines: &[String]) -> Option<Range<usize>> {
    let region = unmarked_rule_input_region(lines)?;
    let start = region.clone().find(|&i| !lines[i].trim().is_empty())?;
    super::is_profiled_marker_line(&lines[start], '❯').then_some(start..region.end)
}

#[path = "session_chat_omp_composer.rs"]
pub(super) mod omp_composer;

use omp_composer::{omp_hint_only, omp_input, omp_row_text};

/// CDXC:AgentScreenDetection 2026-09-09 WHY:
/// Cursor 2026.09.08 renders either half-block borders or a background-filled input with blank padding, depending on terminal capabilities.
/// The borderless layout must have its model/usage footer and context footer below the input, with no open menu after them; an arrow alone also appears in pickers.
/// CDXC:AgentScreenDetection 2026-11-05 WHY:
/// GitHub #422: Cursor in zen display mode (`"display": {"mode": "zen"}` in `~/.cursor/cli-config.json`, which Cursor restores on every launch) drew the borderless input with nothing under its `New Agent · Auto Balance · 0 used` footer: no context row, and in the report no blank padding either. Every send then waited on "The cursor input box is not on screen yet" while the terminal took typed input. The footer may now be the screen's last row; an open picker hides that footer (its rows take the footer's place; measured on 2026.11.05 with `/model`), so a `→` row above a footer that ends the screen is the input. With the context row below the footer the 2026-09-09 shape, blank padding included, is still required.
pub(super) fn cursor_input_region(lines: &[String]) -> Option<Range<usize>> {
    if let Some(foot) = lines
        .iter()
        .rposition(|line| super::is_frame_rule(line, '\u{2580}', 9, 10))
    {
        if let Some(head) = lines[..foot]
            .iter()
            .rposition(|line| super::is_frame_rule(line, '\u{2584}', 9, 10))
        {
            let start = (head + 1..foot).find(|&i| lines[i].trim_start().starts_with('→'))?;
            return Some(start..foot);
        }
    }
    let footer = lines
        .iter()
        .rposition(|line| crate::session_chat_options::match_cursor_statusline(line).is_some())?;
    let tail: Vec<_> = lines[footer + 1..]
        .iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let context_row = match tail.as_slice() {
        [] => false,
        [row] if row.contains("Ctx ") && row.trim_end().ends_with("% used") => true,
        _ => return None,
    };
    let start = lines[..footer]
        .iter()
        .rposition(|line| line.trim_start().starts_with('→'))?;
    if context_row
        && (start == 0
            || !lines[start - 1].trim().is_empty()
            || !lines[footer - 1].trim().is_empty())
    {
        return None;
    }
    let end = (start + 1..footer)
        .rfind(|&i| !lines[i].trim().is_empty())
        .map_or(start + 1, |i| i + 1);
    Some(start..end)
}

pub fn claude_composer_draft(screen: &str) -> Option<String> {
    if super::is_claude_code_agents_screen(screen) {
        return None;
    }
    let lines: Vec<_> = screen.lines().map(strip_ansi_sgr).collect();
    let region = claude_input_region(&lines)?;
    let first = lines[region.start].trim_start();
    // A scrolled box's first visible row is a continuation, so there is no marker or pill on it.
    let marked = first.starts_with(CLAUDE_COMPOSER_MARKERS);
    let text = first.strip_prefix('❯').unwrap_or(first).trim_start();
    // A plain capture has no colours, so the IDE pill is told by its shape alone here.
    let (shell, rest) = match text.strip_prefix('!') {
        Some(rest) => ("!", rest.trim_start()),
        None => ("", text),
    };
    let text = match claude_ide_pill_len(rest) {
        _ if !marked => first.to_string(),
        Some(len) => format!(
            "{shell} {}",
            rest.char_indices()
                .nth(len)
                .map_or("", |(at, _)| &rest[at..])
        ),
        None => text.to_string(),
    };
    Some(
        std::iter::once(text.trim())
            .chain(
                lines[region.start + 1..region.end]
                    .iter()
                    .map(|line| line.trim()),
            )
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

#[derive(Debug)]
pub struct SessionChatComposerInput {
    pub text: String,
    pub rows: usize,
    /// An empty shell editor still needs to return to normal mode before replacement.
    pub shell_mode: bool,
    placeholder: bool,
    /// Text is on screen but the capture cannot tell a tip from a typed draft (Empryo without a
    /// cursor); `text_is_empty` still reports it empty.
    text_unreadable: bool,
    /// Images attached in the input box (Empryo draws each as a box above its text).
    attachments: usize,
}

impl SessionChatComposerInput {
    pub fn is_empty(&self) -> bool {
        self.attachments == 0 && self.text_is_empty()
    }

    /// No typed text, whatever images are attached.
    pub(crate) fn text_is_empty(&self) -> bool {
        self.text.trim().is_empty()
            || self.placeholder
            || (self.shell_mode && self.text.trim() == "!")
    }

    pub(crate) fn attachments(&self) -> usize {
        self.attachments
    }

    pub(crate) fn text_unreadable(&self) -> bool {
        self.text_unreadable
    }
}

#[derive(Default, Clone, Copy)]
struct Style {
    bold: bool,
    faint: bool,
    italic: bool,
    inverse: bool,
    underline: bool,
    blink: bool,
    hidden: bool,
    crossed_out: bool,
    foreground_rgb: Option<[u16; 3]>,
    foreground_index: Option<u16>,
    background_rgb: Option<[u16; 3]>,
}

struct StyledLine {
    chars: Vec<(char, Style)>,
    text: String,
}

/// CDXC:SessionChat 2026-09-08 WHY:
/// Plain captures make Codex's empty placeholder indistinguishable from a draft. VT captures preserve its faint style and distinguish the live bold prompt from dim transcript echoes, without depending on placeholder wording.
fn styled_lines(screen: &str) -> Vec<StyledLine> {
    let mut style = Style::default();
    screen
        .lines()
        .map(|line| {
            let mut chars = line.chars().peekable();
            let mut visible = Vec::new();
            while let Some(ch) = chars.next() {
                if ch != '\u{1b}' {
                    visible.push((ch, style));
                    continue;
                }
                if chars.peek() != Some(&'[') {
                    // OSC strings and charset designations are skipped whole; any other escape
                    // drops its one following character.
                    if !skip_non_csi_escape(&mut chars) {
                        chars.next();
                    }
                    continue;
                }
                chars.next();
                let mut parameters = String::new();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        if next == 'm' {
                            let values: Vec<_> = parameters
                                .split(';')
                                .map(|p| p.parse::<u16>().unwrap_or(0))
                                .collect();
                            let mut index = 0;
                            while index < values.len() {
                                match values[index] {
                                    0 => style = Style::default(),
                                    1 => style.bold = true,
                                    2 => style.faint = true,
                                    3 => style.italic = true,
                                    23 => style.italic = false,
                                    4 | 21 => style.underline = true,
                                    24 => style.underline = false,
                                    5 | 6 => style.blink = true,
                                    25 => style.blink = false,
                                    8 => style.hidden = true,
                                    28 => style.hidden = false,
                                    9 => style.crossed_out = true,
                                    29 => style.crossed_out = false,
                                    7 => style.inverse = true,
                                    27 => style.inverse = false,
                                    30..=37 | 39 | 90..=97 => {
                                        style.foreground_rgb = None;
                                        style.foreground_index = match values[index] {
                                            30..=37 => Some(values[index] - 30),
                                            90..=97 => Some(values[index] - 90 + 8),
                                            _ => None,
                                        };
                                    }
                                    40..=47 | 49 | 100..=107 => style.background_rgb = None,
                                    22 => {
                                        style.bold = false;
                                        style.faint = false;
                                    }
                                    38 | 48 | 58 => {
                                        let rgb = if values.get(index + 1) == Some(&2) {
                                            values
                                                .get(index + 2..index + 5)
                                                .and_then(|rgb| rgb.try_into().ok())
                                        } else {
                                            None
                                        };
                                        match values[index] {
                                            38 => {
                                                style.foreground_rgb = rgb;
                                                style.foreground_index =
                                                    if values.get(index + 1) == Some(&5) {
                                                        values.get(index + 2).copied()
                                                    } else {
                                                        None
                                                    };
                                            }
                                            48 => style.background_rgb = rgb,
                                            _ => {}
                                        }
                                        index += match values.get(index + 1) {
                                            Some(2) => 4,
                                            Some(5) => 2,
                                            _ => 0,
                                        };
                                    }
                                    _ => {}
                                }
                                index += 1;
                            }
                        }
                        break;
                    }
                    parameters.push(next);
                }
            }
            StyledLine {
                text: visible.iter().map(|(ch, _)| *ch).collect(),
                chars: visible,
            }
        })
        .collect()
}

/// CDXC:AgentScreenDetection 2026-09-14 WHY:
/// Codex's sparkle.rs blends eight single-dot Braille glyphs with the terminal palette, so light and tinted themes are not grayscale. Stars have explicit RGB foreground/background and no text modifiers; typed Braille inherits the default foreground.
/// Effort animations tint columns independently, so a star's background need not equal the prompt's background.
fn clear_codex_composer_particles(lines: &mut [StyledLine]) {
    let Some(start) = codex_composer_start(lines) else {
        return;
    };
    let Some(background) = lines[start].chars[0].1.background_rgb else {
        return;
    };
    let start = (0..start)
        .rev()
        .find(|&i| {
            lines[i]
                .chars
                .first()
                .is_none_or(|(_, style)| style.background_rgb != Some(background))
        })
        .map_or(0, |i| i + 1);
    for line in &mut lines[start..] {
        if line
            .chars
            .first()
            .is_none_or(|(_, style)| style.background_rgb != Some(background))
        {
            break;
        }
        for (ch, style) in &mut line.chars {
            if matches!(ch, '⠁' | '⠂' | '⠄' | '⠈' | '⠐' | '⠠' | '⡀' | '⢀')
                && !style.bold
                && !style.faint
                && !style.italic
                && !style.inverse
                && !style.underline
                && !style.blink
                && !style.hidden
                && !style.crossed_out
                && style.background_rgb.is_some()
                && style.foreground_rgb.is_some()
            {
                *ch = ' ';
            }
        }
        line.text = line.chars.iter().map(|(ch, _)| *ch).collect();
    }
}

fn codex_composer_start(lines: &[StyledLine]) -> Option<usize> {
    // The live prefix is in column zero; continuation rows start after LIVE_PREFIX_COLS.
    // Stop at the newest prefix, including disabled and shell composers, rather than a transcript echo.
    let start = lines.iter().rposition(|line| {
        line.chars
            .first()
            .is_some_and(|(ch, _)| matches!(ch, '›' | '»' | '!'))
    })?;
    let (marker, style) = lines[start].chars[0];
    (marker != '!' && style.bold && !style.faint).then_some(start)
}

fn codex_input_region(lines: &[StyledLine], cursor_row: Option<usize>) -> Option<Range<usize>> {
    let start = codex_composer_start(lines)?;
    // Selection rows make both the marker and label bold. The textarea only adds bold with inverse for search matches, which can remain after accepting a Vim search.
    if lines[start].chars[1..]
        .iter()
        .find(|(ch, _)| !ch.is_whitespace())
        .is_some_and(|(_, style)| style.bold && !style.faint && !style.inverse)
    {
        return None;
    }
    let padded = if let Some(background) = lines[start].chars[0].1.background_rgb {
        // The composer owns one bottom padding row, even with no statusline or a multiline footer.
        let end = (start + 1..lines.len())
            .find(|&i| {
                lines[i]
                    .chars
                    .first()
                    .is_none_or(|(_, style)| style.background_rgb != Some(background))
            })
            .unwrap_or(lines.len());
        end.checked_sub(1).filter(|&foot| foot > start)
    } else {
        (start + 1..lines.len())
            .rfind(|&i| !lines[i].text.trim().is_empty())
            .and_then(|last| (start + 1..last).rfind(|&i| lines[i].text.trim().is_empty()))
    }
    .filter(|&foot| lines[foot].text.trim().is_empty());
    let ruled = codex_ruled_end(lines, start);
    let foot = match (
        ruled,
        padded,
        codex_footerless_end(lines, start, cursor_row),
    ) {
        // A blank line inside a ruled draft is draft text, never the padding row.
        (Some(rule), _, _) => rule,
        // A blank line inside a draft that runs to the bottom is not the padding row.
        (None, Some(foot), Some(end)) => foot.max(end),
        (None, Some(foot), None) => foot,
        (None, None, Some(end)) => end,
        (None, None, None) => return None,
    };
    // History/Vim searches keep the draft visible but route input into a separate footer editor.
    if lines
        .get(foot + 1..)
        .unwrap_or_default()
        .iter()
        .any(|line| {
            let text = line.text.trim();
            text.starts_with("reverse-i-search:")
                || line
                    .chars
                    .iter()
                    .find(|(ch, _)| !ch.is_whitespace())
                    .is_some_and(|(ch, style)| {
                        matches!(ch, '/' | '?')
                            && !style.bold
                            && !style.faint
                            && style.foreground_index == Some(6)
                    })
        })
    {
        return None;
    }
    let body = &lines[start].text;
    if body.contains("Viewing sub-agent")
        && lines[start].chars[1..]
            .iter()
            .filter(|(ch, _)| !ch.is_whitespace())
            .all(|(_, style)| style.faint)
    {
        return None;
    }
    Some(start..foot)
}

/// CDXC:AgentScreenDetection 2026-12-04 WHY:
/// GitHub #1162: Codex 0.174.0 frames its composer between two grey `─` rules, with no background tint and no blank padding row, whenever the terminal has not told it its background colour. A Codex started in a zmx session with no client attached (a coordinator's thread, an agent created from the CLI) draws that frame. The padding row was how the composer's end was found, so every send and queued message waited on "The codex input box is not on screen yet", and the repaint, reload and watchdog steps could not help: the frame is Codex's real layout, not a damaged one. The rules are the top and bottom border of the whole composer block (`chat_composer.rs` and `composer_layout.rs` at rust-v0.174.0: `Borders::TOP | BOTTOM` on the rect whose one-row insets are the tinted layout's padding rows), so remote image rows and their blank separator sit inside the frame, under the top rule. Measured on 0.174.0 under a client-less zmx: the bottom rule sits directly under the last draft row (also when a long draft scrolls and the footer goes away), continuation rows stay indented, a pasted local image stays inline as `[Image #1]`, and a slash popup is drawn above the top rule. 0.173 in the same terminal still draws the blank padding row. Both rules must be there, of the same width, so an untinted box whose padding row is followed by a footer and some other `─` line, or a bold `›` row above a divider, is never read as framed.
fn codex_ruled_end(lines: &[StyledLine], start: usize) -> Option<usize> {
    if lines[start].chars[0].1.background_rgb.is_some() {
        return None;
    }
    let images = codex_remote_images(lines, start).len();
    let top = match images {
        0 => start.checked_sub(1)?,
        images => start.checked_sub(images + 2)?,
    };
    let width = codex_frame_rule(&lines[top])?;
    let row = (start + 1..lines.len()).find(|&i| {
        lines[i]
            .text
            .chars()
            .next()
            .is_some_and(|ch| !ch.is_whitespace())
    })?;
    (codex_frame_rule(&lines[row]) == Some(width)).then_some(row)
}

/// A frame rule's width: a row of only `─` from column zero.
fn codex_frame_rule(line: &StyledLine) -> Option<usize> {
    let rule = line.text.trim_end();
    let width = rule.chars().count();
    (width >= 20 && rule.chars().all(|ch| ch == '\u{2500}')).then_some(width)
}

/// CDXC:SessionChat 2026-11-18 WHY:
/// GitHub #654: a pasted draft with more lines than Codex's composer shows (36 short lines at 50 rows, 19 at 24; reproduced on Codex CLI 0.169.0) makes the composer scroll to its cursor and grow to the bottom of the screen: the footer and the blank padding row under the draft go away (only a blank last row may stay). The padding row was how the composer's end was found, so the input box read as missing, the paste was never confirmed or submitted, and the message and every one after it waited while the text sat in the composer. The VT capture's cursor is the witness for this shape: the draft's rows run from the `›` row down to the cursor, nothing but blank rows follow, and every row after the first is indented like the composer's continuation rows. A popup or footer under the composer leaves rows after the cursor, so it never qualifies, and a capture with no cursor (wmx) keeps today's reading.
fn codex_footerless_end(
    lines: &[StyledLine],
    start: usize,
    cursor_row: Option<usize>,
) -> Option<usize> {
    let row = cursor_row.filter(|&row| row >= start && row < lines.len())?;
    let blank = |line: &StyledLine| line.text.trim().is_empty();
    // Continuation rows start in the composer's text column; a VT capture may draw the gap as a
    // cursor move, which the styled reader drops, so only the first column is sure to be blank.
    (!blank(&lines[row])
        && lines[row + 1..].iter().all(blank)
        && lines[start + 1..=row]
            .iter()
            .all(|line| blank(line) || line.text.starts_with(char::is_whitespace)))
    .then_some(row + 1)
}

/// Codex marks a scrolled composer with a faint `↑` (more above) or `↓` (more below) at the right
/// end of its first or last visible row. It is not draft text, so it is cleared like the particles
/// above; otherwise a box that scrolled could never read as holding exactly the message.
fn clear_codex_scroll_arrows(lines: &mut [StyledLine]) {
    let Some(start) = codex_composer_start(lines) else {
        return;
    };
    for line in &mut lines[start..] {
        let Some(last) = line.chars.iter().rposition(|(ch, _)| !ch.is_whitespace()) else {
            continue;
        };
        let (ch, style) = line.chars[last];
        let before = line.chars[..last]
            .iter()
            .rev()
            .take_while(|(ch, _)| ch.is_whitespace())
            .count();
        if matches!(ch, '\u{2191}' | '\u{2193}') && style.faint && before > 0 && last > 0 {
            line.chars[last].0 = ' ';
            line.text = line.chars.iter().map(|(ch, _)| *ch).collect();
        }
    }
}

/// Codex renders remote attachments above the marker, separated from its textarea by a blank row,
/// inside the composer block (under the top rule of a ruled one, `codex_ruled_end`).
/// They must count as a draft or clear verification skips Ctrl+C and attaches old images to the next message.
fn codex_remote_images(lines: &[StyledLine], start: usize) -> Vec<String> {
    if start == 0 || !lines[start - 1].text.trim().is_empty() {
        return Vec::new();
    }
    let mut images: Vec<_> = lines[..start - 1]
        .iter()
        .rev()
        .take_while(|line| {
            let label = line.text.trim();
            label
                .strip_prefix("[Image #")
                .and_then(|label| label.strip_suffix(']'))
                .is_some_and(|number| {
                    !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit())
                })
                && line
                    .chars
                    .iter()
                    .filter(|(ch, _)| !ch.is_whitespace())
                    .all(|(_, style)| style.foreground_index == Some(6))
        })
        .map(|line| line.text.trim().to_string())
        .collect();
    images.reverse();
    images
}

/// Input only, excluding transcript and footer. Call with a VT capture when proving a draft empty.
pub fn session_chat_composer_input(agent: &str, screen: &str) -> Option<SessionChatComposerInput> {
    if matches!(agent, "claude" | "openclaude") && super::is_claude_code_agents_screen(screen) {
        return None;
    }
    if agent == "grok" {
        return super::grok_composer_draft(screen).map(|text| {
            // CDXC:AgentScreenDetection 2026-09-09 WHY: Grok's empty composer paints "Type a message..." in RGB 78,78,78 rather than SGR faint. Treating it as a draft held model selections forever; checking its VT style protects real input with the same words.
            // CDXC:AgentScreenDetection 2026-09-16 WHY:
            // Grok's unaccepted next-prompt suggestion is italic RGB 88,88,88. Treating it as typed input made verified clearing fail, blocking /compact and queued chat messages even though typing replaces the suggestion.
            let placeholder = styled_lines(screen)
                .iter()
                .rev()
                .find(|line| super::is_boxed_marker_line(&line.text, '❯'))
                .is_some_and(|line| {
                    let Some(marker) = line.chars.iter().position(|(ch, _)| *ch == '❯') else {
                        return false;
                    };
                    let Some(border) = line
                        .chars
                        .iter()
                        .rposition(|(ch, _)| *ch == '│')
                        .filter(|border| *border > marker)
                    else {
                        return false;
                    };
                    let input_chars: Vec<_> = line.chars[marker + 1..border]
                        .iter()
                        .filter(|(ch, _)| !ch.is_whitespace())
                        .collect();
                    !input_chars.is_empty()
                        && input_chars.iter().all(|(_, style)| {
                            (text == "Type a message..."
                                && style.foreground_rgb == Some([78, 78, 78]))
                                || (style.italic && style.foreground_rgb == Some([88, 88, 88]))
                        })
                });
            SessionChatComposerInput {
                text,
                rows: 1,
                shell_mode: false,
                placeholder,
                attachments: 0,
                text_unreadable: false,
            }
        });
    }
    if agent == "freebuff" {
        let lines: Vec<String> = screen.lines().map(strip_ansi_sgr).collect();
        return freebuff_composer_input(&lines);
    }
    if agent == "dsh" {
        let lines: Vec<String> = screen.lines().map(strip_ansi_sgr).collect();
        return dsh_composer::dsh_composer_input(&lines);
    }
    let mut lines = styled_lines(screen);
    if agent == "empryo" {
        return empryo_composer_input(screen, &lines);
    }
    if agent == "codex" {
        clear_codex_composer_particles(&mut lines);
        clear_codex_scroll_arrows(&mut lines);
    }
    let plain: Vec<_> = lines.iter().map(|line| line.text.clone()).collect();
    if matches!(agent, "pi" | "omp" | "zcode") {
        let (region, omp_shape) = if agent == "zcode" {
            (zcode_input_region(&plain)?, None)
        } else if agent == "pi" {
            (unmarked_rule_input_region(&plain)?, None)
        } else {
            let (region, shape) = omp_input(&plain)?;
            (region, Some(shape))
        };
        let text = plain[region.clone()]
            .iter()
            .enumerate()
            .map(|(index, line)| match omp_shape {
                Some(shape) => omp_row_text(shape, index == 0, line),
                // ZCode's editor pads each row with one space and fills it to the pane's width;
                // the draft moved into the chat is the text alone.
                None if agent == "zcode" => line
                    .strip_prefix(' ')
                    .unwrap_or(line)
                    .trim_end()
                    .to_string(),
                None => line.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n");
        return Some(SessionChatComposerInput {
            text,
            rows: region.len(),
            shell_mode: false,
            placeholder: agent == "omp" && region.len() == 1 && omp_hint_only(&lines[region.start]),
            attachments: 0,
            text_unreadable: false,
        });
    }
    let region = match agent {
        "claude" | "openclaude" => claude_input_region(&plain)?,
        "command-code" => rule_input_region(&plain, &['\u{276f}'])?,
        "antigravity" => antigravity_input_region(&plain)?,
        "cursor" => cursor_input_region(&plain)?,
        "hermes-agent" => hermes_input_region(&plain)?,
        // CDXC:AgentScreenDetection 2026-09-11 DECISION:
        // User: keep Codex 0.153 and earlier working alongside 0.154, with or without stars. The bold prompt and dim placeholder identify input independently of optional particles and background colors.
        "codex" => codex_input_region(&lines, vt_capture_cursor(screen).map(|(row, _)| row))?,
        _ => return None,
    };
    let first = &lines[region.start];
    let marker = first.chars.iter().position(|(ch, _)| {
        if agent == "hermes-agent" {
            *ch == '❯'
        } else {
            !ch.is_whitespace()
        }
    })?;
    // Claude's scrolled box (`claude_scrolled_input_region`) starts on a continuation row: its first
    // character is the draft's, not a marker.
    let unmarked = matches!(agent, "claude" | "openclaude")
        && !CLAUDE_COMPOSER_MARKERS.contains(&first.chars[marker].0);
    let shell_mode = matches!(agent, "claude" | "openclaude") && first.chars[marker].0 == '!';
    let ide_pill = (matches!(agent, "claude" | "openclaude") && !unmarked)
        .then(|| claude_ide_pill(&first.chars[marker + 1..]))
        .flatten()
        .map(|pill| marker + 1 + pill.start..marker + 1 + pill.end);
    let outside_pill = |index: &usize| !ide_pill.as_ref().is_some_and(|pill| pill.contains(index));
    let body_start = if unmarked { marker } else { marker + 1 };
    let body: Vec<_> = (body_start..first.chars.len())
        .filter(outside_pill)
        .map(|index| &first.chars[index])
        .chain(
            lines[region.start + 1..region.end]
                .iter()
                .flat_map(|line| line.chars.iter()),
        )
        .filter(|(ch, _)| !ch.is_whitespace())
        .collect();
    // The shell marker is part of the logical draft, including for paste and returned-prompt comparisons.
    let text_start = if shell_mode { marker } else { body_start };
    let text = std::iter::once(
        (text_start..first.chars.len())
            .filter(outside_pill)
            .map(|index| first.chars[index].0)
            .collect::<String>(),
    )
    .chain(
        plain[region.start + 1..region.end]
            .iter()
            .map(|line| line.trim_end().to_string()),
    )
    .collect::<Vec<_>>()
    .join("\n")
    .trim()
    .to_string();
    // Cursor's caret inverts the first placeholder character while the rest stays faint.
    // CDXC:AgentScreenDetection 2026-12-15 WHY: GitHub #1629: after a turn that failed on its
    // login, Claude Code 2.1.346 shows "Once fixed, resend your message" in its empty input box the
    // same way (`ESC[7mO ESC[2mnce fixed…`). Read as a draft it could not be cleared, so a message
    // held until the user signed in again ended Not sent instead of going out.
    let placeholder = (!body.is_empty()
        && body.iter().enumerate().all(|(index, (_, style))| {
            style.faint
                || (matches!(agent, "claude" | "openclaude") && is_claude_light_theme_hint(style))
                // Hermes's prompt_toolkit placeholder is italic; editable input inherits the terminal style.
                || (agent == "hermes-agent" && style.italic)
                || (matches!(agent, "cursor" | "claude" | "openclaude")
                    && index == 0
                    && style.inverse
                    && body.len() > 1)
        })
        && !text.to_lowercase().contains("[paste"))
        || (matches!(agent, "claude" | "openclaude")
            && !shell_mode
            && is_claude_example_hint(&text, &body))
        || (agent == "antigravity" && is_antigravity_mode_hint(&text, &body))
        || (agent == "command-code" && COMMANDCODE_PLACEHOLDERS.contains(&text.as_str()));
    let mut input = SessionChatComposerInput {
        text,
        rows: region.len(),
        shell_mode,
        placeholder,
        attachments: 0,
        text_unreadable: false,
    };
    if agent == "codex" {
        let mut images = codex_remote_images(&lines, region.start);
        if !images.is_empty() {
            input.rows += images.len() + 1;
            if !input.placeholder && !input.text.is_empty() {
                images.push(input.text);
            }
            input.text = images.join("\n");
            input.placeholder = false;
        }
    }
    Some(input)
}

#[cfg(test)]
mod zcode_tests {
    use super::*;
    use crate::session_chat_composer::detect_session_chat_composer_ready;

    #[test]
    fn zcode_editor_accepts_multiline_drafts_but_not_open_pickers() {
        let screen = "Turn cancelled.\n────────────────────────────────────────\nfirst line\nsecond line\n────────────────────────────────────────\n ◈ zai/glm-5.2 ─ ◉ build ─ ⚡ max ─ ctx 100% left\n";
        let input = session_chat_composer_input("zcode", screen).unwrap();
        assert_eq!(input.text, "first line\nsecond line");
        assert_eq!(input.rows, 2);
        assert!(!detect_session_chat_composer_ready(Some("zcode"), screen)
            .blocks_message_for(Some("zcode")));
        for blocked in [
            String::new(),
            screen.replace("◈ zai", "other"),
            format!("{screen}Choose a model\n"),
        ] {
            assert!(detect_session_chat_composer_ready(Some("zcode"), &blocked)
                .blocks_message_for(Some("zcode")));
            assert!(session_chat_composer_input("zcode", &blocked).is_none());
        }
    }
}

#[cfg(test)]
mod claude_status_line_tests {
    use super::*;

    /// The bottom of session G14iv's screen on 2026-10-27 (200 columns, trimmed): a titled top
    /// rule and a statusline three rows tall, the last with Claude's own "← for agents · 2
    /// feedback drafts" notes.
    fn screen(input_rows: &[&str]) -> String {
        let rule = "─".repeat(120);
        let mut lines = vec![
            "✻ Churned for 6s · done 8:33 AM".to_string(),
            format!("{:>100}", "◉ xhigh · /effort"),
            format!("{} Mr Big Chungus ─", "─".repeat(100)),
        ];
        lines.extend(input_rows.iter().map(|row| row.to_string()));
        lines.push(rule);
        lines.push("  Opus 5.5 (1M) | xhigh | Ctx 57% | $757.85".to_string());
        lines.push("  ff8d2575-b069-47b5-b375-69750cc8353f | …/Ghostex".to_string());
        lines.push(
            "  ⏵⏵ bypass permissions on (shift+tab to cycle) · ← for agents · 2 feedback drafts"
                .to_string(),
        );
        lines.join("\n")
    }

    #[test]
    fn statusline_rows_under_the_input_box_are_never_draft_text() {
        assert_eq!(claude_composer_draft(&screen(&["❯ "])).as_deref(), Some(""));
        assert_eq!(
            crate::session_chat_composer::claude_composer_input_text(&screen(&["❯ "])),
            None
        );
        assert_eq!(
            claude_composer_draft(&screen(&["❯ first line", "  second line", "  ```"])).as_deref(),
            Some("first line second line ```")
        );
    }
}

#[cfg(test)]
mod claude_example_hint_tests {
    use super::*;

    /// Claude Code 2.1.358's input box, as zmx's styled capture serializes its row.
    fn input(row: &str) -> SessionChatComposerInput {
        let rule = "─".repeat(80);
        let screen =
            format!("{rule}\n❯\u{a0}{row}\n{rule}\n  ⏵⏵ auto mode on (shift+tab to cycle)");
        session_chat_composer_input("claude", &screen).unwrap()
    }

    #[test]
    fn the_example_is_no_draft_in_any_theme_colour() {
        for row in [
            // Custom themes: `inactive` #8a6f3c, with and without truecolor.
            "\u{1b}[0m\u{1b}[38;2;138;111;60mTry \"write a test for <filepath>\"\u{1b}[0m",
            "\u{1b}[0m\u{1b}[38;5;137mTry \"fix lint errors\"\u{1b}[0m",
            "\u{1b}[0m\u{1b}[38;2;138;111;60mTry \"create a util logging.py that…\"\u{1b}[0m",
            // The cursor on its first character.
            "\u{1b}[7mT\u{1b}[0m\u{1b}[38;2;138;111;60mry \"fix lint errors\"\u{1b}[0m",
            // The built-in themes.
            "\u{1b}[0m\u{1b}[38;2;95;95;95mTry \"fix lint errors\"\u{1b}[0m",
            "\u{1b}[0m\u{1b}[2mTry \"fix lint errors\"\u{1b}[0m",
        ] {
            assert!(input(row).is_empty(), "{row:?}");
        }
    }

    #[test]
    fn a_draft_stays_a_draft() {
        for row in [
            // Typed text, and the example under NO_COLOR, have no colour of their own.
            "Try \"fix lint errors\"",
            "\u{1b}[7mT\u{1b}[0mry \"fix lint errors\"",
            // More than the example, or only part of it, in the colour.
            "\u{1b}[38;2;138;111;60mTry \"fix lint errors\"\u{1b}[0m please",
            "Try \u{1b}[38;2;138;111;60m\"fix lint errors\"\u{1b}[0m",
            "\u{1b}[38;2;138;111;60mTry \"fix\u{1b}[38;2;1;2;3m lint errors\"\u{1b}[0m",
            // Another coloured input: a slash command, a sentence that only starts the same.
            "\u{1b}[38;2;87;105;247m/compact\u{1b}[0m",
            "\u{1b}[38;2;138;111;60mTry \"this\" and \"that\"\u{1b}[0m",
            "\u{1b}[38;2;138;111;60mTry harder\u{1b}[0m",
        ] {
            assert!(!input(row).is_empty(), "{row:?}");
        }
    }
}

#[cfg(test)]
mod antigravity_mode_hint_tests {
    use super::*;
    use crate::session_chat_composer::detect_session_chat_composer_ready;

    /// The issue #349 screen (Antigravity CLI 1.4.9, account and folder lines removed) with the
    /// styles a live 1.4.9 draws: `>` in 256-colour 111, the hint in 109, typed text in the
    /// default colour.
    fn screen(input_row: &str) -> String {
        let rule = format!("\u{1b}[38;5;238m{}", "─".repeat(55));
        [
            "  Antigravity CLI 1.4.9",
            "  Gemini 3.8 Flash (Medium)",
            "",
            &rule,
            &format!("\u{1b}[38;5;111m>\u{1b}[39m {input_row}"),
            &rule,
            "\u{1b}[38;5;109m? for shortcuts\u{1b}[39m",
        ]
        .join("\n")
    }

    fn hint(text: &str) -> String {
        format!("\u{1b}[38;5;109m{text}\u{1b}[39m")
    }

    #[test]
    fn mode_hints_read_as_an_empty_input() {
        for text in [
            // The issue's capture.
            "Accept-edits mode: file edits auto-approved (shif...",
            // Live 1.4.9 at 120 columns.
            "Accept-edits mode: file edits auto-approved (shift+tab to cycle)",
            "Auto mode: edits & safe commands auto-approved (shift+tab to cycle)",
            "Plan mode: research & plan only (shift+tab to cycle)",
            "Best-of-N mode: fork into parallel arms and pick a winner (shift+tab to cycle)",
            // Live 1.4.9 at 57 columns.
            "Accept-edits mode: file edits auto-approved (shift+...",
            "Auto mode: edits & safe commands auto-approved (shi...",
            // A mode a newer Antigravity may add.
            "Review mode: every change waits for you (shift+tab to cycle)",
        ] {
            let screen = screen(&hint(text));
            assert!(
                !detect_session_chat_composer_ready(Some("antigravity"), &screen)
                    .blocks_message_for(Some("antigravity")),
                "{text}"
            );
            let input = session_chat_composer_input("antigravity", &screen).unwrap();
            assert!(input.is_empty(), "{text}");
        }
        // Default mode shows no hint.
        assert!(session_chat_composer_input("antigravity", &screen(""))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn typed_text_with_the_same_words_stays_a_draft() {
        for text in [
            "Accept-edits mode: file edits auto-approved (shift+tab to cycle)",
            "Accept-edits mode: file edits auto-approved (shif...",
            "Plan mode: research & plan only",
            "Plan mode: research & plan only (shift+tab to cycle) and then fix #349",
        ] {
            let input = session_chat_composer_input("antigravity", &screen(text)).unwrap();
            assert!(!input.is_empty(), "{text}");
            assert_eq!(input.text, text);
        }
        // Coloured, but not a hint Antigravity draws.
        for text in ["Plan the release", "Accept-edits mode: on (shift+tab)"] {
            assert!(
                !session_chat_composer_input("antigravity", &screen(&hint(text)))
                    .unwrap()
                    .is_empty(),
                "{text}"
            );
        }
    }

    /// The input rows of zmx 0.8.1's VT capture (`zmx history --vt --screen`, the capture
    /// gxserver reads) of a live Antigravity CLI 1.4.9, which serializes its colours as RGB.
    #[test]
    fn zmx_captures_tell_the_hint_from_typed_text() {
        let rule = "\u{1b}[0m\u{1b}[38;2;60;64;67m────────────────────────────────────────";
        let capture = |row: &str| {
            format!("{rule}\n\u{1b}[0m\u{1b}[38;2;138;180;248m>\u{1b}[1C\u{1b}[0m{row}\n{rule}\n\u{1b}[0m? for shortcuts")
        };
        let hint = capture("\u{1b}[38;2;154;160;166mAccept-edits mode: file edits auto-approved (shift+tab to cycle)\u{1b}[0m");
        assert!(session_chat_composer_input("antigravity", &hint)
            .unwrap()
            .is_empty());
        let typed =
            session_chat_composer_input("antigravity", &capture("Accept-edits mode: file edits"))
                .unwrap();
        assert!(!typed.is_empty());
        assert_eq!(typed.text, "Accept-edits mode: file edits");
    }

    /// Issue #637: a turn that ends on a Markdown link makes agy write the OSC-8 hyperlink reset
    /// (`ESC ] 8 ; ; ESC \`) at the start of the composer's top rule, with either terminator.
    #[test]
    fn a_hyperlink_reset_on_the_top_rule_leaves_the_input_empty() {
        for reset in ["\u{1b}]8;;\u{1b}\\", "\u{1b}]8;;\u{7}", "\u{1b}(B"] {
            let screen = format!(
                "\u{1b}[0m[Option B](ghostex-answer:Q1)\n\u{1b}[0m\u{1b}[38;5;8m{reset}{rule}\u{1b}[0m\n\u{1b}[0m\u{1b}[38;5;12m>\u{1b}[0m\n\u{1b}[0m\u{1b}[38;5;8m{rule}\u{1b}[0m",
                rule = "─".repeat(60)
            );
            assert!(
                session_chat_composer_input("antigravity", &screen)
                    .unwrap()
                    .is_empty(),
                "{reset:?}"
            );
            assert!(
                !detect_session_chat_composer_ready(Some("antigravity"), &screen)
                    .blocks_message_for(Some("antigravity")),
                "{reset:?}"
            );
        }
    }

    #[test]
    fn a_message_pasted_over_the_hint_reads_as_the_message() {
        // Typing replaces the hint, so paste verification reads the message, not the hint.
        let input =
            session_chat_composer_input("antigravity", &screen("fix the failing test")).unwrap();
        assert!(!input.is_empty());
        assert_eq!(input.text, "fix the failing test");
        // A message that spells the hint itself still reads as typed.
        let typed = "Accept-edits mode: file edits auto-approved (shift+tab to cycle)";
        assert_eq!(
            session_chat_composer_input("antigravity", &screen(typed))
                .unwrap()
                .text,
            typed
        );
    }
}

#[cfg(test)]
mod claude_ide_pill_tests {
    use super::*;
    use crate::session_chat_composer::{
        claude_composer_input_text, detect_session_chat_composer_ready,
    };

    /// The bottom of a Claude Code 2.1.312 screen with `/ide` connected: the input row starts with
    /// the IDE pill in the theme's `ide` colour (RGB 71,130,200 in the dark theme), typed text in
    /// the default colour after it.
    fn screen(input_row: &str) -> String {
        let rule = "─".repeat(80);
        [
            "✻ Churned for 6s".to_string(),
            rule.clone(),
            format!("❯ {input_row}"),
            rule,
            "  ⏵⏵ bypass permissions on (shift+tab to cycle)".to_string(),
        ]
        .join("\n")
    }

    fn pill(label: &str) -> String {
        format!("\u{1b}[38;2;71;130;200m[⧉ {label}]\u{1b}[39m ")
    }

    const LABELS: &[&str] = &[
        "In main.rs",
        "3 lines selected",
        "1 line selected",
        "12 lines from main.rs",
        "In session_chat_co…poser_input.rs",
    ];

    #[test]
    fn the_ide_pill_reads_as_an_empty_input() {
        for label in LABELS {
            let screen = screen(&pill(label));
            let input = session_chat_composer_input("claude", &screen).unwrap();
            assert!(input.is_empty(), "{label}: {:?}", input.text);
            assert!(
                !detect_session_chat_composer_ready(Some("claude"), &screen)
                    .blocks_message_for(Some("claude")),
                "{label}"
            );
            assert_eq!(
                claude_composer_draft(&screen).as_deref(),
                Some(""),
                "{label}"
            );
            assert_eq!(claude_composer_input_text(&screen), None, "{label}");
        }
        // ANSI themes colour it by palette index.
        let ansi = screen("\u{1b}[94m[⧉ In main.rs]\u{1b}[39m ");
        assert!(session_chat_composer_input("claude", &ansi)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn text_typed_after_the_pill_reads_as_the_draft() {
        for label in LABELS {
            let screen = screen(&format!("{}fix the failing test", pill(label)));
            let input = session_chat_composer_input("claude", &screen).unwrap();
            assert!(!input.is_empty(), "{label}");
            assert_eq!(input.text, "fix the failing test", "{label}");
            assert_eq!(
                claude_composer_draft(&screen).as_deref(),
                Some("fix the failing test"),
                "{label}"
            );
        }
    }

    #[test]
    fn typed_brackets_stay_a_draft() {
        // The same characters typed by hand carry the default colour.
        for typed in ["[⧉ In main.rs]", "[⧉ 3 lines selected] and more"] {
            let input = session_chat_composer_input("claude", &screen(typed)).unwrap();
            assert!(!input.is_empty(), "{typed}");
            assert_eq!(input.text, typed);
        }
        // Coloured, but not a label Claude's pill spells.
        let other = screen("\u{1b}[38;2;71;130;200m[⧉ Notes]\u{1b}[39m ");
        assert!(!session_chat_composer_input("claude", &other)
            .unwrap()
            .is_empty());
    }

    /// The input rows as zmx's VT capture (`zmx history --vt --screen`) serializes them.
    #[test]
    fn zmx_captures_tell_the_pill_from_typed_text() {
        let rule = "\u{1b}[0m\u{1b}[38;2;136;136;136m────────────────────────────────────────";
        let capture = |row: &str| {
            format!("{rule}\n\u{1b}[0m❯\u{1b}[1C{row}\n{rule}\n\u{1b}[0m  ? for shortcuts")
        };
        for label in ["In main.rs", "3 lines selected"] {
            let screen = capture(&format!(
                "\u{1b}[38;2;71;130;200m[⧉ {label}]\u{1b}[0m\u{1b}[7m \u{1b}[0m"
            ));
            assert!(
                session_chat_composer_input("claude", &screen)
                    .unwrap()
                    .is_empty(),
                "{label}"
            );
            assert!(
                !detect_session_chat_composer_ready(Some("claude"), &screen)
                    .blocks_message_for(Some("claude")),
                "{label}"
            );
        }
        let typed = session_chat_composer_input(
            "claude",
            &capture("\u{1b}[38;2;71;130;200m[⧉ In main.rs]\u{1b}[0m hello"),
        )
        .unwrap();
        assert_eq!(typed.text, "hello");
    }
}

#[cfg(test)]
mod cursor_zen_tests {
    use super::*;
    use crate::session_chat_composer::{
        detect_session_chat_composer_ready, SessionChatComposerState,
    };

    /// GitHub #422's screen, exactly as reported: zen mode, nothing under the footer.
    const ISSUE_422_ZEN: &str = "  Cursor Agent\n  v2026.11.05-86047df\n  Tip: Use /plan to plan execution and reach the right outcome faster.\n  \u{2192} Plan, search, build anything\n  New Agent \u{b7} Auto Balance \u{b7} 0 used\n";

    /// Cursor 2026.11.05 in zen mode without a truecolor terminal, captured 2026-11-05: the
    /// borderless input with its padding and the Ghostex statusline row under the footer.
    const BORDERLESS_WITH_CONTEXT: &str = "\n\n  Cursor Agent\n  v2026.11.05-86047df\n  Tip: Use /skills to give Cursor specialized knowledge for tasks.\n\n\n\n\n  \u{2192} Plan, search, build anything\n\n\n  New Agent \u{b7} Grok 4.7 256K Medium Fast \u{b7} 0 used\n  scratch \u{b7} \u{2014} \u{b7} Ctx 0% used\n";

    fn ready(screen: &str) -> bool {
        detect_session_chat_composer_ready(Some("cursor"), screen).state
            == SessionChatComposerState::Ready
    }

    #[test]
    fn zen_mode_input_with_nothing_under_its_footer_is_the_input_box() {
        // The first send reads readiness, later sends read the input itself.
        assert!(ready(ISSUE_422_ZEN));
        let input = session_chat_composer_input("cursor", ISSUE_422_ZEN).expect("zen input");
        assert_eq!(input.text, "Plan, search, build anything");
        assert_eq!(input.rows, 1);
        // The same screen with Cursor's blank padding rows.
        let padded = ISSUE_422_ZEN
            .replace("  \u{2192}", "\n\n  \u{2192}")
            .replace("  New Agent", "\n\n  New Agent");
        assert!(ready(&padded));
        // A typed draft over two rows.
        let draft = ISSUE_422_ZEN.replace(
            "Plan, search, build anything\n",
            "fix the login\n    check please\n",
        );
        let input = session_chat_composer_input("cursor", &draft).expect("two-row draft");
        assert_eq!(input.text, "fix the login\n    check please");
        assert_eq!(input.rows, 2);
    }

    #[test]
    fn borderless_input_over_the_context_row_still_needs_its_padding() {
        assert!(ready(BORDERLESS_WITH_CONTEXT));
        let input = session_chat_composer_input("cursor", BORDERLESS_WITH_CONTEXT)
            .expect("borderless input");
        assert_eq!(input.text, "Plan, search, build anything");
        let unpadded = BORDERLESS_WITH_CONTEXT.replace("\n\n\n  New Agent", "\n  New Agent");
        assert!(!ready(&unpadded));
    }

    #[test]
    fn a_picker_or_other_rows_under_the_footer_are_not_the_input_box() {
        // Anything but the context row under the footer is a menu or transcript.
        for screen in [
            format!("{ISSUE_422_ZEN}   \u{2192} /model [filter]           Select model (Tab to edit)\n     /mcp-integration\n"),
            format!("{ISSUE_422_ZEN}  scratch \u{b7} \u{2014} \u{b7} Ctx 0% used\n  \u{2193} more below\n"),
            ISSUE_422_ZEN.replace("  New Agent \u{b7} Auto Balance \u{b7} 0 used\n", ""),
        ] {
            assert!(!ready(&screen), "{screen}");
            assert!(session_chat_composer_input("cursor", &screen).is_none(), "{screen}");
        }
    }
}
