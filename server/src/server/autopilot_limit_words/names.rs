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
/// (`-lc`, `-ce`, `-xec`), `--command`, and PowerShell's `-Command` shortened to three letters
/// or more. The letters are read as written: `-C` is another option (`noclobber`).
pub(super) fn is_command_flag(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower == "--command"
        || (lower.len() >= 4 && "-command".starts_with(&lower))
        || (text.starts_with('-')
            && !text.starts_with("--")
            && text.len() >= 2
            && text[1..].chars().all(|c| c.is_ascii_alphabetic())
            && text.contains('c'))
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

/// Whether a command whose program stands at `words[0]` is a shell or an interpreter that may
/// take the program to run from what it is given to read. It does not only when its words are
/// a shape read in full: its code after a flag for code, or a file named to run, with nothing
/// before either but options known to take no value. Anything else may read its program
/// (`bash`, `sh -s`, `sh -C`, `bash -o errexit`, `python3 -`, `python3 -W ignore`).
pub(super) fn runs_what_it_reads(words: &[super::reader::Word]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    let name = program(&first.text).to_ascii_lowercase();
    let shell = SHELLS.contains(&name.as_str());
    if !shell && !INTERPRETERS.contains(&name.as_str()) {
        return false;
    }
    !input_is_data(&name, shell, &words[1..])
}

/// Whether the words after a shell or an interpreter name its program, so what it reads is
/// only data to that program.
fn input_is_data(name: &str, shell: bool, after: &[super::reader::Word]) -> bool {
    let letters = |text: &str, known: &str| {
        text.len() >= 2 && !text.starts_with("--") && text[1..].chars().all(|c| known.contains(c))
    };
    for (at, word) in after.iter().enumerate() {
        // A word the shell fills in may be any option.
        if word.expands {
            return false;
        }
        let text = word.text.as_str();
        let code_follows = after.get(at + 1).is_some();
        if !text.starts_with('-') {
            // A file to run, or a command of its own (`bun run`, `deno task`).
            return true;
        }
        if text == "-" {
            return false;
        }
        let lower = text.to_ascii_lowercase();
        if matches!(name, "pwsh" | "powershell") {
            if lower.len() >= 2 && ("-command".starts_with(&lower) || "-file".starts_with(&lower)) {
                return code_follows;
            }
            if matches!(lower.as_str(), "-noprofile" | "-nologo" | "-noninteractive") {
                continue;
            }
            return false;
        }
        if shell {
            if matches!(
                text,
                "--norc" | "--noprofile" | "--login" | "--posix" | "--"
            ) {
                continue;
            }
            // `s` reads the commands from its input; a capital, or a letter with a value
            // (`-o`), is not followed.
            if !letters(text, "ceuxlivfabhmnp") {
                return false;
            }
            if text.contains('c') {
                return code_follows;
            }
            continue;
        }
        let coded = match name {
            "python" | "python3" => {
                if text == "-m" {
                    return code_follows;
                }
                if !letters(text, "IuBEsSOqbc") {
                    return false;
                }
                text.contains('c')
            }
            "perl" | "ruby" => {
                if !letters(text, "neplawE0") {
                    return false;
                }
                text.contains(['e', 'E'])
            }
            "node" | "bun" | "deno" | "tsx" => {
                if !matches!(text, "-e" | "--eval" | "-p" | "--print") {
                    return false;
                }
                true
            }
            "php" => {
                if text != "-r" {
                    return false;
                }
                true
            }
            _ => {
                if text != "-e" {
                    return false;
                }
                true
            }
        };
        if coded {
            return code_follows;
        }
    }
    false
}

/// Names that the shell, git or a program the rules know reads for itself: where the home
/// folder is, where programs are found, how words are split, what runs at start, which pager or
/// editor a program starts, where its settings lie. One set in the text changes what the same
/// words mean, so a command line that sets one is not read.
pub(super) fn protected_name(name: &str) -> bool {
    const NAMES: [&str; 27] = [
        "HOME",
        "PATH",
        "IFS",
        "ENV",
        "BASH_ENV",
        "CDPATH",
        "SHELLOPTS",
        "BASHOPTS",
        "PS4",
        "PROMPT_COMMAND",
        "GLOBIGNORE",
        "ZDOTDIR",
        "PAGER",
        "EDITOR",
        "VISUAL",
        "LESSOPEN",
        "LESSCLOSE",
        "NODE_OPTIONS",
        "PYTHONSTARTUP",
        "PERL5OPT",
        "RUBYOPT",
        "RIPGREP_CONFIG_PATH",
        "CURL_HOME",
        "WGETRC",
        "TAR_OPTIONS",
        "XDG_CONFIG_HOME",
        "SSH_ASKPASS",
    ];
    NAMES.contains(&name)
        || ["GIT_", "LD_", "DYLD_", "BASH_FUNC_"]
            .iter()
            .any(|start| name.starts_with(start))
}

/// What a command holds that the grammar leaves out by its words, not its shape: a builtin
/// that changes what later words run or how they are read, or a protected name set
/// ([`protected_name`]). `first` is its first word that is no assignment, `at` its program past
/// the programs that run another, `name` that program lowercased.
pub(super) fn left_out(
    words: &[super::reader::Word],
    first: Option<usize>,
    at: usize,
    name: &str,
) -> Option<super::unread::Unread> {
    use super::unread::Unread;
    let start = first.unwrap_or(words.len());
    // `builtin`, `exec` and `command` run their words past what the text sets up; `command -v`
    // only says where a program is.
    for (index, word) in words
        .iter()
        .enumerate()
        .take(at.min(words.len()) + 1)
        .skip(start)
    {
        match word.text.as_str() {
            "builtin" | "exec" => return Some(Unread::Eval),
            "command" => {
                let looks_up = words
                    .get(index + 1)
                    .is_some_and(|next| matches!(next.text.as_str(), "-v" | "-V"));
                if !looks_up {
                    return Some(Unread::Eval);
                }
            }
            _ => {}
        }
    }
    let declares = matches!(
        name,
        "export" | "declare" | "typeset" | "local" | "readonly"
    );
    let after = &words[(at + 1).min(words.len())..];
    let barred = match name {
        // A file's commands run here, in this shell, and the text does not show them.
        "source" | "." => true,
        "alias" | "unalias" | "shopt" | "set" | "enable" | "read" | "mapfile" | "readarray"
        | "getopts" | "let" | "unset" | "hash" | "bind" | "complete" | "coproc" => true,
        // `printf -v NAME` sets a variable.
        "printf" => after.iter().any(|word| word.text.starts_with("-v")),
        // A function or a name that stands for another.
        // Or a name the shell fills in (`export "$NAME"=x`).
        _ if declares => after.iter().any(|word| {
            word.text.starts_with('-') && word.text.contains(['f', 'n'])
                || (word.expands && assignment(&word.text).is_none())
        }),
        _ => false,
    };
    if barred {
        return Some(Unread::Eval);
    }
    // Set before a program (also through `env`), alone, or by a builtin that declares.
    let sets = |word: &super::reader::Word| {
        assignment(&word.text).is_some_and(|(variable, _, _)| protected_name(variable))
    };
    let before = &words[..at.min(words.len())];
    if before.iter().any(sets) || (declares && after.iter().any(sets)) {
        return Some(Unread::Setting);
    }
    // `export HOME` and the like hand on a name set some other way: nothing changes.
    None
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
