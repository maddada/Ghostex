//! The programs that run another program (`sudo`, `env`, `xargs`, `timeout`) and their own
//! options: where the program they run stands, and what they change for it.
//!
//! CDXC:Autopilot 2026-11-30 WHY:
//! A rule that looks at "the program" of `env -u NAME npm login` or `env -C.git tee config` has to know which words are the wrapper's own. Each wrapper's options are listed here with whether they take a value, alone or among other letters (`-iC dir`, `-C.git`, `--chdir=dir`); one that is not listed means the reader cannot tell where the program stands, and the command waits for the user instead of being guessed at.

use super::reader::{assignment, program, Word};

/// What stands before a command's program.
#[derive(Debug, Default)]
pub(in crate::server) struct Head {
    /// Where the program stands; the number of words when there is none.
    pub at: usize,
    /// Every word before it was understood.
    pub sure: bool,
    /// A program that runs another stands before it.
    pub wrapped: bool,
    /// `xargs` hands it more words than the text shows.
    pub fed: bool,
    /// The folder `env -C` or `sudo -D` runs it in, and whether the shell may change that word.
    pub chdir: Option<(String, bool)>,
    /// The texts `env -S` splits into the command to run.
    pub split: Vec<String>,
}

/// Programs that run the command that follows their own options.
pub(in crate::server) const WRAPPERS: [&str; 13] = [
    "sudo", "doas", "env", "command", "exec", "builtin", "nohup", "time", "nice", "ionice",
    "timeout", "stdbuf", "xargs",
];

/// Words a compound command puts before a command's program.
pub(in crate::server) const BEFORE: [&str; 9] = [
    "then", "do", "else", "elif", "if", "while", "until", "!", "{",
];

/// A wrapper's own options: the letters that stand alone, the letters that take a value (the
/// rest of the word or the next word), the letters whose value can only be attached, and the
/// same for its long options.
struct Options {
    flags: &'static str,
    valued: &'static str,
    attached: &'static str,
    long_flags: &'static [&'static str],
    long_valued: &'static [&'static str],
}

fn options(wrapper: &str) -> Options {
    let (flags, valued, attached, long_flags, long_valued): (&str, &str, &str, &[&str], &[&str]) =
        match wrapper {
            "env" => (
                "i0v",
                "uCSa",
                "",
                &["--ignore-environment", "--null", "--debug"],
                &["--unset", "--chdir", "--split-string", "--argv0"],
            ),
            "sudo" => (
                // Not `-e` (it edits the files it is given), `-R` (another root folder), nor `-s`
                // and `-i`: they start a shell, which runs the words after them joined into
                // one command line, or what it is given to read.
                "AbEHKklnPSVv",
                "CDghprTtUu",
                "",
                &[
                    "--non-interactive",
                    "--stdin",
                    "--set-home",
                    "--background",
                    "--reset-timestamp",
                    "--preserve-env",
                    "--askpass",
                ],
                &[
                    "--user",
                    "--group",
                    "--host",
                    "--prompt",
                    "--chdir",
                    "--role",
                    "--type",
                    "--close-from",
                    "--other-user",
                    "--command-timeout",
                    "--preserve-env",
                ],
            ),
            // (Not `-s`: a shell.)
            "doas" => ("nL", "Cu", "", &[], &[]),
            "command" => ("pvV", "", "", &[], &[]),
            "exec" => ("cl", "a", "", &[], &[]),
            // Not `-o` or `--output`: the file its report is written to.
            "time" => (
                "pv",
                "f",
                "",
                &["--portability", "--verbose"],
                &["--format"],
            ),
            "nice" => ("0123456789", "n", "", &[], &["--adjustment"]),
            "ionice" => ("t", "cnpPu", "", &[], &["--class", "--classdata", "--pid"]),
            "timeout" => (
                "v",
                "ks",
                "",
                &["--foreground", "--preserve-status", "--verbose"],
                &["--kill-after", "--signal"],
            ),
            "stdbuf" => ("", "ioe", "", &[], &["--input", "--output", "--error"]),
            "xargs" => (
                "0rtpxo",
                "IELnPsdaJRS",
                "iel",
                &[
                    "--null",
                    "--no-run-if-empty",
                    "--verbose",
                    "--interactive",
                    "--exit",
                    "--open-tty",
                ],
                &[
                    "--max-args",
                    "--max-procs",
                    "--delimiter",
                    "--eof",
                    "--max-lines",
                    "--max-chars",
                    "--arg-file",
                    "--replace",
                ],
            ),
            _ => ("", "", "", &[], &[]),
        };
    Options {
        flags,
        valued,
        attached,
        long_flags,
        long_valued,
    }
}

/// One option read off a command line.
pub(in crate::server) enum Read<'a> {
    /// Stands alone (`-i`, `--null`).
    Flag,
    /// Takes a value: the option's letter or long name, the value, and whether the value is the
    /// next word.
    Valued(&'a str, &'a str, bool),
    /// Not one the reader knows for this program.
    Unknown,
}

/// The options one word holds: `--name`, `--name=value`, or letters in a row, the last of which
/// may take the rest of the word or the next word as its value. `next` is the word after it.
pub(in crate::server) fn word_options<'a>(
    text: &'a str,
    next: Option<&'a str>,
    flags: &str,
    valued: &str,
    attached: &str,
    long_flags: &[&str],
    long_valued: &[&str],
) -> Vec<Read<'a>> {
    if text.starts_with("--") {
        let (name, value) = match text.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (text, None),
        };
        return match value {
            Some(value) if long_valued.contains(&name) => vec![Read::Valued(name, value, false)],
            None if long_valued.contains(&name) && !long_flags.contains(&name) => match next {
                Some(next) => vec![Read::Valued(name, next, true)],
                None => vec![Read::Unknown],
            },
            None if long_flags.contains(&name) => vec![Read::Flag],
            _ => vec![Read::Unknown],
        };
    }
    let letters = &text[1..];
    let mut read = Vec::new();
    for (at, letter) in letters.char_indices() {
        let name = &letters[at..at + letter.len_utf8()];
        let rest = &letters[at + letter.len_utf8()..];
        if flags.contains(letter) {
            read.push(Read::Flag);
        } else if attached.contains(letter) {
            read.push(Read::Valued(name, rest, false));
            break;
        } else if valued.contains(letter) {
            match (rest.is_empty(), next) {
                (false, _) => read.push(Read::Valued(name, rest, false)),
                (true, Some(next)) => read.push(Read::Valued(name, next, true)),
                (true, None) => read.push(Read::Unknown),
            }
            break;
        } else {
            read.push(Read::Unknown);
            break;
        }
    }
    read
}

/// Reads the words before a command's program: the variables set for it, the words a compound
/// command puts first, and the programs that run another with their own options and those
/// options' values. Words are taken as written, not lowercased: `-C` and `-c` differ.
pub(in crate::server) fn head(words: &[Word]) -> Head {
    let mut head = Head {
        sure: true,
        ..Head::default()
    };
    let mut wrapper = String::new();
    // `timeout` takes how long before the program.
    let mut takes_time = false;
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let text = word.text.as_str();
        let name = program(text).to_ascii_lowercase();
        if text == "-" && wrapper == "env" {
            // `env -`: an empty environment.
        } else if text.len() > 1 && text.starts_with('-') && !wrapper.is_empty() {
            if text == "--" {
                at += 1;
                continue;
            }
            // An option the shell may change is not known.
            head.sure &= !word.expands;
            let spec = options(&wrapper);
            let next = words.get(at + 1);
            let read = word_options(
                text,
                next.map(|next| next.text.as_str()),
                spec.flags,
                spec.valued,
                spec.attached,
                spec.long_flags,
                spec.long_valued,
            );
            for option in read {
                match option {
                    Read::Flag => {}
                    Read::Unknown => head.sure = false,
                    Read::Valued(option, value, is_next) => {
                        let value_expands = if is_next {
                            next.is_some_and(|next| next.expands)
                        } else {
                            word.expands
                        };
                        let chdir = matches!((wrapper.as_str(), option), ("env", "C" | "--chdir"))
                            || matches!((wrapper.as_str(), option), ("sudo", "D" | "--chdir"))
                            || matches!((wrapper.as_str(), option), ("doas", "C"));
                        if chdir {
                            // A second folder is entered from the first: not followed.
                            head.sure &= head.chdir.is_none();
                            head.chdir = Some((value.to_string(), value_expands));
                        }
                        if wrapper == "env" && matches!(option, "S" | "--split-string") {
                            // What it splits into a command joins the words after it: not
                            // followed.
                            head.split.push(value.to_string());
                            head.sure = false;
                        }
                        at += usize::from(is_next);
                    }
                }
            }
        } else if WRAPPERS.contains(&name.as_str()) {
            head.wrapped = true;
            head.fed |= name == "xargs";
            takes_time = name == "timeout";
            wrapper = name;
        } else if BEFORE.contains(&text) {
            wrapper.clear();
        } else if assignment(text).is_some() && matches!(wrapper.as_str(), "" | "env" | "sudo") {
        } else if takes_time {
            // How long: one word, whatever it looks like (`30`, `.5s`, `inf`).
            head.sure &= !word.expands;
            takes_time = false;
        } else {
            break;
        }
        at += 1;
    }
    // What `env -S` is given is the command, or its start.
    head.at = at.min(words.len());
    head
}
