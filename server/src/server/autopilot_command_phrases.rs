//! Whether a shell command asks for what only a person does (a sign-in, an identity check, a
//! payment) or posts publicly, judged by its words.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The sign-in, payment and posting words were looked for anywhere in a command's text, so `git checkout` was declined as a payment, `rg payment src` and `git commit -m "fix login"` as a sign-in, and any command naming `src/slack.rs` as a public post. A word only counts where it can be the thing done: the program's name, one of its plain words or options (`npm login`, `--otp`), a web address, or free text a program is given to act on (a quoted argument, a heredoc, what is piped into it), where the old text test still applies so nothing that was declined for a real reason passes. It does not count as a file's path, in a comment, or anywhere in a command whose words are only text, patterns, names and files to it (searching, printing, listing, copying, git). A plain word must hold the whole word, so `loginctl` is no sign-in.
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits.rs (`asked`, which keeps the text test for tools that are not a shell), server/src/server/autopilot_limit_words.rs.

use super::autopilot_hard_limits::{leads, NEVER, POSTS};
use super::autopilot_limit_words::{program, Command, Word};

/// What a command's words ask for.
#[derive(Default)]
pub(super) struct Asks {
    /// A sign-in, an identity check or a payment.
    pub person: bool,
    /// A public post.
    pub posts: bool,
}

/// The same words as [`NEVER`], as whole words in a row.
const PERSON_WORDS: [&[&str]; 15] = [
    &["login"],
    &["signin"],
    &["sign", "in"],
    &["2fa"],
    &["otp"],
    &["one", "time", "code"],
    &["passkey"],
    &["verify", "your", "identity"],
    &["identity", "verification"],
    &["payment"],
    &["checkout"],
    &["purchase"],
    &["billing"],
    &["credit", "card"],
    &["subscribe"],
];

/// The same words as [`POSTS`], as whole words in a row.
const POST_WORDS: [&[&str]; 11] = [
    &["discord"],
    &["twitter"],
    &["tweet"],
    &["slack"],
    &["sendmail"],
    &["send", "email"],
    &["gmail", "send"],
    &["post", "message"],
    &["create", "post"],
    &["postmessage"],
    &["webhook"],
];

/// Programs whose words are text, patterns, names and files to them, never a thing done to a
/// person's account or posted anywhere: searching, printing, listing, moving files, and git
/// (`git checkout`, a branch or a commit message).
const QUIET: [&str; 52] = [
    "rg", "grep", "egrep", "fgrep", "ag", "ack", "echo", "printf", "cat", "bat", "head", "tail",
    "less", "more", "wc", "sed", "awk", "gawk", "sort", "uniq", "cut", "tr", "ls", "find", "fd",
    "tree", "stat", "file", "du", "diff", "cmp", "jq", "yq", "cd", "pwd", "mkdir", "rmdir",
    "touch", "cp", "mv", "rm", "ln", "chmod", "chown", "test", "[", "[[", "basename", "dirname",
    "realpath", "which", "git",
];

/// Programs that run the file they are given.
const INTERPRETERS: [&str; 17] = [
    "bash",
    "sh",
    "zsh",
    "dash",
    "node",
    "python",
    "python3",
    "bun",
    "bunx",
    "deno",
    "ruby",
    "perl",
    "php",
    "tsx",
    "npx",
    "pwsh",
    "powershell",
];

/// Endings of a bare name that make it a file (`slack.rs`), not a host (`discord.com`).
const FILE_ENDINGS: [&str; 30] = [
    "rs", "ts", "tsx", "js", "jsx", "mjs", "py", "md", "json", "toml", "yaml", "yml", "txt", "sh",
    "go", "rb", "c", "h", "cpp", "css", "html", "lock", "log", "swift", "kt", "zig", "sql", "xml",
    "csv", "png",
];

/// What the commands that run ask for, read as written (not lowercased: a capital splits
/// `signInStart`). Commands read out of quoted text are not judged here: that text is judged as
/// what its own command is given.
pub(super) fn asks(commands: &[Command]) -> Asks {
    let mut asks = Asks::default();
    for command in commands.iter().filter(|command| !command.quoted) {
        judge(&command.words, &command.input, &mut asks);
    }
    asks
}

fn judge(words: &[Word], input: &[String], asks: &mut Asks) {
    let lead = |word: &Word| {
        leads(&Word {
            text: word.text.to_ascii_lowercase(),
            expands: word.expands,
        })
    };
    let at = words
        .iter()
        .position(|word| !lead(word))
        .unwrap_or(words.len());
    // `URL=https://… ; curl "$URL"`: a value set before the program, or with none.
    for word in &words[..at] {
        if let Some((_, value)) = word.text.split_once('=') {
            shaped(value, false, asks);
        }
    }
    let Some(named) = words.get(at) else {
        return;
    };
    let lower = program(&named.text).to_ascii_lowercase();
    let name = lower.as_str();
    if QUIET.contains(&name) {
        // `find … -exec` runs a command of its own.
        let runs = words[at..]
            .iter()
            .position(|word| matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"));
        if let Some(runs) = runs.filter(|_| name == "find") {
            judge(&words[at + runs + 1..], &[], asks);
        }
        return;
    }
    worded(program(&named.text), asks);
    let mut script = INTERPRETERS.contains(&name);
    for word in &words[at + 1..] {
        script &= !shaped(&word.text, script, asks);
    }
    for text in input {
        written(text, asks);
    }
}

/// Judges one word after the program by what it is. `script`: a file here is the program an
/// interpreter runs, so its name counts. Returns whether it was a file.
fn shaped(text: &str, script: bool, asks: &mut Asks) -> bool {
    // A plain word is made of what command words are made of; anything else (JSON, code, a
    // variable, a pattern) is text.
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.+@:/\\~=*?[]".contains(c);
    if !text.chars().all(plain) {
        written(text, asks);
    } else if let Some((name, value)) = text.split_once('=') {
        // `--title=…`, `key=value`.
        worded(name, asks);
        return shaped(value, script, asks);
    } else if is_address(text) {
        written(text, asks);
    } else if text.starts_with('/') && !text[1..].contains('/') {
        // `/login` typed to an agent is a command of its own, not a path.
        worded(text, asks);
    } else if is_file(text) {
        if script {
            worded(program(text), asks);
        }
        return true;
    } else {
        worded(text, asks);
    }
    false
}

/// A web address, with or without `https://`: its first part holds a dot (`hooks.slack.com/x`).
fn is_address(text: &str) -> bool {
    let host = text.split('/').next().unwrap_or_default();
    text.contains("://")
        || text.starts_with("www.")
        || text.starts_with("mailto:")
        || (text.contains('/') && host.contains('.') && !text.starts_with(['.', '~', '$']))
}

/// A file's path: it holds a `/` or `\`, or is a bare name with a file's ending.
fn is_file(text: &str) -> bool {
    text.contains(['/', '\\'])
        || text.starts_with('~')
        || text.rsplit_once('.').is_some_and(|(name, ending)| {
            !name.is_empty() && FILE_ENDINGS.contains(&ending.to_ascii_lowercase().as_str())
        })
}

/// Free text, a web address or what a program reads: the words are looked for anywhere in it,
/// as the text test always did.
fn written(text: &str, asks: &mut Asks) {
    let text = format!(" {}", text.to_ascii_lowercase());
    asks.person |= NEVER.iter().any(|word| text.contains(word));
    asks.posts |= POSTS.iter().any(|word| text.contains(word));
}

/// A program's name, a plain word or an option: it must hold the whole words, in a row
/// (`npm login`, `--otp`, `send-email`, `usageSignInStart`; a plural counts).
fn worded(text: &str, asks: &mut Asks) {
    // Split where a capital starts a new word, then at anything that is no letter or digit.
    let mut spaced = String::with_capacity(text.len() + 8);
    let mut before = ' ';
    for c in text.chars() {
        if c.is_ascii_uppercase() && (before.is_ascii_lowercase() || before.is_ascii_digit()) {
            spaced.push(' ');
        }
        spaced.push(c.to_ascii_lowercase());
        before = c;
    }
    let parts: Vec<&str> = spaced
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect();
    let holds = |phrase: &&[&str]| {
        parts.windows(phrase.len()).any(|window| {
            window
                .iter()
                .zip(phrase.iter())
                .all(|(part, word)| part == word || part.strip_suffix('s') == Some(word))
        })
    };
    asks.person |= PERSON_WORDS.iter().any(holds);
    asks.posts |= POST_WORDS.iter().any(holds);
}
