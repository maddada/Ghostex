/*
CDXC:AgentScreenDetection 2026-11-29 WHY:
Antigravity CLI's tool permission panel, read off the screen: agy fires no hook that names the request, so the screen is the only source for an approval card. Measured against agy 1.5.20 on a zmx pty at 200 and 80 columns and at 50, 30, 20, 16 and 12 rows; it replaces the agy 1.2.14 notes of 2026-10-01, which had the panel's own lines right but guessed that every line of a command is indented deeper than they are.

    ● Ran (echo hello-one) (ctrl+o to expand)
    Command
    ────────────────── (as wide as the terminal)
    Requesting permission for:
       echo hello-one
    Run this command?
    > 1. Yes, run command
      2. Yes, and always allow in this conversation for commands that start with 'echo'
      3. Yes, and always allow for commands that start with 'echo' (Persist to settings.json)
      4. No, cancel
      ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command
    esc to cancel                                         Gemini 4 Neon · high

- The panel's own lines (title, rule, lead line, question, the highlighted row) start in the first column; the other rows and the hint are two columns in. The rule and the status line span the terminal.
- A command's first line is three columns in. A long line wraps at words six columns short of the terminal's width and continues in the first column, a word longer than that is cut there (and the first line stays empty), and every further line of a multi-line command is three columns in again. So a command can draw any line in the first column, a title, a rule up to six columns short of the terminal and a lead line of its own included (measured: a three-line `echo` drew a second "Command", rule and "Requesting permission for:" over its last line).
- A multi-line command shows its first four lines and `⋯ (10 lines hidden)`; Ctrl+G opens it whole in a view of its own ("Requested Permission (Editable)", `enter confirm · esc back`), which has no rows and takes typed digits as text.
- A request taller than the terminal is cut to fit: the command's last shown line ends in `...` (four lines are always kept), a diff ends in `… 12 more lines (f for full diff)`. Only a terminal shorter than the cut panel (about 17 rows) loses the panel's top lines, title first.
- A file panel is titled "Create file" or "Pending edit" and shows the path in the first column, then numbered diff lines two or more columns in, wrapped eight columns in, over "Allow creation of this file?" (`Yes, allow creation` / `No, deny creation`) or "Accept this file edit?" (`Yes, accept this change` / `No, reject this change`) and the hint `↑/↓ Navigate · f full diff`.
- A long row wraps two columns short of the terminal and continues in the first column, so a wrapped line can start with `1.`; the quoted start of the command is cut at 80 characters.
- Replies and their Markdown are two columns in (a Markdown rule is six dashes there); tool lines (`● Ran`, `○ Thought`) and the echoed prompt under its 60-dash rule are in the first column.

The panel becomes the same `permissionPrompt` terminal notice Claude's dialog does, with every row carried verbatim, and is answered by the row's printed number: a digit picks the row at once with no Enter. Liveness is the Navigate hint directly under the rows with only agy's status line below it; the TUI erases the panel once it is answered.
*/

use crate::session_chat_options::{normalize_spaces, strip_ansi_sgr};
use crate::session_chat_resume_prompt::{
    parse_picker_row, SessionChatTerminalPicker, SessionChatTerminalPickerKind,
    SessionChatTerminalPickerRow,
};

const REQUEST_LEAD: &str = "Requesting permission for:";
const NAVIGATE_HINT: &str = "↑/↓ Navigate";
/// The panel plus the command it quotes; a long command wraps over several lines, so the whole
/// screen is read (it was 40 lines, and a taller request came out empty).
const SCAN_LINES: usize = 400;
/// Said in place of a request's start when the screen does not show the panel's own start.
const START_OFF_SCREEN: &str =
    "\u{2026} the screen does not show where this starts, only the terminal does \u{2026}";
/// Said first when the screen shows more than one place the request could start.
const MORE_THAN_ONE_REQUEST: &str = "\u{2026} the screen shows more than one request, so check the terminal before you answer \u{2026}";
/// Said in place of the request when the panel shows none between its lead line and question.
const NO_REQUEST: &str = "\u{2026} the screen shows no request, only the terminal does \u{2026}";
/// Said first when agy itself shows only part of the request.
const PART_HIDDEN: &str =
    "\u{2026} Antigravity shows only part of this on its screen, the rest is in the terminal \u{2026}";
/// Only agy's status line (and a custom statusline) may follow the hint.
const TAIL_LINES: usize = 3;
const DETAIL_MAX_CHARS: usize = 1_600;
/// The most lines of the request the card carries; a longer one keeps its first and last lines.
const REQUEST_MAX_LINES: usize = 12;
/// The longest title agy draws over a panel's rule ("Command", "Create file", "Pending edit").
const TITLE_MAX_CHARS: usize = 40;
/// How agy starts the line that stands for the lines of a command it folds away
/// (`⋯ (10 lines hidden)`).
const FOLD_MARK: char = '\u{22EF}';
/// What agy ends a command's last shown line with when it cuts the command to fit the terminal.
const CUT_MARK: &str = "...";
/// The fewest lines agy keeps of a command it cuts, so a shorter one that ends in `...`
/// (`go test ./...`) was typed that way.
const CUT_MIN_LINES: usize = 4;
/// agy's line for the rest of a diff it does not draw (`… 12 more lines (f for full diff)`).
const DIFF_CUT_LEAD: char = '\u{2026}';
const DIFF_CUT_WORDS: &str = "more line";

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && line.chars().all(|ch| ch == '─')
}

/// How far a line is indented, in characters.
fn indent(line: &str) -> usize {
    line.chars().take_while(|ch| *ch == ' ').count()
}

/// How many columns a line takes.
fn width(line: &str) -> usize {
    line.chars().count()
}

/// A panel's title: a few words in the first column that start with a capital ("Command",
/// "Create file", "Pending edit"), never a tool line (`● Ran`), the echoed prompt (`> …`), the
/// input box or a reply, which is two columns in.
fn is_title(line: &str) -> bool {
    line.chars().count() <= TITLE_MAX_CHARS
        && line
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase())
}

/// One of the panel's rows as agy draws it: the highlighted one behind its marker at the panel's
/// indent, every other two columns in. A wrapped label continues at the panel's indent with no
/// marker, so that line is never a row, whatever it starts with.
fn panel_row(line: &str, panel_indent: usize) -> Option<(bool, u32, String)> {
    let (selected, number, label) = parse_picker_row(line)?;
    let expected = if selected {
        panel_indent
    } else {
        panel_indent + 2
    };
    (indent(line) == expected).then_some((selected, number, label))
}

/// The live permission panel, or `None` when the screen shows none.
pub fn detect_antigravity_permission_picker(text: &str) -> Option<SessionChatTerminalPicker> {
    detect_antigravity_permission_picker_with_command(text).map(|(picker, _)| picker)
}

/// [`detect_antigravity_permission_picker`] and the request it asks about, line by line (the
/// command, or a file's path and diff), for the card's `approvalCommand`, with the lines gxserver
/// wrote into it.
pub fn detect_antigravity_permission_picker_with_command(
    text: &str,
) -> Option<(
    SessionChatTerminalPicker,
    Option<crate::session_chat_approval_cut::ApprovalCommandText>,
)> {
    let PanelRead {
        heading,
        rows,
        selected_index,
        notes,
        lines,
    } = read_panel(text)?;
    // A request longer than the card carries keeps its first and its last lines
    // (session_chat_approval_cut.rs): the end of a command is part of what is asked.
    let command = crate::session_chat_approval_cut::approval_command_from_lines(
        &notes,
        &lines,
        REQUEST_MAX_LINES,
        DETAIL_MAX_CHARS,
    );
    let request = notes
        .iter()
        .copied()
        .chain(lines.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let detail = format!("{heading} {request}").trim().to_string();
    let detail =
        crate::session_chat_approval_cut::head_and_tail_chars(&detail, DETAIL_MAX_CHARS, " ");
    Some((
        SessionChatTerminalPicker {
            kind: SessionChatTerminalPickerKind::AntigravityPermission,
            detail: Some(detail),
            rows,
            selected_index,
        },
        command,
    ))
}

/// The panel as the screen shows it, before the card's cuts.
struct PanelRead {
    /// The panel's question ("Run this command?").
    heading: String,
    /// Its rows; none when the screen does not show for sure what is asked (`notes`).
    rows: Vec<SessionChatTerminalPickerRow>,
    selected_index: usize,
    /// gxserver's own lines for the card, said first.
    notes: Vec<&'static str>,
    /// Every line of the request the screen shows.
    lines: Vec<String>,
}

/// What a pick of a row on the chat's card for this panel was made on: the panel's question, every
/// line of its request and its rows, as the screen showed them when the pick arrived, and the row
/// picked. Not the card's cut text: two long requests that differ only in their middle are two
/// requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AntigravityRowPick {
    pub heading: String,
    pub request: Vec<String>,
    pub rows: Vec<(u32, String)>,
    pub choice_index: usize,
}

/// The pick of row `choice_index` on the panel `text` shows. `None` when the screen shows no
/// panel, one that is answered in the terminal only (it has no rows), or one without that row.
pub fn antigravity_row_pick(text: &str, choice_index: usize) -> Option<AntigravityRowPick> {
    let panel = read_panel(text)?;
    (choice_index < panel.rows.len()).then(|| AntigravityRowPick {
        heading: panel.heading,
        request: panel.lines,
        rows: panel
            .rows
            .into_iter()
            .map(|row| (row.number, row.label))
            .collect(),
        choice_index,
    })
}

/// The key that answers `pick`, read off `text`, only while `text` still shows the panel the pick
/// was made on: the same question, request and rows. Which row is highlighted may differ, since a
/// digit picks its row wherever the highlight sits.
pub fn antigravity_row_answer_key(text: &str, pick: &AntigravityRowPick) -> Option<String> {
    if antigravity_row_pick(text, pick.choice_index).as_ref() != Some(pick) {
        return None;
    }
    detect_antigravity_permission_picker(text)?.answer_key(pick.choice_index)
}

fn read_panel(text: &str) -> Option<PanelRead> {
    let mut window: Vec<String> = text
        .lines()
        .rev()
        .map(|raw| {
            normalize_spaces(&strip_ansi_sgr(raw))
                .trim_end()
                .to_string()
        })
        .filter(|line| !line.trim().is_empty())
        .take(SCAN_LINES)
        .collect();
    window.reverse();
    let hint = window
        .iter()
        .rposition(|line| line.contains(NAVIGATE_HINT))?;
    if window.len() - hint > TAIL_LINES {
        return None;
    }
    // CDXC:AgentScreenDetection 2026-11-29 WHY: Row 1 used to be the last line above the hint that read as a row numbered 1, so a row whose label wrapped onto a line starting with `1.` (measured at 80 columns: the quoted start of a command is cut at 80 characters and the row continues in the first column) became row 1, its heading did not end in `?`, and the panel was not read at all: no card, and the check that keeps a question's digits out of a permission panel saw none (the security review of #869, finding A). The question is the nearest line above the hint that ends in `?` with row 1 drawn as a row directly under it, and the rows count up from 1; any other line between them is the wrapped rest of the row above.
    let question = (0..hint).rev().find(|&index| {
        window[index].ends_with('?')
            && index + 1 < hint
            && panel_row(&window[index + 1], indent(&window[index]))
                .is_some_and(|(_, number, _)| number == 1)
    })?;
    let heading = window[question].trim().to_string();
    let panel_indent = indent(&window[question]);
    let mut rows: Vec<SessionChatTerminalPickerRow> = Vec::new();
    for line in &window[question + 1..hint] {
        match panel_row(line, panel_indent) {
            Some((selected, number, label)) if number as usize == rows.len() + 1 => {
                rows.push(SessionChatTerminalPickerRow {
                    number,
                    label,
                    selected,
                })
            }
            _ => {
                let row = rows.last_mut()?;
                row.label.push(' ');
                row.label.push_str(line.trim());
            }
        }
    }
    // agy's ask_question panel (`Question 1/n:` over its options and a trailing "Write-in..."
    // row) is answered by its own question card, even when its options read Yes and No.
    if !rows.iter().any(|row| row.label.starts_with("Yes"))
        || !rows.iter().any(|row| row.label.starts_with("No"))
        || rows.iter().any(|row| row.label.starts_with("Write-in"))
    {
        return None;
    }
    let mut selected_index = rows.iter().position(|row| row.selected)?;
    // The request sits between the command panel's lead line (or a file panel's rule) and the
    // question; a file panel shows the path and its diff there.
    //
    // CDXC:AgentScreenDetection 2026-11-29 WHY: Where the request starts was read three ways, each from a guess about what agy draws, and each could be made to show a harmless part of what runs: after the nearest rule or lead line above the question (a command holding a line of dashes lost everything above it), after the first lead line on the screen (output above the panel could plant one), then after the last lead line or title-and-rule pair at the panel's indent, on the guess that a command's own lines are always indented deeper. Measured on agy 1.5.20, that guess is wrong: a wrapped command line continues in the first column, so a command draws a title, a rule and a lead line of its own there, and with the panel's real start off the screen (a terminal of 12 rows) the card showed only what followed them (the security review of #866, finding 2). What a command cannot draw is the panel's rule: a wrapped line is at least six columns short of the terminal, and the rule spans it, as agy's status line under the hint does. So the request starts at the last title line with a rule under it that is exactly as wide as the widest line under the hint, both in the first column; under it the lead line (a command panel) or the path and diff (a file panel). Nothing above that rule is read, so output above the panel (a tool line and the echoed prompt's rule, a reply's Markdown) no longer makes a panel one that is answered in the terminal (finding 7). Without such a rule the start is not on the screen for sure, and a lead line or a title-and-rule pair under it is another place the request could start: the card then says so, offers no rows to answer (only Terminal view), gxserver refuses a row picked on it (`answer_key` finds none), and Autopilot leaves it, as before. Not closed: after the terminal was made shorter while an earlier panel was up, that panel's top lines can stay in the scrollback above a later panel whose own top is off the screen, and the card then shows both.
    let screen_width = window[hint + 1..].iter().map(|line| width(line)).max();
    let head = screen_width
        .filter(|_| panel_indent == 0)
        .and_then(|screen_width| {
            (1..question).rev().find(|&index| {
                is_rule(&window[index])
                    && indent(&window[index]) == 0
                    && width(&window[index]) == screen_width
                    && is_title(&window[index - 1])
            })
        });
    let is_lead = |index: usize| {
        window[index].trim() == REQUEST_LEAD && indent(&window[index]) == panel_indent
    };
    let is_title_and_rule = |index: usize| {
        index > 0
            && is_rule(&window[index])
            && indent(&window[index]) == panel_indent
            && indent(&window[index - 1]) == panel_indent
            && !is_rule(&window[index - 1])
    };
    let (start, command_panel) = match head {
        Some(rule) if rule + 1 < question && is_lead(rule + 1) => (rule + 2, true),
        Some(rule) => (rule + 1, false),
        // What the screen shows of a request whose start it does not show for sure.
        None => (
            (0..question)
                .rev()
                .find(|&index| is_lead(index) || is_title_and_rule(index))
                .map_or(0, |index| index + 1),
            false,
        ),
    };
    let more_starts = (start..question).any(|index| is_lead(index) || is_title_and_rule(index));
    let lines: Vec<String> = window[start..question]
        .iter()
        .map(|line| line.trim().to_string())
        .collect();
    // CDXC:AgentScreenDetection 2026-11-29 WHY: agy does not always draw the whole request (measured, agy 1.5.20): a command of more than a few lines shows four and `⋯ (10 lines hidden)`, a command taller than the terminal ends its last shown line in `...`, and a diff ends in `… 12 more lines (f for full diff)`. The card showed those lines as if they were the request, so a person could allow shell lines neither the card nor the screen showed. Such a panel is answered in the terminal, where Ctrl+G or F opens the rest. A command of fewer than four lines that ends in `...` was typed that way (`go test ./...`): agy keeps four lines of a command it cuts.
    let part_hidden = lines.iter().any(|line| {
        line.starts_with(FOLD_MARK)
            || (line.starts_with(DIFF_CUT_LEAD) && line.contains(DIFF_CUT_WORDS))
    }) || (command_panel
        && lines.len() >= CUT_MIN_LINES
        && lines.last().is_some_and(|line| line.ends_with(CUT_MARK)));
    let mut notes = Vec::new();
    if more_starts {
        notes.push(MORE_THAN_ONE_REQUEST);
    }
    if head.is_none() {
        notes.push(START_OFF_SCREEN);
    } else if lines.is_empty() {
        notes.push(NO_REQUEST);
    }
    if part_hidden {
        notes.push(PART_HIDDEN);
    }
    // The screen does not show for sure what is asked: the card is answered in the terminal.
    if !notes.is_empty() {
        rows.clear();
        selected_index = 0;
    }
    Some(PanelRead {
        heading,
        rows,
        selected_index,
        notes,
        lines,
    })
}
