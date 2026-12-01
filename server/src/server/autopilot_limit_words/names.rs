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
const SHELLS: [&str; 22] = [
    "bash",
    "sh",
    "zsh",
    "dash",
    "ksh",
    "ash",
    "fish",
    "pwsh",
    "powershell",
    "csh",
    "tcsh",
    "mksh",
    "pdksh",
    "oksh",
    "yash",
    "rbash",
    "rksh",
    "rzsh",
    "hush",
    "elvish",
    "nu",
    "xonsh",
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

/// The program a word names: its last path part, without `.exe` however it is cased. A shell,
/// an interpreter or a program the rules judge by its words is the same program under a
/// version in its name (`python3.13`, `perl5.34`, `bash-5.2`) and under the `g` Homebrew puts
/// before the GNU tools (`gsed`, `gtimeout`), so it is named without them.
pub(in crate::server) fn program(word: &str) -> &str {
    let name = word.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = match name.len().checked_sub(4) {
        Some(cut) if name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".exe") => {
            &name[..cut]
        }
        _ => name,
    };
    // (`python3` is a name of its own; only what ends in a version is looked up.)
    let plain = name
        .trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
        .trim_end_matches(['-', '_']);
    if plain.len() < name.len() && !is_family(name) && is_family(plain) {
        return plain;
    }
    match name.strip_prefix(['g', 'G']) {
        Some(rest)
            if GNU_PREFIXED
                .iter()
                .any(|tool| tool.eq_ignore_ascii_case(rest)) =>
        {
            rest
        }
        _ => name,
    }
}

/// Whether a name is one that is known under versions of itself too.
fn is_family(name: &str) -> bool {
    let named = |table: &[&str]| table.iter().any(|known| known.eq_ignore_ascii_case(name));
    named(&SHELLS) || named(&INTERPRETERS) || named(&VERSIONED)
}

/// Programs the rules judge by their words that are installed under a version too.
const VERSIONED: [&str; 12] = [
    "awk", "gawk", "mawk", "nawk", "sed", "git", "gh", "tar", "find", "xargs", "env", "sudo",
];

/// The GNU tools Homebrew installs with a `g` before their names.
const GNU_PREFIXED: [&str; 31] = [
    "sed", "tar", "find", "xargs", "cp", "mv", "rm", "ln", "tee", "touch", "mkdir", "install",
    "sort", "dd", "chmod", "chown", "chgrp", "rmdir", "shred", "unlink", "truncate", "timeout",
    "env", "nohup", "nice", "stdbuf", "chroot", "cat", "head", "tail", "uniq",
];

/// Programs that run a program written in their own language.
const INTERPRETERS: [&str; 44] = [
    "python",
    "python3",
    "pypy",
    "pypy3",
    "node",
    "nodejs",
    "ruby",
    "jruby",
    "perl",
    "php",
    "bun",
    "deno",
    "lua",
    "luajit",
    "rscript",
    "tsx",
    "ts-node",
    "osascript",
    "tclsh",
    "wish",
    "julia",
    "guile",
    "racket",
    "ghci",
    "runghc",
    "irb",
    "jshell",
    "scala",
    "groovy",
    "sbcl",
    "clisp",
    "ocaml",
    "erl",
    "escript",
    "elixir",
    "iex",
    "swift",
    "dart",
    "octave",
    "gnuplot",
    "r",
    "janet",
    "nim",
    "zx",
];

/// Programs that take commands from what they are given to read whatever their words name:
/// `sqlite3 db` reads its dot-commands (`.shell`), `m4` its macros (`syscmd`), `psql` its
/// backslash commands, `ed` and `ftp` their `!`.
const COMMAND_READERS: [&str; 21] = [
    "m4", "sqlite3", "sqlite", "psql", "mysql", "mariadb", "ftp", "sftp", "lftp", "telnet", "dc",
    "ed", "ex", "vi", "vim", "nvim", "mail", "mailx", "nc", "ncat", "socat",
];

/// Whether a word names a shell, an interpreter or a program that takes commands from what it
/// is given to read.
pub(in crate::server) fn reads_programs(word: &str) -> bool {
    let name = program(word).to_ascii_lowercase();
    let name = name.as_str();
    SHELLS.contains(&name) || INTERPRETERS.contains(&name) || COMMAND_READERS.contains(&name)
}

/// Whether a path names what a program is given to read, not a file: `/dev/stdin`, `/dev/fd/0`,
/// `/proc/self/fd/0`, the terminal. A program told to run such a "file" reads its program.
fn names_input(path: &str) -> bool {
    let lower = path.to_ascii_lowercase().replace('\\', "/");
    let parts: Vec<&str> = lower
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    parts.windows(2).any(|pair| {
        (pair[0] == "dev" && matches!(pair[1], "stdin" | "fd" | "tty" | "pts" | "console"))
            || (pair[0] == "proc" && parts.contains(&"fd"))
    })
}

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
    if COMMAND_READERS.contains(&name.as_str()) {
        // Handed its commands as words, a database's own program runs those and reads
        // nothing: `sqlite3 db 'select 1'`, `psql -c '…'`, `mysql -e '…'`.
        let after = &words[1..];
        let written = !after.iter().any(|word| word.expands);
        let has = |options: &[&str]| {
            after
                .iter()
                .any(|word| options.contains(&word.text.as_str()))
        };
        return !(written
            && match name.as_str() {
                "sqlite3" | "sqlite" => {
                    after
                        .iter()
                        .filter(|word| !word.text.starts_with('-'))
                        .count()
                        >= 2
                }
                "psql" => has(&["-c", "--command", "-f", "--file", "-l", "--list"]),
                "mysql" | "mariadb" => has(&["-e", "--execute"]),
                _ => false,
            });
    }
    let shell = SHELLS.contains(&name.as_str());
    if !shell && !INTERPRETERS.contains(&name.as_str()) {
        return false;
    }
    !input_is_data(&name, shell, &words[1..])
}

/// Whether such a command reads its program whatever the shell fills in: no word of it is one
/// the shell may change. Inside a loop or a `$(…)` it then reads what the command around it
/// is given, which may stand later in the text.
pub(super) fn surely_reads_its_program(words: &[super::reader::Word]) -> bool {
    runs_what_it_reads(words) && !words.iter().skip(1).any(|word| word.expands)
}

/// Whether the words after a shell or an interpreter name its program, so what it reads is
/// only data to that program.
fn input_is_data(name: &str, shell: bool, after: &[super::reader::Word]) -> bool {
    let letters = |text: &str, known: &str| {
        text.len() >= 2 && !text.starts_with("--") && text[1..].chars().all(|c| known.contains(c))
    };
    let mut valued = false;
    for (at, word) in after.iter().enumerate() {
        // A word the shell fills in may be any option.
        if word.expands {
            return false;
        }
        // The value of the option before it.
        if std::mem::take(&mut valued) {
            continue;
        }
        let text = word.text.as_str();
        let code_follows = after.get(at + 1).is_some();
        if !text.starts_with('-') {
            // A file to run, or a command of its own (`bun run`, `deno task`); not what it
            // is given to read under a file's name.
            return !names_input(text);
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
                // A warning filter or a switch of its own, attached or as the next word.
                if text.starts_with("-W") || text.starts_with("-X") {
                    valued = text.len() == 2;
                    continue;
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
/// editor a program starts, where its settings lie, what an interpreter loads before the
/// program it is given. One set in the text changes what the same words mean, so a command line
/// that sets one is not read. Every name bash itself gives a meaning is among them (its manual's
/// Shell Variables): some it works out as arithmetic when they are set (`OPTIND`, `HISTCMD`),
/// which runs a `$(…)` held in single quotes, and the locale ones change how it reads the
/// lines after.
pub(super) fn protected_name(name: &str) -> bool {
    const NAMES: [&str; 124] = [
        // The shell's own.
        "HOME",
        "PATH",
        "IFS",
        "ENV",
        "CDPATH",
        "SHELLOPTS",
        "PS0",
        "PS1",
        "PS2",
        "PS3",
        "PS4",
        "PROMPT_COMMAND",
        "PROMPT_DIRTRIM",
        "GLOBIGNORE",
        "GLOBSORT",
        "ZDOTDIR",
        "SHELL",
        "POSIXLY_CORRECT",
        "EXECIGNORE",
        "OPTIND",
        "OPTARG",
        "OPTERR",
        "HISTCMD",
        "HISTFILE",
        "HISTFILESIZE",
        "HISTSIZE",
        "HISTCONTROL",
        "HISTIGNORE",
        "HISTTIMEFORMAT",
        "histchars",
        "FCEDIT",
        "RANDOM",
        "SRANDOM",
        "SECONDS",
        "LINENO",
        "EPOCHSECONDS",
        "EPOCHREALTIME",
        "FUNCNAME",
        "FUNCNEST",
        "GROUPS",
        "PPID",
        "UID",
        "EUID",
        "SHLVL",
        "TMOUT",
        "MAIL",
        "MAILPATH",
        "MAILCHECK",
        "PIPESTATUS",
        "DIRSTACK",
        "COPROC",
        "MAPFILE",
        "REPLY",
        "PWD",
        "OLDPWD",
        "CHILD_MAX",
        "COLUMNS",
        "LINES",
        "EMACS",
        "INSIDE_EMACS",
        "FIGNORE",
        "HOSTFILE",
        "HOSTNAME",
        "HOSTTYPE",
        "MACHTYPE",
        "OSTYPE",
        "IGNOREEOF",
        "INPUTRC",
        "TIMEFORMAT",
        "TMPDIR",
        "auto_resume",
        "LANG",
        "LANGUAGE",
        "_",
        // Pagers, editors and what the programs the rules know read for themselves.
        "PAGER",
        "MANPAGER",
        "EDITOR",
        "VISUAL",
        "BROWSER",
        "LESS",
        "LESSOPEN",
        "LESSCLOSE",
        "LESSKEY",
        "LESSKEYIN",
        "LESSKEY_CONTENT",
        "RIPGREP_CONFIG_PATH",
        "CURL_HOME",
        "WGETRC",
        "SYSTEM_WGETRC",
        "SSLKEYLOGFILE",
        "TAR_OPTIONS",
        "SIMPLE_BACKUP_SUFFIX",
        "VERSION_CONTROL",
        "XDG_CONFIG_HOME",
        "SSH_ASKPASS",
        "RSYNC_RSH",
        "AWKPATH",
        "AWKLIBPATH",
        "EXINIT",
        "VIMINIT",
        "MYVIMRC",
        // What an interpreter or a build tool loads or runs before what it is given.
        "RUSTUP_HOME",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "RUSTDOC",
        "RUSTFLAGS",
        "RUSTDOCFLAGS",
        "GOFLAGS",
        "GOROOT",
        "JAVA_TOOL_OPTIONS",
        "_JAVA_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "CLASSPATH",
        "GEM_HOME",
        "GEM_PATH",
        "BUNDLE_GEMFILE",
        "PHPRC",
        "PHP_INI_SCAN_DIR",
        "TCLLIBPATH",
        "R_PROFILE",
        "R_PROFILE_USER",
        "R_ENVIRON",
        "R_ENVIRON_USER",
    ];
    // Names under a protected start that change only what is printed or where a build's own
    // files go.
    const PLAIN: [&str; 36] = [
        "GH_NO_HINTS",
        "GH_PROMPT_DISABLED",
        "GH_NO_UPDATE_NOTIFIER",
        "GH_NO_EXTENSION_UPDATE_NOTIFIER",
        "GH_SPINNER_DISABLED",
        "GH_MDWIDTH",
        "GH_FORCE_TTY",
        "CARGO_TARGET_DIR",
        "CARGO_INCREMENTAL",
        "CARGO_TERM_COLOR",
        "CARGO_TERM_QUIET",
        "CARGO_TERM_VERBOSE",
        "CARGO_TERM_PROGRESS_WHEN",
        "CARGO_NET_OFFLINE",
        "CARGO_BUILD_JOBS",
        "CARGO_HTTP_TIMEOUT",
        "PYTHONUNBUFFERED",
        "PYTHONDONTWRITEBYTECODE",
        "PYTHONIOENCODING",
        "PYTHONUTF8",
        "PYTHONHASHSEED",
        "PYTHONFAULTHANDLER",
        "PYTHONTRACEMALLOC",
        "NODE_ENV",
        "NODE_NO_WARNINGS",
        "NODE_DISABLE_COLORS",
        "NODE_DEBUG",
        "RUBY_THREAD_VM_STACK_SIZE",
        "PERL_BADLANG",
        "PERL_UNICODE",
        // A program's own path kept in a variable of the user's.
        "PYTHON",
        "RUBY",
        "RUBY_VERSION",
        "RUBY_ENGINE",
        "RUBY_ROOT",
        "PERL",
    ];
    const STARTS: [&str; 20] = [
        "GIT_",
        "GH_",
        "LD_",
        "DYLD_",
        "BASH",
        "COMP_",
        "COMPREPLY",
        "READLINE_",
        "LC_",
        "NPM_CONFIG_",
        "npm_config_",
        "CARGO_",
        "PYTHON",
        "RUBY",
        "NODE_",
        "PERL",
        "LUA_",
        "DENO_",
        "BUN_",
        "TCL_",
    ];
    NAMES.contains(&name)
        || (STARTS.iter().any(|start| name.starts_with(start)) && !PLAIN.contains(&name))
}

/// [`protected_name`] for a name set to a value: the locale names set to the plain or a UTF-8
/// locale change nothing in how the shell reads the lines after (`LC_ALL=C sort`).
pub(super) fn protected_setting(name: &str, value: &str) -> bool {
    let locale = name == "LANG" || name.starts_with("LC_");
    let plain = matches!(
        value,
        "C" | "POSIX" | "C.UTF-8" | "C.utf8" | "en_US.UTF-8" | "en_US.utf8"
    );
    protected_name(name) && !(locale && plain)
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
        | "getopts" | "let" | "unset" | "hash" | "bind" | "complete" | "compgen" | "compopt"
        | "coproc" => true,
        // The shell's own record of commands: `history -w file` writes it, `fc` runs from it.
        "history" | "fc" => true,
        // `test -v 'a[$(…)]'` works the list's index out, which runs what it holds; `-R` and
        // `wait -p NAME` read a name the same way.
        // A word the shell fills in may be that `-v`: one outside quotes, one that starts
        // with a `-`, or one followed by anything but a comparison or the end.
        "test" | "[" => after.iter().enumerate().any(|(at, word)| {
            const COMPARES: [&str; 17] = [
                "=", "==", "!=", "-eq", "-ne", "-lt", "-le", "-gt", "-ge", "-nt", "-ot", "-ef",
                "<", ">", "-a", "-o", "]",
            ];
            matches!(word.text.as_str(), "-v" | "-R")
                || (word.expands && word.text.starts_with('-'))
                || (word.starts_open
                    && (word.splits
                        || after.get(at + 1).is_some_and(|next| {
                            next.expands || !COMPARES.contains(&next.text.as_str())
                        })))
        }),
        "wait" => after
            .iter()
            .any(|word| word.text.starts_with("-p") || word.starts_open),
        // `printf -v NAME` sets a variable; a first word the shell fills in may be `-v`.
        "printf" => {
            after.iter().any(|word| word.text.starts_with("-v"))
                || after.first().is_some_and(|word| word.starts_open)
        }
        // A function, a name that stands for another, a value worked out as arithmetic (which
        // runs the `$(…)` it holds, from single quotes too), a list. Or a name the shell fills
        // in (`export "$NAME"=x`, `export H$(…)=x`).
        _ if declares => after.iter().any(|word| {
            word.text.starts_with(['-', '+']) && word.text.contains(['f', 'n', 'i', 'a', 'A'])
                || word.name_open
                // `NAME[…]=value`: the index is worked out, which runs what it holds.
                || word.text.split('=').next().is_some_and(|name| name.contains('['))
                || (word.expands && assignment(&word.text).is_none())
        }),
        _ => false,
    };
    if barred {
        return Some(Unread::Eval);
    }
    // Set before a program (also through `env`), alone, or by a builtin that declares.
    let sets = |word: &super::reader::Word| {
        assignment(&word.text).is_some_and(|(variable, _, value)| {
            protected_setting(variable, value) || (word.expands && protected_name(variable))
        })
    };
    let before = &words[..at.min(words.len())];
    if before.iter().any(sets) || (declares && after.iter().any(sets)) {
        return Some(Unread::Setting);
    }
    // A value that holds a list's index with a `$(…)` or a backtick in it as text: a name bash
    // works out as arithmetic runs it when it is set.
    let indexed = |word: &super::reader::Word| {
        assignment(&word.text).is_some_and(|(_, _, value)| {
            value.contains('[') && (value.contains("$(") || value.contains('`'))
        })
    };
    if words.iter().any(indexed) {
        return Some(Unread::Expansion);
    }
    // A name the shell fills in, set before a program or handed to `env` or `sudo`.
    if before
        .iter()
        .any(|word| word.name_open && word.text.contains('='))
    {
        return Some(Unread::Setting);
    }
    // A loop sets its variable to each word in turn.
    let looped = first
        .filter(|at| words[*at].text == "for")
        .and_then(|at| words.get(at + 1));
    if looped.is_some_and(|word| word.expands || protected_name(&word.text)) {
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
