//! The words the reader knows by name: what sets a variable, the words a compound command
//! puts before a command, the shells, and the program a word names.

/// `NAME=value` or `NAME+=value`: the name, whether it adds to the variable, and the value.
pub(in crate::server) fn assignment(text: &str) -> Option<(&str, bool, &str)> {
    let equals = text.find('=')?;
    let (name, appends) = match text[..equals].strip_suffix('+') {
        Some(name) => (name, true),
        None => (&text[..equals], false),
    };
    let mut chars = name.chars();
    let first = chars.next()?;
    ((first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_'))
    .then_some((name, appends, &text[equals + 1..]))
}

/// Words a compound command puts before a command.
pub(super) const KEYWORDS: [&str; 10] = [
    "then", "do", "else", "elif", "if", "while", "until", "{", "!", "time",
];

/// The shells: they run the text after their `-c`, and what they are given to read.
const SHELLS: [&str; 9] = [
    "bash",
    "sh",
    "zsh",
    "dash",
    "ksh",
    "ash",
    "fish",
    "pwsh",
    "powershell",
];

/// Programs that hand the text after their `-c` to a shell.
const RUNNERS: [&str; 4] = ["su", "runuser", "script", "flock"];

pub(super) fn is_shell(word: &str) -> bool {
    SHELLS.contains(&program(word).to_ascii_lowercase().as_str())
}

pub(super) fn runs_its_flag(word: &str) -> bool {
    let name = program(word).to_ascii_lowercase();
    SHELLS.contains(&name.as_str()) || RUNNERS.contains(&name.as_str())
}

/// A shell's flag after which its words are its command: `-c`, alone or among other letters
/// (`-lc`, `-ce`, `-xec`), `--command`, and PowerShell's `-Command` however it is shortened.
/// Takes the word lowercased.
pub(super) fn is_command_flag(lower: &str) -> bool {
    let lower = lower.to_ascii_lowercase();
    lower == "--command"
        || (lower.len() >= 3 && "-command".starts_with(&lower))
        || (lower.starts_with('-')
            && !lower.starts_with("--")
            && lower.len() >= 2
            && lower[1..].chars().all(|c| c.is_ascii_alphabetic())
            && lower.contains('c'))
}

/// The program a word names: its last path part, without `.exe` however it is cased.
pub(in crate::server) fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.len().checked_sub(4) {
        Some(cut) if name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".exe") => {
            &name[..cut]
        }
        _ => name,
    }
}

/// Programs that run a program written in their own language.
const INTERPRETERS: [&str; 12] = [
    "python",
    "python3",
    "node",
    "ruby",
    "perl",
    "php",
    "bun",
    "deno",
    "lua",
    "rscript",
    "tsx",
    "osascript",
];

/// Whether a command whose program stands at `words[0]` is a shell or an interpreter that takes
/// the program to run from what it is given to read: no `-c` or `-e` with the code, no file
/// named to run (`bash`, `sh -s`, `python3 -`).
pub(super) fn runs_what_it_reads(words: &[super::reader::Word]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    let name = program(&first.text).to_ascii_lowercase();
    let shell = SHELLS.contains(&name.as_str());
    if !shell && !INTERPRETERS.contains(&name.as_str()) {
        return false;
    }
    let after = &words[1..];
    let coded = after.iter().any(|word| {
        let text = word.text.to_ascii_lowercase();
        is_command_flag(&text) || matches!(text.as_str(), "-e" | "-p" | "--eval" | "--print" | "-m")
    });
    let from_input = shell && after.iter().any(|word| word.text == "-s");
    let named = after
        .iter()
        .any(|word| !word.text.starts_with('-') || word.text.len() == 1 && !shell);
    let dash = after.iter().any(|word| word.text == "-");
    !coded && (from_input || dash || !named)
}

/// Names the shell sets by itself, or that change how it reads: never taken as known, whatever
/// the text sets them to (`REPLY` after a `read`, `MAPFILE`, `OPTARG`, `IFS`, `PATH`).
pub(super) fn reserved(name: &str) -> bool {
    const NAMES: [&str; 30] = [
        "REPLY",
        "MAPFILE",
        "OPTARG",
        "OPTIND",
        "OPTERR",
        "PWD",
        "OLDPWD",
        "RANDOM",
        "SRANDOM",
        "SECONDS",
        "EPOCHSECONDS",
        "EPOCHREALTIME",
        "LINENO",
        "PIPESTATUS",
        "FUNCNAME",
        "COPROC",
        "IFS",
        "_",
        "PPID",
        "UID",
        "EUID",
        "HOSTNAME",
        "SHLVL",
        "COLUMNS",
        "LINES",
        "DIRSTACK",
        "GROUPS",
        "PATH",
        "CDPATH",
        "ENV",
    ];
    NAMES.contains(&name)
        || name.starts_with("BASH")
        || name.starts_with("COMP_")
        || name.starts_with("READLINE_")
}
