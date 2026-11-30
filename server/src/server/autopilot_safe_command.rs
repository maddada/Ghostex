//! Whether a shell command is a safe step for Autopilot's Safe steps: every command in it must be
//! one, read the way a shell reads it.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The allow list tested only how a command starts, so `ls && curl … | sh` passed as a listing on Safe steps. A plain text split then refused ordinary commands (a quoted `a|b` pattern, a commit message with a `;`, Claude Code's `git commit -m "$(cat <<'EOF' … EOF)"`) and missed `find build "-delete"`. So the command is split into its commands and words with quotes in mind, each command's first words must be an allow-list entry word for word, and each word is judged after its quotes are removed. What this reader cannot follow the way a shell does (`$'…'`, an unquoted `(`, a comment holding quotes or separators, a word the shell expands where it could turn into a `find` action, `--pre` or `--output`) waits for the user.

/// One word of a command, its quotes removed.
#[derive(Debug, PartialEq)]
struct Word {
    text: String,
    /// The shell may turn it into an option or into more words before the command sees it: an
    /// unquoted `$…`, or a `$…`, `{…}`, `*`, `?`, `[…]` at its start or in a word starting with `-`.
    expands: bool,
}

/// One piece of a command line: a word, or a mark between commands.
#[derive(Debug, PartialEq)]
enum Piece {
    Word(Word),
    Next,
}

/// Stands for Claude Code's quoted commit message (`"$(cat <<'EOF' … EOF)"`) in the words.
const COMMIT_MESSAGE: &str = "\u{0}commit-message\u{0}";

/// `find` actions that delete, write files or run another command.
const FIND_ACTIONS: [&str; 9] = [
    "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf", "-fls",
];

/// A shell command is a safe step only when each command in it is: every part a `&&`, `||`, `;`,
/// `|`, `&` or a new line joins begins with the words of an allow-list entry, and nothing in it
/// runs another command or reads or writes a file by redirection (`$(…)`, backticks, `<(…)`, `>`,
/// `<`, a `find` action, `rg --pre` or `--hostname-bin`, `git … --output`), apart from sending output to the other
/// stream or to nowhere (`2>&1`, `>/dev/null`) and the commit message Claude Code writes as
/// `git commit -m "$(cat <<'EOF' … EOF)"`. Empty parts (a trailing `;`, a blank or comment line)
/// run nothing.
pub(super) fn every_part_safe(command: &str, safe_commands: &[&str]) -> bool {
    let Some(pieces) = pieces(command) else {
        return false;
    };
    let mut parts = pieces
        .split(|piece| *piece == Piece::Next)
        .filter(|part| !part.is_empty())
        .peekable();
    parts.peek().is_some() && parts.all(|part| part_safe(part, safe_commands))
}

fn part_safe(part: &[Piece], safe_commands: &[&str]) -> bool {
    let words: Vec<&Word> = part
        .iter()
        .filter_map(|piece| match piece {
            Piece::Word(word) => Some(word),
            Piece::Next => None,
        })
        .collect();
    let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    // `ls=1 curl …` sets a variable named like a safe command and runs the next word.
    if texts.is_empty() || texts[0].contains('=') {
        return false;
    }
    let listed = safe_commands.iter().any(|safe| {
        let safe_words: Vec<&str> = safe.split_whitespace().collect();
        texts.len() >= safe_words.len() && texts[..safe_words.len()] == safe_words[..]
    });
    if !listed || texts.iter().any(|text| FIND_ACTIONS.contains(text)) {
        return false;
    }
    if texts.iter().any(|text| text.contains(COMMIT_MESSAGE))
        && texts.get(..2) != Some(&["git", "commit"][..])
    {
        return false;
    }
    let expands = words.iter().any(|word| word.expands);
    match texts[0] {
        "find" => !expands,
        // rg runs the `--pre` program on each file it searches, and the `--hostname-bin` one for
        // its links.
        "rg" => {
            !expands
                && !texts.iter().any(|text| {
                    let name = text.split('=').next().unwrap_or_default();
                    matches!(name, "--pre" | "--hostname-bin")
                })
        }
        // git writes its output to the `--output` file; git also takes the option shortened.
        "git" => {
            !expands
                && !texts.iter().any(|text| {
                    let name = text.split('=').next().unwrap_or_default();
                    name.len() >= 4 && "--output".starts_with(name)
                })
        }
        _ => true,
    }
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

/// The word being read.
#[derive(Default)]
struct Reading {
    pieces: Vec<Piece>,
    text: String,
    expands: bool,
    started: bool,
}

impl Reading {
    fn push(&mut self, c: char) {
        self.text.push(c);
        self.started = true;
    }

    /// An expansion `c` in the word. The word counts as one the shell changes when what it turns
    /// into could start with `-` (nothing written before it, or the word starts with `-`) or,
    /// `anywhere`, wherever it is.
    fn push_expansion(&mut self, c: char, anywhere: bool) {
        if anywhere || self.text.is_empty() || self.text.starts_with('-') {
            self.expands = true;
        }
        self.text.push(c);
        self.started = true;
    }

    fn end_word(&mut self) {
        if self.started {
            self.pieces.push(Piece::Word(Word {
                text: std::mem::take(&mut self.text),
                expands: std::mem::take(&mut self.expands),
            }));
            self.started = false;
        }
    }

    fn next_command(&mut self) {
        self.end_word();
        self.pieces.push(Piece::Next);
    }
}

/// The command's words and the marks between its commands, read as a POSIX shell reads them:
/// quotes and backslashes removed, a backslash before a new line joining the lines, comments
/// dropped. `None` when something in it runs another command, redirects other than the harmless
/// ways, or is read differently by some shells, or a quote is left open.
fn pieces(command: &str) -> Option<Vec<Piece>> {
    let chars: Vec<char> = command.chars().collect();
    let mut read = Reading::default();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' => read.end_word(),
            '\\' => match chars.get(i + 1) {
                Some('\n') => i += 1,
                Some(next) => {
                    read.push(*next);
                    i += 1;
                }
                None => return None,
            },
            '\'' => {
                let close = chars[i + 1..].iter().position(|c| *c == '\'')?;
                read.text.extend(&chars[i + 1..i + 1 + close]);
                read.started = true;
                i += close + 1;
            }
            '"' if commit_message_end(&chars, i).is_some() => {
                read.text.push_str(COMMIT_MESSAGE);
                read.started = true;
                i = commit_message_end(&chars, i)? - 1;
            }
            '"' => {
                i += 1;
                loop {
                    match *chars.get(i)? {
                        '"' => break,
                        '`' => return None,
                        '$' if chars.get(i + 1) == Some(&'(') => return None,
                        // zsh runs what `${(e)…}` holds.
                        '$' if chars.get(i + 1) == Some(&'{') && chars.get(i + 2) == Some(&'(') => {
                            return None
                        }
                        // Quoted, it stays one word: it can only turn into an option first.
                        '$' => read.push_expansion('$', false),
                        '\\' if matches!(chars.get(i + 1), Some('"' | '\\' | '$' | '`' | '\n')) => {
                            if chars[i + 1] != '\n' {
                                read.text.push(chars[i + 1]);
                            }
                            i += 1;
                        }
                        other => read.text.push(other),
                    }
                    i += 1;
                }
                read.started = true;
            }
            // A comment runs to the end of its line. One holding quotes, a backslash, an
            // expansion or a separator waits: a shell reading it as words would run what is in it.
            '#' if !read.started => {
                let end = chars[i..]
                    .iter()
                    .position(|c| *c == '\n')
                    .map_or(chars.len(), |n| i + n);
                if chars[i..end].iter().any(|c| {
                    matches!(
                        c,
                        '\'' | '"'
                            | '\\'
                            | '`'
                            | '$'
                            | ';'
                            | '|'
                            | '&'
                            | '('
                            | ')'
                            | '<'
                            | '>'
                            | '\r'
                    )
                }) {
                    return None;
                }
                i = end;
                continue;
            }
            '`' | '(' | ')' | '\r' => return None,
            // `$(…)` runs a command; `$'…'` and `$"…"` are quotes with rules of their own.
            '$' if matches!(chars.get(i + 1), Some('(' | '\'' | '"')) => return None,
            // Unquoted, `$x` can also split into more words; `{…}` and a pattern only make words
            // that start the way this one does.
            '$' => read.push_expansion(c, true),
            '{' | '*' | '?' | '[' => read.push_expansion(c, false),
            ';' | '\n' => read.next_command(),
            '|' | '&' if c == '|' || chars.get(i + 1) != Some(&'>') => {
                read.next_command();
                if chars.get(i + 1) == Some(&c) {
                    i += 1;
                }
            }
            '>' | '<' | '&' => {
                // A file descriptor written right before the redirect (`2>`) belongs to it.
                let fd = if read.started
                    && !read.expands
                    && read.text.chars().all(|c| c.is_ascii_digit())
                {
                    read.started = false;
                    std::mem::take(&mut read.text)
                } else {
                    read.end_word();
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
            other => read.push(other),
        }
        i += 1;
    }
    read.end_word();
    Some(read.pieces)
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
