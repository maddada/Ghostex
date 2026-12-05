//! Which of the person's own Claude ask rules a shell command matches, read part by part.
//!
//! CDXC:NativeApprovals 2026-12-05 DECISION:
//! Issue #1187 (Windows, Native Claude chat at Full permissions): since 12.6.0 almost every longer command stopped for a card saying one of their Claude ask rules "may match a part of this command", without naming the rule or the part. The user chose to "check each part of the command against the person's own ask rules, ask only when one really matches, and name that rule (and the part) on the card", keeping the removal checks (acp/claude_removal.rs) as they are. Supersedes the 2026-11-30 card on every bare compound command whenever a shell ask rule was in force.
//! WHY it errs towards asking: Ghostex approves at Full permissions what Claude's bypass mode would run, and bypass mode asks when an ask rule matches any part of a compound command, so a part this file misses is a command the person wanted to be asked about. Every reading is therefore wider than Claude's own (lower case, a rule's prefix without a word boundary, the command with and without its quotes, its leading `NAME=value`, its folder and `.exe`, and every command after a wrapper such as `sudo`, `timeout` or `xargs`), and a part it cannot read (a program taken from a variable, `eval`, a shell fed a script it cannot see, a quote that is not closed) is asked about, with the reason on the card.
//! SEE-ALSO: server/src/acp/claude_flagged.rs (`decide`, where the result is used), server/src/acp/driver_claude.rs (`refresh_claude_ask_rules`, which reads the rules).

use super::claude_removal::is_assignment;

/// How deep `$(…)` inside `sh -c "…"` inside `$(…)` is followed.
const MAX_DEPTH: usize = 6;

/// The longest command part a card names.
const PART_MAX_CHARS: usize = 120;

/// Words in front of a command that do not change which command runs.
const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "!", "{", "}", "time",
    "esac",
];

/// Commands that run the command after them.
const WRAPPERS: &[&str] = &[
    "sudo",
    "doas",
    "env",
    "command",
    "builtin",
    "exec",
    "nohup",
    "nice",
    "ionice",
    "timeout",
    "gtimeout",
    "stdbuf",
    "xargs",
    "watch",
    "caffeinate",
    "unbuffer",
    "chronic",
    "setsid",
    "flock",
    "winpty",
    "strace",
    "ltrace",
    "busybox",
];

const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "ash", "fish"];

/// Why a part could not be read; each finishes "… could not tell whether your Claude ask rules
/// match "<part>": <why>."
const WHY_VARIABLE_PROGRAM: &str = "its program comes from a variable or another command";
const WHY_EVAL: &str = "it runs text through eval";
const WHY_SHELL_TEXT: &str = "a shell runs text that comes from a variable or another command";
const WHY_SHELL_STDIN: &str = "it feeds commands to a shell";
const WHY_CASE: &str = "it has a case statement";
const WHY_UNCLOSED: &str = "a quote or bracket in it is not closed";
const WHY_BRACKETS: &str = "its brackets do not pair up";
const WHY_TOO_DEEP: &str = "it nests commands too deeply";
const WHY_HIDDEN_COMMAND: &str = "it runs a command inside a variable";

/// What the person's shell ask rules make of one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AskRuleCheck {
    /// No part of the command matches one of the rules.
    NoMatch,
    /// `rule`, as written in the settings, matches `part`.
    Matches { rule: String, part: String },
    /// Ghostex could not read `part` well enough to tell, because `why`.
    Unsure { part: String, why: &'static str },
}

/// The rules of `permissions.ask` that are for shell commands (`Bash`, `Bash(…)`).
pub(super) fn shell_rules<'a>(rules: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    rules
        .into_iter()
        .map(str::trim)
        .filter(|rule| parse_rule(rule).is_some())
        .map(str::to_string)
        .collect()
}

/// Reads `command` part by part and checks each part against `rules` (`Bash(git push:*)`,
/// `Bash(npm run *)`, `Bash(make)`, `Bash`). A match wins over a part that could not be read.
pub(super) fn check(command: &str, rules: &[String]) -> AskRuleCheck {
    let patterns: Vec<(&str, Pattern)> = rules
        .iter()
        .filter_map(|rule| parse_rule(rule.trim()).map(|pattern| (rule.trim(), pattern)))
        .collect();
    if patterns.is_empty() {
        return AskRuleCheck::NoMatch;
    }
    let mut found = Found::default();
    collect(command, 0, &mut found);
    let whole = fold(command);
    found.checks.push(Check {
        display: cut(&whole),
        candidates: vec![whole.to_lowercase()],
    });
    for check in &found.checks {
        for (rule, pattern) in &patterns {
            if check.candidates.iter().any(|text| pattern.matches(text)) {
                return AskRuleCheck::Matches {
                    rule: (*rule).to_string(),
                    part: check.display.clone(),
                };
            }
        }
    }
    match found.unsure {
        Some((part, why)) => AskRuleCheck::Unsure { part, why },
        None => AskRuleCheck::NoMatch,
    }
}

/// What a rule's text inside `Bash(…)` asks about, in lower case.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pattern {
    /// `Bash`, `Bash()`, `Bash(*)`: every command.
    Any,
    /// `Bash(git push:*)`: a command that starts with the text.
    Prefix(String),
    /// `Bash(npm run *)`: `*` stands for any text.
    Glob(String),
    /// `Bash(make)`: exactly this command.
    Exact(String),
}

fn parse_rule(rule: &str) -> Option<Pattern> {
    let head = rule.get(..4)?;
    if !head.eq_ignore_ascii_case("bash") {
        return None;
    }
    let rest = rule[4..].trim();
    if rest.is_empty() {
        return Some(Pattern::Any);
    }
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    let inner = fold(&inner.replace("\\(", "(").replace("\\)", ")")).to_lowercase();
    Some(if inner.is_empty() || inner == "*" {
        Pattern::Any
    } else if let Some(prefix) = inner.strip_suffix(":*") {
        Pattern::Prefix(prefix.trim_end().to_string())
    } else if inner.contains('*') {
        Pattern::Glob(inner)
    } else {
        Pattern::Exact(inner)
    })
}

impl Pattern {
    /// `text` is one reading of a part, whitespace folded and in lower case.
    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Prefix(prefix) => text.starts_with(prefix.as_str()),
            Self::Exact(exact) => text == exact,
            // `Bash(ls *)` also asks about a bare `ls`.
            Self::Glob(glob) => {
                glob_matches(glob, text)
                    || glob
                        .strip_suffix(" *")
                        .is_some_and(|head| glob_matches(head, text))
            }
        }
    }
}

/// `*` stands for any text, everything else for itself.
fn glob_matches(glob: &str, text: &str) -> bool {
    let glob: Vec<char> = glob.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut g, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if g < glob.len() && glob[g] == '*' {
            star = Some((g, t));
            g += 1;
        } else if g < glob.len() && glob[g] == text[t] {
            g += 1;
            t += 1;
        } else if let Some((star_g, star_t)) = star {
            g = star_g + 1;
            t = star_t + 1;
            star = Some((star_g, star_t + 1));
        } else {
            return false;
        }
    }
    glob[g..].iter().all(|&ch| ch == '*')
}

fn fold(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str) -> String {
    if text.chars().count() <= PART_MAX_CHARS {
        return text.to_string();
    }
    let kept: String = text.chars().take(PART_MAX_CHARS).collect();
    format!("{} …", kept.trim_end())
}

/// One part of a command and the readings of it a rule is checked against.
struct Check {
    display: String,
    candidates: Vec<String>,
}

#[derive(Default)]
struct Found {
    checks: Vec<Check>,
    /// The first part that could not be read.
    unsure: Option<(String, &'static str)>,
}

impl Found {
    fn unsure(&mut self, part: &str, why: &'static str) {
        if self.unsure.is_none() {
            self.unsure = Some((cut(&fold(part)), why));
        }
    }
}

/// One word of a part: its text with quotes removed, whether it expands something (`$x`,
/// `$(…)`, a backtick), and the part's own text from this word on.
#[derive(Clone, Debug, Default)]
struct Word {
    text: String,
    expands: bool,
    tail: String,
}

/// The part being read.
#[derive(Default)]
struct Cursor {
    words: Vec<(String, bool, usize)>,
    word: String,
    word_start: usize,
    in_word: bool,
    expands: bool,
    /// The next word is where a redirection goes, not part of the command.
    skip_next: bool,
}

impl Cursor {
    fn touch(&mut self, at: usize) {
        if !self.in_word {
            self.in_word = true;
            self.word_start = at;
        }
    }

    fn push(&mut self, at: usize, ch: char) {
        self.touch(at);
        self.word.push(ch);
    }

    fn end_word(&mut self) {
        if self.in_word {
            let word = std::mem::take(&mut self.word);
            if self.skip_next {
                self.skip_next = false;
            } else {
                self.words.push((word, self.expands, self.word_start));
            }
        }
        self.in_word = false;
        self.expands = false;
    }

    fn is_empty(&self) -> bool {
        self.words.is_empty() && !self.in_word
    }

    fn finish(mut self, chars: &[char], end: usize, depth: usize, found: &mut Found) {
        self.end_word();
        if self.words.is_empty() {
            return;
        }
        let words: Vec<Word> = self
            .words
            .into_iter()
            .map(|(text, expands, start)| Word {
                text,
                expands,
                tail: chars[start.min(end)..end].iter().collect(),
            })
            .collect();
        analyze(&words, depth, found);
    }
}

/// Reads `script` and checks every command in it.
fn collect(script: &str, depth: usize, found: &mut Found) {
    if depth > MAX_DEPTH {
        found.unsure(script, WHY_TOO_DEEP);
        return;
    }
    let chars: Vec<char> = script.chars().collect();
    if read_list(&chars, depth, found).is_none() {
        found.unsure(script, WHY_UNCLOSED);
    }
}

/// The index of the `)` that closes a `(` whose body starts at `at`.
fn find_close(chars: &[char], mut at: usize) -> Option<usize> {
    let mut depth = 1;
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 1,
            '\'' => at = find_char(chars, at + 1, '\'')?,
            '"' | '`' => at = find_unescaped(chars, at + 1, chars[at])?,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

fn find_char(chars: &[char], from: usize, wanted: char) -> Option<usize> {
    (from..chars.len()).find(|&at| chars[at] == wanted)
}

fn find_unescaped(chars: &[char], mut at: usize, wanted: char) -> Option<usize> {
    while at < chars.len() {
        if chars[at] == '\\' {
            at += 2;
            continue;
        }
        if chars[at] == wanted {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Skips the bodies of the here-documents started on the line that just ended.
fn skip_heredocs(chars: &[char], mut at: usize, pending: &mut Vec<(String, bool)>) -> usize {
    for (delimiter, strip_tabs) in pending.drain(..) {
        loop {
            if at >= chars.len() {
                return chars.len();
            }
            let line_end = find_char(chars, at, '\n').unwrap_or(chars.len());
            let line: String = chars[at..line_end].iter().collect();
            at = (line_end + 1).min(chars.len());
            let line = line.trim_end_matches('\r');
            let line = if strip_tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if line == delimiter {
                break;
            }
        }
    }
    at
}

/// Reads a list of commands. `None` when a quote or bracket is not closed; the parts before it
/// are checked.
fn read_list(chars: &[char], depth: usize, found: &mut Found) -> Option<()> {
    let len = chars.len();
    let mut at = 0;
    let mut cur = Cursor::default();
    let mut heredocs: Vec<(String, bool)> = Vec::new();
    while at < len {
        let ch = chars[at];
        match ch {
            ' ' | '\t' | '\r' => {
                cur.end_word();
                at += 1;
            }
            '\n' => {
                std::mem::take(&mut cur).finish(chars, at, depth, found);
                at = skip_heredocs(chars, at + 1, &mut heredocs);
                cur = Cursor::default();
            }
            '&' if chars.get(at + 1) == Some(&'>') => {
                cur.end_word();
                at = redirect(chars, at + 1, &mut cur, &mut heredocs, depth, found)?;
            }
            ';' | '&' | '|' => {
                std::mem::take(&mut cur).finish(chars, at, depth, found);
                at += 1;
                while at < len && matches!(chars[at], ';' | '&' | '|') {
                    at += 1;
                }
                cur = Cursor::default();
            }
            '<' | '>' => {
                // `2>`: the number is the stream, not a word of the command.
                if cur.in_word && !cur.expands && cur.word.chars().all(|c| c.is_ascii_digit()) {
                    cur.word.clear();
                    cur.in_word = false;
                } else {
                    cur.end_word();
                }
                at = redirect(chars, at, &mut cur, &mut heredocs, depth, found)?;
            }
            '(' if cur.is_empty() => {
                // A subshell: its commands are parts of their own.
                let close = find_close(chars, at + 1)?;
                let body: String = chars[at + 1..close].iter().collect();
                collect(&body, depth + 1, found);
                at = close + 1;
            }
            '(' => {
                // `name=(a b)` or `f()`: stays inside the word.
                let close = find_close(chars, at + 1)?;
                for (offset, &inner) in chars[at..=close].iter().enumerate() {
                    cur.push(at + offset, inner);
                }
                at = close + 1;
            }
            ')' => {
                let text: String = chars.iter().collect();
                found.unsure(&text, WHY_BRACKETS);
                at += 1;
            }
            '\'' => {
                cur.touch(at);
                let close = find_char(chars, at + 1, '\'')?;
                cur.word.extend(&chars[at + 1..close]);
                at = close + 1;
            }
            '"' => {
                cur.touch(at);
                at += 1;
                loop {
                    match chars.get(at) {
                        None => return None,
                        Some('"') => {
                            at += 1;
                            break;
                        }
                        Some('\\') => {
                            match chars.get(at + 1) {
                                Some('\n') => {}
                                Some(&next @ ('"' | '\\' | '$' | '`')) => cur.word.push(next),
                                Some(&next) => {
                                    cur.word.push('\\');
                                    cur.word.push(next);
                                }
                                None => return None,
                            }
                            at += 2;
                        }
                        Some('$') => at = dollar(chars, at, &mut cur, depth, found)?,
                        Some('`') => at = backtick(chars, at, &mut cur, depth, found)?,
                        Some(&inner) => {
                            cur.word.push(inner);
                            at += 1;
                        }
                    }
                }
            }
            '`' => at = backtick(chars, at, &mut cur, depth, found)?,
            '$' => at = dollar(chars, at, &mut cur, depth, found)?,
            '\\' => {
                match chars.get(at + 1) {
                    Some('\n') => {}
                    Some(&next) => cur.push(at, next),
                    None => {}
                }
                at += 2;
            }
            '#' if !cur.in_word => {
                at = find_char(chars, at, '\n').unwrap_or(len);
            }
            _ => {
                cur.push(at, ch);
                at += 1;
            }
        }
    }
    cur.finish(chars, len, depth, found);
    Some(())
}

/// Reads a redirection starting at the `<` or `>` at `at`; returns where reading goes on.
fn redirect(
    chars: &[char],
    mut at: usize,
    cur: &mut Cursor,
    heredocs: &mut Vec<(String, bool)>,
    depth: usize,
    found: &mut Found,
) -> Option<usize> {
    // `<(…)` and `>(…)` run commands of their own.
    if chars.get(at + 1) == Some(&'(') {
        let close = find_close(chars, at + 2)?;
        let body: String = chars[at + 2..close].iter().collect();
        collect(&body, depth + 1, found);
        cur.touch(at);
        cur.word.push_str("<(…)");
        cur.expands = true;
        return Some(close + 1);
    }
    if chars[at] == '<' && chars.get(at + 1) == Some(&'<') {
        if chars.get(at + 2) == Some(&'<') {
            cur.skip_next = true;
            return Some(at + 3);
        }
        at += 2;
        let strip_tabs = chars.get(at) == Some(&'-');
        if strip_tabs {
            at += 1;
        }
        while at < chars.len() && matches!(chars[at], ' ' | '\t') {
            at += 1;
        }
        let mut delimiter = String::new();
        while at < chars.len()
            && !chars[at].is_whitespace()
            && !matches!(chars[at], ';' | '&' | '|' | '<' | '>' | '(' | ')')
        {
            if !matches!(chars[at], '\'' | '"' | '\\') {
                delimiter.push(chars[at]);
            }
            at += 1;
        }
        heredocs.push((delimiter, strip_tabs));
        return Some(at);
    }
    at += 1;
    let mut duplicates = false;
    while at < chars.len() && matches!(chars[at], '>' | '|' | '&') {
        duplicates |= chars[at] == '&';
        at += 1;
    }
    if duplicates
        && chars
            .get(at)
            .is_some_and(|&next| next.is_ascii_digit() || next == '-')
    {
        while at < chars.len() && (chars[at].is_ascii_digit() || chars[at] == '-') {
            at += 1;
        }
    } else {
        cur.skip_next = true;
    }
    Some(at)
}

/// Reads a `$` expansion at `at` into the current word; returns where reading goes on.
fn dollar(
    chars: &[char],
    at: usize,
    cur: &mut Cursor,
    depth: usize,
    found: &mut Found,
) -> Option<usize> {
    cur.touch(at);
    match chars.get(at + 1) {
        // `$((1 + 2))` is arithmetic, `$( (cd x) )` a command.
        Some('(') if chars.get(at + 2) == Some(&'(') => {
            let inner = find_close(chars, at + 3)?;
            cur.expands = true;
            if chars.get(inner + 1) == Some(&')') {
                cur.word.push_str("$((…))");
                return Some(inner + 2);
            }
            let close = find_close(chars, at + 2)?;
            let body: String = chars[at + 2..close].iter().collect();
            collect(&body, depth + 1, found);
            cur.word.push_str("$(…)");
            Some(close + 1)
        }
        Some('(') => {
            let close = find_close(chars, at + 2)?;
            let body: String = chars[at + 2..close].iter().collect();
            collect(&body, depth + 1, found);
            cur.expands = true;
            cur.word.push_str("$(…)");
            Some(close + 1)
        }
        Some('{') => {
            let close = find_char(chars, at + 2, '}')?;
            let body: String = chars[at + 2..close].iter().collect();
            if body.contains("$(") || body.contains('`') {
                let text: String = chars.iter().collect();
                found.unsure(&text, WHY_HIDDEN_COMMAND);
            }
            cur.expands = true;
            cur.word.extend(&chars[at..=close]);
            Some(close + 1)
        }
        // `$'…'` is a quoted string with escapes.
        Some('\'') => {
            let close = find_unescaped(chars, at + 2, '\'')?;
            cur.word.extend(&chars[at + 2..close]);
            Some(close + 1)
        }
        Some(&next) if next.is_ascii_alphanumeric() || "_@*#?$!-".contains(next) => {
            cur.expands = true;
            cur.word.push('$');
            let mut end = at + 1;
            if next.is_ascii_alphabetic() || next == '_' {
                while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_')
                {
                    cur.word.push(chars[end]);
                    end += 1;
                }
            } else {
                cur.word.push(next);
                end += 1;
            }
            Some(end)
        }
        _ => {
            cur.word.push('$');
            Some(at + 1)
        }
    }
}

/// Reads a backtick command at `at`; returns where reading goes on.
fn backtick(
    chars: &[char],
    at: usize,
    cur: &mut Cursor,
    depth: usize,
    found: &mut Found,
) -> Option<usize> {
    let close = find_unescaped(chars, at + 1, '`')?;
    let body: String = chars[at + 1..close]
        .iter()
        .collect::<String>()
        .replace("\\`", "`");
    collect(&body, depth + 1, found);
    cur.touch(at);
    cur.expands = true;
    cur.word.push_str("`…`");
    Some(close + 1)
}

/// The program a word names: lower case, without its folder or `.exe`.
fn program_name(word: &str) -> String {
    let name = word
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .to_lowercase();
    name.strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(name)
}

fn join(words: &[Word]) -> String {
    fold(
        &words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// The readings of the command that starts at `words[0]`.
fn readings(words: &[Word]) -> Vec<String> {
    let Some(first) = words.first() else {
        return Vec::new();
    };
    let mut out = vec![fold(&first.tail).to_lowercase(), join(words).to_lowercase()];
    let name = program_name(&first.text);
    if name != first.text.to_lowercase() {
        out.push(
            format!("{name} {}", join(&words[1..]))
                .trim_end()
                .to_lowercase(),
        );
    }
    out
}

/// Checks one simple command, and the commands it runs.
fn analyze(words: &[Word], depth: usize, found: &mut Found) {
    let mut at = 0;
    while let Some(word) = words.get(at) {
        if word.expands {
            break;
        }
        match word.text.as_str() {
            "for" | "select" => return,
            "case" => {
                found.unsure(&word.tail, WHY_CASE);
                return;
            }
            "function" => {
                analyze(words.get(at + 2..).unwrap_or_default(), depth, found);
                return;
            }
            keyword if KEYWORDS.contains(&keyword) => at += 1,
            text if is_assignment(text) => at += 1,
            _ => break,
        }
    }
    let words = &words[at..];
    let Some(first) = words.first() else {
        return;
    };
    let display = cut(&fold(&first.tail));
    if first.expands {
        found.unsure(&first.tail, WHY_VARIABLE_PROGRAM);
        return;
    }
    // `f() { …; }`: the body is a command too.
    if first.text.ends_with("()") {
        analyze(&words[1..], depth, found);
        return;
    }
    found.checks.push(Check {
        display: display.clone(),
        candidates: readings(words),
    });
    let name = program_name(&first.text);
    let args = &words[1..];
    if name == "eval" {
        found.unsure(&first.tail, WHY_EVAL);
    } else if SHELLS.contains(&name.as_str()) {
        shell_script(args, &first.tail, depth, found);
    } else if WRAPPERS.contains(&name.as_str()) {
        // Every later word may be where the wrapped command starts.
        for start in 1..words.len() {
            found.checks.push(Check {
                display: display.clone(),
                candidates: readings(&words[start..]),
            });
        }
        let runs = args
            .iter()
            .position(|word| {
                !(word.text.starts_with('-')
                    || word.text.starts_with(|ch: char| ch.is_ascii_digit())
                    || is_assignment(&word.text))
            })
            .map(|skip| &args[skip..]);
        if let Some(runs) = runs {
            analyze(runs, depth, found);
        }
    } else if name == "find" {
        for (index, word) in args.iter().enumerate() {
            if matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                let rest = &args[index + 1..];
                let end = rest
                    .iter()
                    .position(|word| word.text == ";" || word.text == "+")
                    .unwrap_or(rest.len());
                analyze(&rest[..end], depth, found);
            }
        }
    }
}

/// `sh -c '…'` runs the text as commands of its own; a shell with neither `-c` nor a script
/// file reads its commands from what is piped in.
fn shell_script(args: &[Word], part: &str, depth: usize, found: &mut Found) {
    let mut runs_text = false;
    let mut at = 0;
    while let Some(word) = args.get(at) {
        let text = word.text.as_str();
        if text.starts_with("--") {
            at += 1;
        } else if matches!(text, "-o" | "+o" | "-O" | "+O") {
            at += 2;
        } else if text.len() > 1 && (text.starts_with('-') || text.starts_with('+')) {
            runs_text |= text[1..].contains('c');
            at += 1;
        } else {
            break;
        }
    }
    match args.get(at) {
        Some(script) if runs_text => {
            if script.expands {
                found.unsure(part, WHY_SHELL_TEXT);
            }
            collect(&script.text, depth + 1, found);
        }
        Some(_) => {}
        None => found.unsure(part, WHY_SHELL_STDIN),
    }
}
