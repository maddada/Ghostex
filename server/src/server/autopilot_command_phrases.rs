//! Whether a shell command asks for what only a person does (a sign-in, an identity check, a
//! payment) or posts publicly, judged by its words.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! The sign-in, payment and posting words were looked for anywhere in a command's text, so `git checkout` was declined as a payment, `rg payment src` and `git commit -m "fix login"` as a sign-in, and any command naming `src/slack.rs` as a public post. A word only counts where it can be the thing done: the program's name, one of its plain words or options (`npm login`, `--otp`), a web address, or free text a program is given to act on (a quoted argument, a heredoc, what is piped into it), where the old text test still applies so nothing that was declined for a real reason passes. It does not count as a file's path, in a comment, or anywhere in a command whose words are only text, patterns, names and files to it (searching, printing, listing, copying, git). A plain word must hold the whole word, so `loginctl` is no sign-in; a phrase of several words may run over plain words that stand in a row (`mycli sign in`). The program is found past the programs that run another and their options' values (`env -u NAME npm login` runs npm); where one of their options is not known, no program is trusted to be one of the quiet ones.
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits.rs (`asked`, which keeps the text test for tools that are not a shell), server/src/server/autopilot_limit_words/reader.rs.

use super::autopilot_hard_limits::{NEVER, POSTS, WRAPPERS};
use super::autopilot_limit_words::{assignment, program, Command, Word};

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

/// The options of a program that runs another which take the next word as their value, as
/// written (`sudo -u root`, `env -u NAME`, `exec -a name`, `xargs -n 1`).
fn takes_value(wrapper: &str, option: &str) -> bool {
    let valued: &[&str] = match wrapper {
        "env" => &[
            "-u",
            "--unset",
            "-C",
            "--chdir",
            "-S",
            "--split-string",
            "-a",
            "--argv0",
        ],
        "sudo" | "doas" => &[
            "-u",
            "-g",
            "-h",
            "-p",
            "-C",
            "-D",
            "-R",
            "-T",
            "-U",
            "-r",
            "-t",
            "--user",
            "--group",
            "--host",
            "--prompt",
            "--chdir",
            "--chroot",
            "--role",
            "--type",
            "--close-from",
            "--other-user",
            "--command-timeout",
        ],
        "exec" => &["-a"],
        "nice" => &["-n", "--adjustment"],
        "ionice" => &[
            "-c",
            "-n",
            "-p",
            "-P",
            "-u",
            "--class",
            "--classdata",
            "--pid",
        ],
        "timeout" => &["-k", "-s", "--kill-after", "--signal"],
        "stdbuf" => &["-i", "-o", "-e", "--input", "--output", "--error"],
        "xargs" => &[
            "-I",
            "-n",
            "-P",
            "-d",
            "-E",
            "-L",
            "-s",
            "-a",
            "-J",
            "-R",
            "-S",
            "--max-args",
            "--max-procs",
            "--delimiter",
            "--eof",
            "--max-lines",
            "--max-chars",
            "--arg-file",
        ],
        _ => &[],
    };
    valued.contains(&option)
}

/// The letters of a wrapper's options that take no value.
fn flag_letters(wrapper: &str) -> &'static str {
    match wrapper {
        "env" => "i0v",
        "sudo" | "doas" => "EHnSiskKbAPelv",
        "xargs" => "0rtpxo",
        "timeout" | "time" => "pv",
        "command" => "pvV",
        "exec" => "cl",
        _ => "",
    }
}

/// An option of a wrapper that is known to stand alone: it carries its value (`--user=x`,
/// `-n1`, `-I{}`), or is one of the wrapper's switches (`-E`, `-0r`, `--null`).
fn stands_alone(wrapper: &str, option: &str) -> bool {
    const LONG: [&str; 14] = [
        "--",
        "--ignore-environment",
        "--null",
        "--debug",
        "--preserve-env",
        "--login",
        "--shell",
        "--non-interactive",
        "--stdin",
        "--set-home",
        "--no-run-if-empty",
        "--verbose",
        "--foreground",
        "--preserve-status",
    ];
    let Some(letters) = option
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
    else {
        return option.contains('=') || LONG.contains(&option);
    };
    let flags = flag_letters(wrapper);
    letters.is_empty()
        || letters.chars().all(|c| flags.contains(c))
        // A number is `nice`'s own (`-10`); a valued letter with more after it carries its value.
        || letters.chars().all(|c| c.is_ascii_digit())
        || (letters.len() > 1 && option.is_char_boundary(2) && takes_value(wrapper, &option[..2]))
}

/// Where a command's program stands: past the variables set for it, the words a compound
/// command puts first, and the programs that run another with their own options and those
/// options' values. `sure` is false when one of those options is not known, so the word taken
/// for the program may be that option's value.
fn program_at(words: &[Word]) -> (usize, bool) {
    const BEFORE: [&str; 9] = [
        "then", "do", "else", "elif", "if", "while", "until", "!", "{",
    ];
    let mut at = 0;
    let mut sure = true;
    let mut wrapper = String::new();
    while let Some(word) = words.get(at) {
        let text = word.text.as_str();
        let lower = program(text).to_ascii_lowercase();
        if text.starts_with('-') {
            if takes_value(&wrapper, text) {
                at += 1;
            } else {
                sure &= stands_alone(&wrapper, text);
            }
        } else if WRAPPERS.contains(&lower.as_str()) {
            wrapper = lower;
        } else if BEFORE.contains(&text) {
            wrapper.clear();
        } else if !(assignment(text).is_some()
            // A number or a time, as `timeout 30s` takes.
            || (!wrapper.is_empty()
                && text.starts_with(|c: char| c.is_ascii_digit())
                && text
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '.' | 's' | 'm' | 'h'))))
        {
            break;
        }
        at += 1;
    }
    (at.min(words.len()), sure)
}

fn judge(words: &[Word], input: &[String], asks: &mut Asks) {
    let (at, sure) = program_at(words);
    // The plain words of the command in a row, an empty one where a path, an address or free
    // text stands between them: a phrase may run over several words (`mycli sign in`).
    let mut row: Vec<String> = Vec::new();
    // `URL=https://… ; curl "$URL"`: a value set before the program, or with none.
    for word in &words[..at] {
        if let Some((_, _, value)) = assignment(&word.text) {
            shaped(value, false, asks, &mut row);
            row.push(String::new());
        }
    }
    let Some(named) = words.get(at) else {
        worded(&row, asks);
        return;
    };
    let lower = program(&named.text).to_ascii_lowercase();
    let name = lower.as_str();
    // Only where the program is known for sure: `env -u git npm login` runs npm.
    if sure && QUIET.contains(&name) {
        let after = &words[at + 1..];
        if name == "find" {
            // `find … -exec` runs a command of its own, each time it is written.
            let runs =
                |word: &Word| matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir");
            for (start, _) in after.iter().enumerate().filter(|(_, word)| runs(word)) {
                let run = &after[start + 1..];
                let end = run
                    .iter()
                    .position(|word| matches!(word.text.as_str(), ";" | "+") || runs(word))
                    .unwrap_or(run.len());
                judge(&run[..end], &[], asks);
            }
        }
        // An awk program can run a command (`system("…")`, `print | "…"`): its text is judged.
        if matches!(name, "awk" | "gawk" | "mawk" | "nawk") {
            for word in after {
                if word.text.contains("system") || word.text.contains('|') {
                    written(&word.text, asks);
                }
            }
        }
        worded(&row, asks);
        return;
    }
    row.extend(parts(program(&named.text)));
    let mut script = INTERPRETERS.contains(&name);
    let mut after_option = false;
    for word in &words[at + 1..] {
        // A file is the script an interpreter runs unless it is an option's value (`-r x.js`).
        let file = shaped(&word.text, script, asks, &mut row);
        script &= !(file && !after_option);
        after_option = word.text.starts_with('-') && !word.text.contains('=');
    }
    worded(&row, asks);
    for text in input {
        written(text, asks);
    }
}

/// Judges one word after the program by what it is. `script`: a file here is the program an
/// interpreter runs, so its name counts. Returns whether it was a file standing alone.
fn shaped(text: &str, script: bool, asks: &mut Asks, row: &mut Vec<String>) -> bool {
    // A plain word is made of what command words are made of; anything else (JSON, code, a
    // variable, a pattern) is text.
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.+@:/\\~=*?[]".contains(c);
    if !text.chars().all(plain) {
        written(text, asks);
        row.push(String::new());
    } else if let Some((name, value)) = text.split_once('=') {
        // `--title=…`, `key=value`: the value is the option's, not a word standing alone.
        row.extend(parts(name));
        shaped(value, script, asks, row);
    } else if is_address(text) {
        written(text, asks);
        row.push(String::new());
    } else if text.starts_with('/') && !text[1..].contains('/') {
        // `/login` typed to an agent is a command of its own, not a path.
        row.extend(parts(text));
    } else if is_file(text) {
        row.push(String::new());
        if script {
            worded(&parts(program(text)), asks);
        }
        return true;
    } else {
        row.extend(parts(text));
    }
    false
}

/// A web address, with or without `https://`: its first part holds a dot (`hooks.slack.com/x`).
fn is_address(text: &str) -> bool {
    let host = text.split('/').next().unwrap_or_default();
    // A host and its port (`localhost:3000/api`).
    let port = host.split_once(':').is_some_and(|(name, port)| {
        name.len() > 1 && !port.is_empty() && port.chars().all(|c| c.is_ascii_digit())
    });
    text.contains("://")
        || text.starts_with("www.")
        || text.starts_with("mailto:")
        || port
        || host == "localhost"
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

/// The words a program's name, a plain word or an option is made of: split where a capital
/// starts a new word, then at anything that is no letter or digit (`send-email`,
/// `usageSignInStart`).
fn parts(text: &str) -> Vec<String> {
    let mut spaced = String::with_capacity(text.len() + 8);
    let mut before = ' ';
    for c in text.chars() {
        if c.is_ascii_uppercase() && (before.is_ascii_lowercase() || before.is_ascii_digit()) {
            spaced.push(' ');
        }
        spaced.push(c.to_ascii_lowercase());
        before = c;
    }
    spaced
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// A row of such words must hold the whole words of a phrase, one after another (`npm login`,
/// `--otp`, `mycli sign in`; a plural counts).
fn worded(row: &[String], asks: &mut Asks) {
    let holds = |phrase: &&[&str]| {
        row.windows(phrase.len()).any(|window| {
            window
                .iter()
                .zip(phrase.iter())
                .all(|(part, word)| part == word || part.strip_suffix('s') == Some(word))
        })
    };
    asks.person |= PERSON_WORDS.iter().any(holds);
    asks.posts |= POST_WORDS.iter().any(holds);
}
