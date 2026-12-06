//! A Markdown table's text as CSV, shared by the chat's table actions and the Files editor's, and
//! as lined-up text for chat apps (the chat's table menu).

/// The cells of one GFM table row, with the escaped pipes put back.
fn table_row_cells(line: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut characters = line.trim().trim_matches('|').chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' if characters.peek() == Some(&'|') => {
                characters.next();
                if let Some(cell) = cells.last_mut() {
                    cell.push('|');
                }
            }
            '|' => cells.push(String::new()),
            _ => {
                if let Some(cell) = cells.last_mut() {
                    cell.push(character);
                }
            }
        }
    }
    cells
        .into_iter()
        .map(|cell| cell.trim().to_owned())
        .collect()
}

/// A cell's words with the inline markers taken off, which is what a spreadsheet wants.
///
/// React reads the rendered cell instead (session-chat-table-clipboard.ts (deleted 2026-10-01)), because its chips know
/// their own source text; the native table renders the Markdown itself, so the source is read here.
fn table_cell_text(cell: &str) -> String {
    let mut text = cell.replace("**", "").replace('`', "");
    while let Some(open) = text.find("](") {
        let Some(label_start) = text[..open].rfind('[') else {
            break;
        };
        let Some(close) = text[open + 2..].find(')') else {
            break;
        };
        let label = text[label_start + 1..open].to_owned();
        text.replace_range(label_start..open + 2 + close + 1, &label);
    }
    text
}

/// GFM's delimiter row, the one line of a table that is punctuation rather than content.
fn is_table_delimiter_row(line: &str) -> bool {
    let body = line.trim();
    !body.is_empty()
        && body
            .chars()
            .all(|character| matches!(character, '|' | '-' | ':' | ' '))
        && body.contains('-')
}

/// React's `sessionChatTableToCsv`: the cells as they read, quoted only when they have to be.
pub(crate) fn table_csv(source: &str) -> String {
    source
        .lines()
        .filter(|line| line.contains('|') && !is_table_delimiter_row(line))
        .map(|line| {
            table_row_cells(line)
                .iter()
                .map(|cell| {
                    let value = table_cell_text(cell);
                    if value.contains(['"', '\n', ',']) {
                        format!("\"{}\"", value.replace('"', "\"\""))
                    } else {
                        value
                    }
                })
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The table's rows as their cells read (header first), without the delimiter row.
pub(crate) fn table_rows(source: &str) -> Vec<Vec<String>> {
    source
        .lines()
        .filter(|line| line.contains('|') && !is_table_delimiter_row(line))
        .map(|line| {
            table_row_cells(line)
                .iter()
                .map(|cell| table_cell_text(cell))
                .collect()
        })
        .collect()
}

/// Which columns the delimiter row aligns to the right (`--:`), by column.
pub(crate) fn table_right_aligned(source: &str) -> Vec<bool> {
    source
        .lines()
        .find(|line| line.contains('|') && is_table_delimiter_row(line))
        .map(|line| {
            table_row_cells(line)
                .iter()
                .map(|cell| cell.ends_with(':') && !cell.starts_with(':'))
                .collect()
        })
        .unwrap_or_default()
}

/// How many monospace columns `text` takes: two for a wide character (CJK, full-width forms,
/// most emoji), one for anything else.
fn monospace_width(text: &str) -> usize {
    text.chars()
        .map(|character| {
            let code = character as u32;
            let wide = matches!(code,
                0x1100..=0x115F
                    | 0x2E80..=0x303E
                    | 0x3041..=0x33FF
                    | 0x3400..=0x4DBF
                    | 0x4E00..=0x9FFF
                    | 0xA000..=0xA4CF
                    | 0xAC00..=0xD7A3
                    | 0xF900..=0xFAFF
                    | 0xFE30..=0xFE4F
                    | 0xFF00..=0xFF60
                    | 0xFFE0..=0xFFE6
                    | 0x1F300..=0x1FAFF
                    | 0x20000..=0x3FFFD);
            if wide { 2 } else { 1 }
        })
        .sum()
}

/// The table as lined-up plain text in a code block, which chat apps (Slack, Discord, Teams)
/// show in a monospace box, so its columns stay straight when pasted there.
///
/// CDXC:SessionChat 2026-12-03 DECISION:
/// User picked "Build now" for "Copy a table as a picture or for chat apps" (Q5380, 28 Nov proposal: "A small menu on tables with For chat apps and As picture"). For chat apps pastes "Lined-up columns in a code block" (options page Q5872, the user's pick): the header, a dashed rule, then one line per row, two spaces between columns, columns the delimiter row aligns right padded on the left.
pub(crate) fn table_chat_text(source: &str) -> String {
    let rows = table_rows(source);
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0usize; columns];
    for row in &rows {
        for (column, cell) in row.iter().enumerate() {
            widths[column] = widths[column].max(monospace_width(cell));
        }
    }
    let right = table_right_aligned(source);
    let line = |cells: &[String]| {
        let mut out = String::new();
        for (column, width) in widths.iter().enumerate() {
            let cell = cells.get(column).map(String::as_str).unwrap_or_default();
            let pad = " ".repeat(width.saturating_sub(monospace_width(cell)));
            if column > 0 {
                out.push_str("  ");
            }
            if right.get(column) == Some(&true) {
                out.push_str(&pad);
                out.push_str(cell);
            } else {
                out.push_str(cell);
                out.push_str(&pad);
            }
        }
        out.trim_end().to_owned()
    };
    let mut lines = Vec::new();
    if let Some((head, body)) = rows.split_first() {
        lines.push(line(head));
        lines.push(
            widths
                .iter()
                .map(|width| "-".repeat((*width).max(1)))
                .collect::<Vec<_>>()
                .join("  "),
        );
        lines.extend(body.iter().map(|row| line(row)));
    }
    format!("```\n{}\n```", lines.join("\n"))
}
