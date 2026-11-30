//! Whether a shell command is a safe step for Autopilot's Safe steps: every command in it must be
//! one, read the way a shell reads it.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The allow list tested only how a command starts, so `ls && curl … | sh` passed as a listing on Safe steps. A plain text split then refused ordinary commands (a quoted `a|b` pattern, a commit message with a `;`, Claude Code's `git commit -m "$(cat <<'EOF' … EOF)"`) and missed `find build "-delete"`. So the command is split into its commands and words with quotes in mind, and each command and word is judged after its quotes are removed.

/// One piece of a command line: a word with its quotes removed, or a mark between commands.
#[derive(Debug, PartialEq)]
enum Piece {
    Word(String),
    Next,
}

/// Stands for Claude Code's quoted commit message (`"$(cat <<'EOF' … EOF)"`) in the words.
const COMMIT_MESSAGE: &str = "\u{0}commit-message\u{0}";

/// `find` actions that delete, write files or run another command. `--pre` (rg runs it on each
/// file) and `--output` (git writes a file) are refused on every command.
const FIND_ACTIONS: [&str; 9] = [
    "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls",
];

/// A shell command is a safe step only when each command in it is: every part a `&&`, `||`, `;`,
/// `|`, `&` or a new line joins starts with a safe word, and nothing in it runs another command or
/// reads or writes a file by redirection (`$(…)`, backticks, `<(…)`, `>`, `<`, a `find` action,
/// `--pre`, `--output`),
/// apart from sending output to the other stream or to nowhere (`2>&1`, `>/dev/null`) and the
/// commit message Claude Code writes as `git commit -m "$(cat <<'EOF' … EOF)"`.
pub(super) fn every_part_safe(command: &str, safe_commands: &[&str]) -> bool {
    let Some(pieces) = pieces(command) else {
        return false;
    };
    pieces
        .split(|piece| *piece == Piece::Next)
        .all(|part| part_safe(part, safe_commands))
}

fn part_safe(part: &[Piece], safe_commands: &[&str]) -> bool {
    let words: Vec<&str> = part
        .iter()
        .filter_map(|piece| match piece {
            Piece::Word(word) => Some(word.as_str()),
            Piece::Next => None,
        })
        .collect();
    if words.is_empty()
        || words.iter().any(|word| {
            FIND_ACTIONS.contains(word) || word.starts_with("--pre") || word.starts_with("--output")
        })
    {
        return false;
    }
    let text = words.join(" ");
    if words.iter().any(|word| word.contains(COMMIT_MESSAGE)) && !text.starts_with("git commit ") {
        return false;
    }
    safe_commands.iter().any(|safe| text.starts_with(safe))
}

/// Claude Code's commit message at `chars[at]`: `"$(cat <<'EOF'` (the delimiter any word, quoted
/// with `'` or `"`, so nothing in the message is run), the message, a line holding the delimiter
/// alone, then `)"`. Returns the index just past it.
fn commit_message_end(chars: &[char], at: usize) -> Option<usize> {
    const OPEN: &str = "\"$(cat <<";
    let rest: String = chars[at..].iter().collect();
    let after = rest.strip_prefix(OPEN)?;
    let quote = after.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let delimiter_end = after[1..].find(quote)?;
    let delimiter = &after[1..1 + delimiter_end];
    if delimiter.is_empty()
        || !delimiter
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let body = after[1 + delimiter_end + 1..].strip_prefix('\n')?;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        offset += line.len();
        // A shell ends the message only at a line that is exactly the delimiter.
        if line.trim_end_matches('\n') == delimiter {
            let tail = &body[offset..];
            let close = tail.trim_start_matches([' ', '\t', '\n']);
            let after_close = close.strip_prefix(")\"")?;
            let used = rest.len() - after_close.len();
            return Some(at + rest[..used].chars().count());
        }
    }
    None
}

/// The command's words and the marks between its commands, read as a POSIX shell reads them:
/// quotes and backslashes removed, a backslash before a new line joining the lines. `None` when
/// something in it runs another command or redirects other than the harmless ways, or a quote is
/// left open.
fn pieces(command: &str) -> Option<Vec<Piece>> {
    let chars: Vec<char> = command.chars().collect();
    let mut pieces = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut i = 0;
    let end_word = |pieces: &mut Vec<Piece>, word: &mut String, in_word: &mut bool| {
        if *in_word {
            pieces.push(Piece::Word(std::mem::take(word)));
            *in_word = false;
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' => end_word(&mut pieces, &mut word, &mut in_word),
            '\\' => match chars.get(i + 1) {
                Some('\n') => i += 1,
                Some(next) => {
                    word.push(*next);
                    in_word = true;
                    i += 1;
                }
                None => return None,
            },
            '\'' => {
                let close = chars[i + 1..].iter().position(|c| *c == '\'')?;
                word.extend(&chars[i + 1..i + 1 + close]);
                in_word = true;
                i += close + 1;
            }
            '"' if commit_message_end(&chars, i).is_some() => {
                word.push_str(COMMIT_MESSAGE);
                in_word = true;
                i = commit_message_end(&chars, i)? - 1;
            }
            '"' => {
                i += 1;
                loop {
                    match *chars.get(i)? {
                        '"' => break,
                        '`' => return None,
                        '$' if chars.get(i + 1) == Some(&'(') => return None,
                        '\\' if matches!(chars.get(i + 1), Some('"' | '\\' | '$' | '`' | '\n')) => {
                            if chars[i + 1] != '\n' {
                                word.push(chars[i + 1]);
                            }
                            i += 1;
                        }
                        other => word.push(other),
                    }
                    i += 1;
                }
                in_word = true;
            }
            '`' => return None,
            '$' if chars.get(i + 1) == Some(&'(') => return None,
            ';' | '\n' => {
                end_word(&mut pieces, &mut word, &mut in_word);
                pieces.push(Piece::Next);
            }
            '|' | '&' if chars.get(i + 1) != Some(&'>') => {
                end_word(&mut pieces, &mut word, &mut in_word);
                if chars.get(i + 1) == Some(&c) {
                    i += 1;
                }
                pieces.push(Piece::Next);
            }
            '>' | '<' | '&' => {
                // A file descriptor written right before the redirect (`2>`) belongs to it.
                let fd = if in_word && word.chars().all(|c| c.is_ascii_digit()) {
                    in_word = false;
                    std::mem::take(&mut word)
                } else {
                    end_word(&mut pieces, &mut word, &mut in_word);
                    String::new()
                };
                let mut op = String::from(c);
                while let Some(next) = chars.get(i + 1).filter(|n| matches!(n, '>' | '<' | '&')) {
                    op.push(*next);
                    i += 1;
                }
                if chars.get(i + 1) == Some(&'(') {
                    return None;
                }
                // The redirect's target, read as one plain word.
                let mut j = i + 1;
                while chars.get(j).is_some_and(|c| *c == ' ' || *c == '\t') {
                    j += 1;
                }
                let start = j;
                while chars
                    .get(j)
                    .is_some_and(|c| !matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&' | '<' | '>'))
                {
                    j += 1;
                }
                let target: String = chars[start..j].iter().collect();
                if !harmless_redirect(&fd, &op, &target) {
                    return None;
                }
                i = j - 1;
            }
            '\r' => return None,
            other => {
                word.push(other);
                in_word = true;
            }
        }
        i += 1;
    }
    end_word(&mut pieces, &mut word, &mut in_word);
    Some(pieces)
}

/// Output sent to the other stream or to nowhere: `2>&1`, `1>&2`, `>&2`, `>/dev/null`,
/// `2>/dev/null`, `&>/dev/null`.
fn harmless_redirect(fd: &str, op: &str, target: &str) -> bool {
    match (fd, op, target) {
        ("" | "1" | "2", ">&", "1" | "2") => true,
        ("" | "1" | "2", ">", "/dev/null") => true,
        ("", "&>", "/dev/null") => true,
        _ => false,
    }
}
