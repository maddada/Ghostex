//! Which of the person's own Claude ask rules a shell command matches, read part by part.
//!
//! CDXC:NativeApprovals 2026-12-05 DECISION:
//! Issue #1187 (Windows, Native Claude chat at Full permissions): since 12.6.0 almost every longer command stopped for a card saying one of their Claude ask rules "may match a part of this command", without naming the rule or the part. The user chose to "check each part of the command against the person's own ask rules, ask only when one really matches, and name that rule (and the part) on the card", keeping the removal checks (acp/claude_removal.rs) as they are. Supersedes the 2026-11-30 card on every bare compound command whenever a shell ask rule was in force.
//! WHY it errs towards asking: Ghostex approves at Full permissions what Claude's bypass mode would run, and bypass mode asks when an ask rule matches any part of a compound command, so a part this file misses is a command the person wanted to be asked about. Every reading is therefore wider than Claude's own (lower case, a rule's prefix without a word boundary, the command with and without its quotes, its leading `NAME=value`, its folder and `.exe`, and every command after a wrapper such as `sudo`, `timeout` or `xargs`), commands run from inside unquoted here-documents, arrays and arithmetic are read too, and a part it cannot read (a program taken from a variable, `eval`, a shell fed a script it cannot see, a wrapper option it does not know, a quote that is not closed) is asked about, with the reason on the card. A Bash rule in a form it does not understand counts as matching every command. Never answer "no match" for something unsure: the review of PR #1224 found five such gaps.
//! SEE-ALSO: server/src/acp/claude_flagged.rs (`decide`, where the result is used), server/src/acp/driver_claude/approval_level.rs (`refresh_claude_ask_rules`, which reads the rules).

use super::claude_removal::is_assignment;

/// How deep `$(…)` inside `sh -c "…"` inside `$(…)` is followed.
const MAX_DEPTH: usize = 6;

/// The longest command part a card names.
const PART_MAX_CHARS: usize = 120;

/// Words in front of a command that do not change which command runs.
const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "!", "{", "}", "esac",
];

/// The options of a command that runs the command after it (`sudo`, `timeout`, `xargs`).
struct WrapperOptions {
    /// Short options that take a value, attached (`-uroot`) or as the next word (`-u root`).
    valued: &'static str,
    /// Short options that take no value.
    plain: &'static str,
    /// Short options whose value, when there is one, is attached (`xargs -i{}`).
    attached: &'static str,
    long_valued: &'static [&'static str],
    long_plain: &'static [&'static str],
    /// Words the wrapper takes after its options and before the command (`timeout 10`).
    positional: usize,
    /// The option whose value is a script the wrapper runs (`env -S`, `flock -c`).
    script: Option<(char, &'static str)>,
}

const fn options(valued: &'static str, plain: &'static str) -> WrapperOptions {
    WrapperOptions {
        valued,
        plain,
        attached: "",
        long_valued: &[],
        long_plain: &[],
        positional: 0,
        script: None,
    }
}

/// The commands that run the command after them, with the options they take. An option not
/// listed here makes the part one Ghostex cannot read.
fn wrapper_options(name: &str) -> Option<WrapperOptions> {
    Some(match name {
        "sudo" => WrapperOptions {
            long_valued: &[
                "--user",
                "--group",
                "--host",
                "--prompt",
                "--close-from",
                "--chdir",
                "--role",
                "--type",
                "--other-user",
                "--command-timeout",
                "--chroot",
            ],
            long_plain: &[
                "--askpass",
                "--background",
                "--preserve-env",
                "--edit",
                "--set-home",
                "--login",
                "--remove-timestamp",
                "--reset-timestamp",
                "--non-interactive",
                "--preserve-groups",
                "--stdin",
                "--shell",
            ],
            ..options("ughpCDrtUTR", "AbEeHiKknPSs")
        },
        "doas" => options("uC", "ns"),
        "env" => WrapperOptions {
            long_valued: &["--chdir", "--unset", "--split-string"],
            long_plain: &["--ignore-environment", "--null", "--debug"],
            script: Some(('S', "--split-string")),
            ..options("CuS", "i0v")
        },
        "command" => options("", "p"),
        "builtin" | "nohup" | "busybox" | "chronic" | "unbuffer" => options("", "evp"),
        "exec" => options("a", "cl"),
        "time" => WrapperOptions {
            long_valued: &["--format", "--output"],
            long_plain: &["--portability", "--append", "--verbose", "--quiet"],
            ..options("fo", "pavq")
        },
        "nice" => WrapperOptions {
            long_valued: &["--adjustment"],
            ..options("n", "")
        },
        "ionice" => options("cnpPu", "t"),
        "timeout" | "gtimeout" => WrapperOptions {
            long_valued: &["--signal", "--kill-after"],
            long_plain: &["--preserve-status", "--foreground", "--verbose"],
            positional: 1,
            ..options("sk", "v")
        },
        "stdbuf" => WrapperOptions {
            long_valued: &["--input", "--output", "--error"],
            ..options("ioe", "")
        },
        "xargs" => WrapperOptions {
            attached: "ile",
            long_valued: &[
                "--arg-file",
                "--delimiter",
                "--max-args",
                "--max-procs",
                "--max-chars",
                "--process-slot-var",
            ],
            long_plain: &[
                "--null",
                "--interactive",
                "--no-run-if-empty",
                "--verbose",
                "--exit",
                "--open-tty",
                "--replace",
                "--max-lines",
                "--eof",
            ],
            ..options("ILnPdaEs", "0prtox")
        },
        "watch" => WrapperOptions {
            attached: "d",
            long_valued: &["--interval"],
            long_plain: &[
                "--beep",
                "--color",
                "--errexit",
                "--chgexit",
                "--no-title",
                "--precise",
                "--exec",
                "--differences",
            ],
            ..options("nq", "bcegtpx")
        },
        "caffeinate" => options("tw", "dimsu"),
        "setsid" => options("", "cfw"),
        "flock" => WrapperOptions {
            long_valued: &["--wait", "--timeout", "--conflict-exit-code", "--command"],
            long_plain: &[
                "--shared",
                "--exclusive",
                "--nonblock",
                "--unlock",
                "--close",
                "--no-fork",
            ],
            positional: 1,
            script: Some(('c', "--command")),
            ..options("wEc", "sxenuoF")
        },
        "winpty" => WrapperOptions {
            long_plain: &["--mouse", "--showkey"],
            ..options("", "")
        },
        "strace" | "ltrace" => options("aAbeEIoOpPsSuUXlLn", "cCdDfFhiqrtTvVwxyzk"),
        "chrt" => WrapperOptions {
            positional: 1,
            ..options("TPD", "abdefimoprRv")
        },
        "taskset" => WrapperOptions {
            positional: 1,
            ..options("", "acp")
        },
        _ => return None,
    })
}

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
const WHY_WRAPPER_OPTION: &str = "it runs another command after an option Ghostex does not know";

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

/// `None` for a rule of another tool. A Bash rule this does not understand asks about every
/// command, so a form Claude knows and Ghostex does not never lets a command through.
fn parse_rule(rule: &str) -> Option<Pattern> {
    let (tool, rest) = match rule.find('(') {
        Some(open) => (&rule[..open], Some(rule[open..].trim())),
        None => (rule, None),
    };
    let tool = tool.trim();
    let is_bash = tool
        .get(..4)
        .is_some_and(|head| head.eq_ignore_ascii_case("bash"))
        && !tool[4..].starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_');
    if !is_bash {
        return None;
    }
    let inner = rest.and_then(|rest| rest.strip_prefix('(')?.strip_suffix(')'));
    let Some(inner) = inner.filter(|_| tool.len() == 4) else {
        return Some(Pattern::Any);
    };
    let inner = fold(&inner.replace("\\(", "(").replace("\\)", ")")).to_lowercase();
    Some(if inner.is_empty() || inner == "*" {
        Pattern::Any
    } else if let Some(prefix) = inner.strip_suffix(":*").filter(|p| !p.contains('*')) {
        Pattern::Prefix(prefix.trim_end().to_string())
    } else if inner.contains('*') {
        // `Bash(git * push:*)`: the `:*` is a `*` like the others.
        Pattern::Glob(inner.replace(":*", "*"))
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

/// A here-document whose body starts on the next line.
struct Heredoc {
    delimiter: String,
    /// `<<-`: leading tabs are not part of the lines.
    strip_tabs: bool,
    /// The delimiter was not quoted (`<<EOF`), so `$(…)` and backticks in the body run.
    expands: bool,
}

/// Reads past the bodies of the here-documents started on the line that just ended, running
/// what an unquoted one's `$(…)` and backticks run. `None` when one of those is not closed.
fn read_heredocs(
    chars: &[char],
    mut at: usize,
    pending: &mut Vec<Heredoc>,
    depth: usize,
    found: &mut Found,
) -> Option<usize> {
    for heredoc in pending.drain(..) {
        let body_start = at;
        let mut body_end = chars.len();
        while at < chars.len() {
            let line_end = find_char(chars, at, '\n').unwrap_or(chars.len());
            let line: String = chars[at..line_end].iter().collect();
            let line_start = at;
            at = (line_end + 1).min(chars.len());
            let line = line.trim_end_matches('\r');
            let line = if heredoc.strip_tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if line == heredoc.delimiter {
                body_end = line_start;
                break;
            }
        }
        if heredoc.expands {
            scan_expansions(&chars[body_start..body_end.max(body_start)], depth, found)?;
        }
    }
    Some(at)
}

/// Runs the commands that `$(…)`, `$((…))` and backticks start inside `chars`, read as in a
/// double-quoted string (an unquoted here-document, an array, arithmetic). Returns whether
/// anything there expands; `None` when one is not closed.
fn scan_expansions(chars: &[char], depth: usize, found: &mut Found) -> Option<bool> {
    let mut cur = Cursor::default();
    let mut at = 0;
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 2,
            '$' => at = dollar(chars, at, &mut cur, depth, found)?,
            '`' => at = backtick(chars, at, &mut cur, depth, found)?,
            _ => at += 1,
        }
    }
    Some(cur.expands)
}

/// Reads a list of commands. `None` when a quote or bracket is not closed; the parts before it
/// are checked.
fn read_list(chars: &[char], depth: usize, found: &mut Found) -> Option<()> {
    let len = chars.len();
    let mut at = 0;
    let mut cur = Cursor::default();
    let mut heredocs: Vec<Heredoc> = Vec::new();
    while at < len {
        let ch = chars[at];
        match ch {
            ' ' | '\t' | '\r' => {
                cur.end_word();
                at += 1;
            }
            '\n' => {
                std::mem::take(&mut cur).finish(chars, at, depth, found);
                at = read_heredocs(chars, at + 1, &mut heredocs, depth, found)?;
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
                // `name=(a b)` or `f()`: stays inside the word, and what `$(…)` inside it
                // runs is read too.
                let close = find_close(chars, at + 1)?;
                if scan_expansions(&chars[at + 1..close], depth + 1, found)? {
                    cur.expands = true;
                }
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
    // A here-document started on the last line has no body to read.
    read_heredocs(chars, len, &mut heredocs, depth, found)?;
    Some(())
}

/// Reads a redirection starting at the `<` or `>` at `at`; returns where reading goes on.
fn redirect(
    chars: &[char],
    mut at: usize,
    cur: &mut Cursor,
    heredocs: &mut Vec<Heredoc>,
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
        let mut quoted = false;
        while at < chars.len()
            && !chars[at].is_whitespace()
            && !matches!(chars[at], ';' | '&' | '|' | '<' | '>' | '(' | ')')
        {
            if matches!(chars[at], '\'' | '"' | '\\') {
                quoted = true;
            } else {
                delimiter.push(chars[at]);
            }
            at += 1;
        }
        heredocs.push(Heredoc {
            delimiter,
            strip_tabs,
            expands: !quoted,
        });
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
                // `$(( $(git push; echo 1) + 1 ))` runs the command inside.
                scan_expansions(&chars[at + 3..inner], depth + 1, found)?;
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
        // `FOO=$(date) npm test`: an assignment, even one that expands, is not the program.
        if is_assignment(&word.text) {
            at += 1;
            continue;
        }
        if word.expands {
            break;
        }
        match word.text.as_str() {
            // `for x in a b; do …` reaches the body as a part of its own; `for x do git push`
            // has it in this one.
            "for" | "select" => {
                if let Some(body) = words[at..].iter().position(|word| word.text == "do") {
                    analyze(&words[at + body + 1..], depth, found);
                }
                return;
            }
            "case" => {
                found.unsure(&word.tail, WHY_CASE);
                return;
            }
            "function" => {
                analyze(words.get(at + 2..).unwrap_or_default(), depth, found);
                return;
            }
            keyword if KEYWORDS.contains(&keyword) => at += 1,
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
    } else if let Some(options) = wrapper_options(&name) {
        // Every later word may be where the wrapped command starts.
        for start in 1..words.len() {
            found.checks.push(Check {
                display: display.clone(),
                candidates: readings(&words[start..]),
            });
        }
        match wrapped_command(&name, &options, args, depth, found) {
            // `watch` runs its words as one script.
            Some(runs) if name == "watch" => {
                if runs.iter().any(|word| word.expands) {
                    found.unsure(&first.tail, WHY_SHELL_TEXT);
                }
                collect(&join(runs), depth + 1, found);
            }
            Some(runs) => analyze(runs, depth, found),
            None => found.unsure(&first.tail, WHY_WRAPPER_OPTION),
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

/// The words of the command a wrapper runs: past its options, their values and the words it
/// takes before the command. A script it runs from an option (`env -S`, `flock -c`) is read
/// here too. `None` when an option is not one this file knows.
fn wrapped_command<'a>(
    name: &str,
    options: &WrapperOptions,
    args: &'a [Word],
    depth: usize,
    found: &mut Found,
) -> Option<&'a [Word]> {
    let script = |word: Option<&str>, expands: bool, found: &mut Found| {
        if expands {
            found.unsure(word.unwrap_or_default(), WHY_SHELL_TEXT);
        }
        if let Some(word) = word {
            collect(word, depth + 1, found);
        }
    };
    let mut at = 0;
    while let Some(word) = args.get(at) {
        let text = word.text.as_str();
        if name == "env" && is_assignment(text) {
            at += 1;
            continue;
        }
        if text == "--" {
            at += 1;
            break;
        }
        if !text.starts_with('-') || text.len() < 2 {
            break;
        }
        if word.expands {
            return None;
        }
        if let Some(long) = text.strip_prefix("--") {
            let (long_name, value) = match long.split_once('=') {
                Some((long_name, value)) => (format!("--{long_name}"), Some(value)),
                None => (text.to_string(), None),
            };
            let is_script = options.script.is_some_and(|(_, long)| long == long_name);
            if options.long_valued.contains(&long_name.as_str()) {
                if is_script {
                    match value {
                        Some(value) => script(Some(value), false, found),
                        None => {
                            let next = args.get(at + 1);
                            script(
                                next.map(|word| word.text.as_str()),
                                next.is_some_and(|word| word.expands),
                                found,
                            );
                        }
                    }
                }
                at += if value.is_some() { 1 } else { 2 };
            } else if options.long_plain.contains(&long_name.as_str()) {
                at += 1;
            } else {
                return None;
            }
            continue;
        }
        let short = &text[1..];
        // `nice -10`, `winpty -Xallow-non-tty`.
        if (name == "nice" && short.chars().all(|ch| ch.is_ascii_digit()))
            || (name == "winpty" && short.starts_with('X'))
        {
            at += 1;
            continue;
        }
        let mut step = 1;
        for (index, ch) in short.char_indices() {
            let rest = &short[index + ch.len_utf8()..];
            if options.valued.contains(ch) {
                let is_script = options.script.is_some_and(|(short, _)| short == ch);
                if rest.is_empty() {
                    step = 2;
                    if is_script {
                        let next = args.get(at + 1);
                        script(
                            next.map(|word| word.text.as_str()),
                            next.is_some_and(|word| word.expands),
                            found,
                        );
                    }
                } else if is_script {
                    script(Some(rest), false, found);
                }
                break;
            }
            if options.attached.contains(ch) {
                break;
            }
            if !options.plain.contains(ch) {
                return None;
            }
        }
        at += step;
    }
    let mut at = at + options.positional;
    if name == "env" {
        while args.get(at).is_some_and(|word| is_assignment(&word.text)) {
            at += 1;
        }
    }
    Some(args.get(at..).unwrap_or_default())
}

/// `sh -c '…'` runs the text as commands of its own; `sh -s`, or a shell with neither `-c`
/// nor a script file, reads its commands from what is piped in.
fn shell_script(args: &[Word], part: &str, depth: usize, found: &mut Found) {
    let mut runs_text = false;
    let mut reads_input = false;
    let mut at = 0;
    while let Some(word) = args.get(at) {
        let text = word.text.as_str();
        if text == "--" {
            at += 1;
            break;
        } else if text.starts_with("--") {
            at += 1;
        } else if matches!(text, "-o" | "+o" | "-O" | "+O") {
            at += 2;
        } else if text.len() > 1 && (text.starts_with('-') || text.starts_with('+')) {
            runs_text |= text[1..].contains('c');
            reads_input |= text.starts_with('-') && text[1..].contains('s');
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
        Some(_) if !reads_input => {}
        _ => found.unsure(part, WHY_SHELL_STDIN),
    }
}
