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
- A long row wraps two columns short of the terminal and continues in the first column; the quoted start of the command is cut at 80 characters. So below about 165 columns the lines under the question hold text the agent chose at their start: a wrapped line can read as a row or as a question of its own.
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
/// The most of a request a card that can be answered carries: more than agy draws on any
/// terminal, so such a card always shows the whole request (the chat folds a long one and opens it
/// in place). A longer one is cut and answered in the terminal.
const REQUEST_MAX_LINES: usize = 120;
const REQUEST_MAX_CHARS: usize = 20_000;
/// The most of a request a card without rows carries: its first and last lines. What it shows
/// may start anywhere in the scrollback.
const UNSURE_REQUEST_MAX_LINES: usize = 12;
/// Said first when the lines under the question do not read as agy's rows for sure.
const ROWS_UNCLEAR: &str =
    "\u{2026} the screen does not show the choices for sure, so answer it in the terminal \u{2026}";
/// Said first when the request is longer than a card carries.
const TOO_LONG: &str =
    "\u{2026} this is too long to show here, check all of it in the terminal \u{2026}";
/// The mark agy draws in front of the highlighted row.
const HIGHLIGHT_MARK: char = '>';
/// Part of the hint under agy's ask_question panel, which its own card answers.
const QUESTION_PANEL_HINT: &str = "esc Skip";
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
    let line = line.trim_matches(' ');
    !line.is_empty() && line.chars().all(|ch| ch == '─')
}

/// How far a line is indented: its plain spaces, and no other kind of space. A command can put a
/// no-break space where agy puts a plain one.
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

/// What a line under the panel's question is.
enum RowLine {
    /// One of agy's rows, drawn as agy draws it: `> 3. label` at the panel's indent for the
    /// highlighted row, `  3. label` two columns in for every other, plain spaces only.
    Row {
        selected: bool,
        number: u32,
        label: String,
    },
    /// Text that reads as a numbered row and is not drawn as agy draws one.
    RowLike { number: u32, label: String },
    /// Anything else: the wrapped rest of the row above.
    Text,
}

/// `line` (as captured) read as a line under the question of a panel at `panel_indent`.
fn row_line(line: &str, panel_indent: usize) -> RowLine {
    let Some((_, number, label)) = parse_picker_row(line) else {
        return RowLine::Text;
    };
    let drawn = &line[indent(line)..];
    let (selected, rest) = match drawn.strip_prefix(HIGHLIGHT_MARK) {
        Some(rest) => (true, rest.strip_prefix(' ')),
        None => (false, Some(drawn)),
    };
    let at_indent = indent(line)
        == if selected {
            panel_indent
        } else {
            panel_indent + 2
        };
    let numbered = rest.is_some_and(|rest| {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(". ")
    });
    if at_indent && numbered {
        RowLine::Row {
            selected,
            number,
            label,
        }
    } else {
        RowLine::RowLike { number, label }
    }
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
        ..
    } = read_panel(text)?;
    // CDXC:AgentScreenDetection 2026-11-30 WHY: A request of more than 12 lines or 1,600 characters reached the card as its first and last lines around a count, with all its rows: a new file of 30 lines, whole on agy's screen, was allowed from a card that showed 12 of them (the security review of #879, finding 4). A card with rows now carries every line the screen shows, and the chat folds a long text itself with a way to open it in place (packages/gx-chat-core/src/questions/approval_text.rs). Only a card without rows is cut here, first and last lines (session_chat_approval_cut.rs): what it shows may start anywhere in the scrollback.
    let (max_lines, max_chars) = if rows.is_empty() {
        (UNSURE_REQUEST_MAX_LINES, DETAIL_MAX_CHARS)
    } else {
        (REQUEST_MAX_LINES, REQUEST_MAX_CHARS)
    };
    let command = crate::session_chat_approval_cut::approval_command_from_lines(
        &notes, &lines, max_lines, max_chars,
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
    /// Every line of the request the screen shows, without the spaces around it.
    lines: Vec<String>,
    /// The same lines as captured, with their indent: a wrapped rest starts in the first column,
    /// a new line of a command three columns in.
    captured: Vec<String>,
}

/// What a pick of a row on the chat's card for this panel was made on: the panel's question, every
/// line of its request as captured (its indent and its kind of spaces included) and its rows, as
/// the screen showed them when the pick arrived, and the row picked.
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
        request: panel.captured,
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
    // Every line twice: as captured (the request, the rows and every indent are read from it),
    // and with every kind of space made a plain one, in which the panel's own words are matched
    // and a forged start is looked for.
    let mut captured: Vec<String> = text
        .lines()
        .rev()
        .map(|line| {
            strip_ansi_sgr(line)
                .trim_end_matches([' ', '\t', '\r'])
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .take(SCAN_LINES)
        .collect();
    captured.reverse();
    let window: Vec<String> = captured.iter().map(|line| normalize_spaces(line)).collect();
    let hint = window
        .iter()
        .rposition(|line| line.contains(NAVIGATE_HINT))?;
    if window.len() - hint > TAIL_LINES || window[hint].contains(QUESTION_PANEL_HINT) {
        return None;
    }
    // CDXC:AgentScreenDetection 2026-11-29 WHY: Where the request starts was read three ways, each from a guess about what agy draws, and each could be made to show a harmless part of what runs: after the nearest rule or lead line above the question (a command holding a line of dashes lost everything above it), after the first lead line on the screen (output above the panel could plant one), then after the last lead line or title-and-rule pair at the panel's indent, on the guess that a command's own lines are always indented deeper. Measured on agy 1.5.20, that guess is wrong: a wrapped command line continues in the first column, so a command draws a title, a rule and a lead line of its own there, and with the panel's real start off the screen (a terminal of 12 rows) the card showed only what followed them (the security review of #866, finding 2). What a command cannot draw is the panel's rule: a wrapped line is at least six columns short of the terminal, and the rule spans it, as agy's status line under the hint does. So the request starts at the last title line with a rule under it that is exactly as wide as the widest line under the hint, both in the first column; under it the lead line (a command panel) or the path and diff (a file panel). Nothing above that rule is read, so output above the panel (a tool line and the echoed prompt's rule, a reply's Markdown) no longer makes a panel one that is answered in the terminal (finding 7). Without such a rule the start is not on the screen for sure, and a lead line or a title-and-rule pair under it is another place the request could start: the card then says so, offers no rows to answer (only Terminal view), gxserver refuses a row picked on it (`answer_key` finds none), and Autopilot leaves it, as before. Not closed: after the terminal was made shorter while an earlier panel was up, that panel's top lines can stay in the scrollback above a later panel whose own top is off the screen, and the card then shows both.
    let screen_width = captured[hint + 1..].iter().map(|line| width(line)).max();
    let head = screen_width.and_then(|screen_width| {
        (1..hint).rev().find(|&index| {
            is_rule(&captured[index])
                && indent(&captured[index]) == 0
                && width(&captured[index]) == screen_width
                && is_title(&captured[index - 1])
        })
    });
    let panel_from = head.map_or(0, |rule| rule + 1);
    // CDXC:AgentScreenDetection 2026-11-30 WHY: The question was the nearest line above the hint that ends in `?` with a row 1 under it, and any line under it that read as the next row was a row. Rows 2 and 3 quote the first 80 characters of the command, and below about 165 columns that quote wraps onto lines that start in the first column with text the agent chose (measured at 80 columns). So a quote could draw a question and rows of its own (at 38 columns "No" on the card typed 2, "always allow"), a row out of turn (at 60 columns `❯3.No, cancel` became row 3 and the card's "No, cancel command" typed 3, "always allow, saved to settings"), or a question with one row, which hid the panel: no card at all (the security review of #879, findings 1 and 2). agy's own question and rows are always on the screen too, so text that imitates them shows up as a second question or as a row out of turn. The rows are read only when exactly one line under the panel's rule ends in `?` with a row 1 under it, every line under it that reads as a numbered row is the next row drawn as agy draws it (`> 3. ` in the panel's first column or `  3. ` two columns in, plain spaces only), one row is highlighted and the last row sits directly above the hint. Otherwise the card says the choices cannot be read for sure and has no rows, and a panel that is up always has a card.
    let questions: Vec<usize> = (panel_from..hint.saturating_sub(1))
        .filter(|&index| {
            window[index].ends_with('?')
                && parse_picker_row(&captured[index + 1]).is_some_and(|(_, number, _)| number == 1)
        })
        .collect();
    let first_question = *questions.first()?;
    // Which line the card takes as the question when more than one could be it: the one drawn as
    // agy draws its own, so the card still shows the real request above it.
    let drawn_as_agy = |&index: &usize| {
        indent(&captured[index]) == 0
            && matches!(
                row_line(&captured[index + 1], 0),
                RowLine::Row { number: 1, .. }
            )
    };
    let question = questions
        .iter()
        .copied()
        .filter(drawn_as_agy)
        .last()
        .or(questions.last().copied())?;
    let heading = window[question].trim().to_string();
    let panel_indent = indent(&captured[question]);
    let mut rows: Vec<SessionChatTerminalPickerRow> = Vec::new();
    let mut rows_clear = questions.len() == 1;
    let mut last_row_line = None;
    for (index, line) in captured.iter().enumerate().take(hint).skip(question + 1) {
        match row_line(line, panel_indent) {
            RowLine::Row {
                selected,
                number,
                label,
            } if number as usize == rows.len() + 1 => {
                rows.push(SessionChatTerminalPickerRow {
                    number,
                    label,
                    selected,
                });
                last_row_line = Some(index);
            }
            RowLine::Text if !rows.is_empty() => {
                let row = rows.last_mut()?;
                row.label.push(' ');
                row.label.push_str(line.trim_matches(' '));
            }
            _ => rows_clear = false,
        }
    }
    rows_clear = rows_clear
        && last_row_line == Some(hint - 1)
        && rows.iter().filter(|row| row.selected).count() == 1;
    // Everything under the first possible question that reads as a numbered row, however drawn:
    // what tells a permission panel from agy's other lists.
    let numbered: Vec<String> = captured[first_question + 1..hint]
        .iter()
        .filter_map(|line| parse_picker_row(line).map(|(_, _, label)| label))
        .collect();
    // agy's ask_question panel (`Question 1/n:` over its options and a trailing "Write-in..."
    // row) is answered by its own question card, even when its options read Yes and No.
    if !numbered.iter().any(|label| label.starts_with("Yes"))
        || !numbered.iter().any(|label| label.starts_with("No"))
        || parse_picker_row(&captured[hint - 1])
            .is_some_and(|(_, _, label)| label.starts_with("Write-in"))
    {
        return None;
    }
    // The request sits between the command panel's lead line (or a file panel's rule) and the
    // question; a file panel shows the path and its diff there.
    let head = head.filter(|_| panel_indent == 0);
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
    // CDXC:AgentScreenDetection 2026-11-30 WHY: The request's lines were kept with every kind of space made a plain one, so the card showed `rm a b` (two files) for `rm a<no-break space>b` (one file) and the chat's marker for such a character never saw it; and a pick compared the lines without their indent, so one long line whose wrapped rest reads `rm -rf x` and the two commands `echo …` and `rm -rf x` were the same request to it (the security review of #879, finding 5). The card's lines keep their characters as captured, and a pick compares them with their indent. The card still draws a wrapped rest and a new command line alike, as lines of their own: joining a wrapped rest onto the line above would have to guess whether agy broke the line at a space or cut a long word.
    let captured: Vec<String> = captured[start..question].to_vec();
    let lines: Vec<String> = captured
        .iter()
        .map(|line| line.trim_matches(' ').to_string())
        .collect();
    // CDXC:AgentScreenDetection 2026-11-29 WHY: agy does not always draw the whole request (measured, agy 1.5.20): a command of more than a few lines shows four and `⋯ (10 lines hidden)`, a command taller than the terminal ends its last shown line in `...`, and a diff ends in `… 12 more lines (f for full diff)`. The card showed those lines as if they were the request, so a person could allow shell lines neither the card nor the screen showed. Such a panel is answered in the terminal, where Ctrl+G or F opens the rest. A command of fewer than four lines that ends in `...` was typed that way (`go test ./...`): agy keeps four lines of a command it cuts.
    let part_hidden = lines.iter().any(|line| {
        line.starts_with(FOLD_MARK)
            || (line.starts_with(DIFF_CUT_LEAD) && line.contains(DIFF_CUT_WORDS))
    }) || (command_panel
        && lines.len() >= CUT_MIN_LINES
        && lines.last().is_some_and(|line| line.ends_with(CUT_MARK)));
    let too_long = lines.len() > REQUEST_MAX_LINES
        || lines
            .iter()
            .map(|line| line.chars().count() + 1)
            .sum::<usize>()
            > REQUEST_MAX_CHARS;
    let mut notes = Vec::new();
    if !rows_clear {
        notes.push(ROWS_UNCLEAR);
    }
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
    if too_long {
        notes.push(TOO_LONG);
    }
    // The screen does not show for sure what is asked: the card is answered in the terminal.
    let selected_index = if notes.is_empty() {
        rows.iter().position(|row| row.selected)?
    } else {
        rows.clear();
        0
    };
    Some(PanelRead {
        heading,
        rows,
        selected_index,
        notes,
        lines,
        captured,
    })
}
