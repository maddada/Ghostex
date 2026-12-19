//! What happens to a command line an agent's tool call stands for: it runs, the user is asked
//! first, or it is refused.

use super::argv::Command;
use super::quiet::{quiet_for, Reaches, REACHES};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Run,
    Ask(Ask),
}

/// What the card asks, and what its Always allow covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ask {
    /// "Allow this agent to <asks>?"
    pub(super) asks: String,
    /// The sentence under the question.
    pub(super) covers: String,
    /// The rule Always allow saves, and that lets the same thing run later.
    pub(super) rule: String,
}

/// A command's words after its name, read the way the CLI's parsers read them.
struct Tail<'a> {
    words: Vec<&'a str>,
    /// The values given to flags.
    values: Vec<&'a str>,
}

impl Tail<'_> {
    /// Whether any part of it names a session on another computer.
    fn goes_elsewhere(&self, own_server: &str) -> bool {
        self.words.iter().chain(&self.values).any(|text| {
            let text = text.trim();
            crate::ghostex_cli::rpc::is_gxserver_global_session_ref(text)
                && text.split(':').next() != Some(own_server)
        })
    }
}

/// `args` split into flags and words, or `None` when a flag is not one of `known` or could be read
/// in two ways. The CLI's parsers differ (ghostex_cli/args.rs, agents/arguments.rs, visual.rs), so
/// only what all of them read the same passes.
fn tail<'a>(args: &'a [String], known: &[(&'static str, bool)]) -> Option<Tail<'a>> {
    let mut read = Tail {
        words: Vec::new(),
        values: Vec::new(),
    };
    let mut args = args.iter().map(String::as_str).peekable();
    let mut only_words = false;
    while let Some(arg) = args.next() {
        if only_words {
            // Some verbs look for a repeated flag in every argument, after `--` too.
            if arg.starts_with("--") {
                return None;
            }
            read.words.push(arg);
        } else if arg == "--" {
            only_words = true;
        } else if let Some(body) = arg.strip_prefix("--") {
            let (name, inline) = match body.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (body, None),
            };
            let (_, takes_value) = known.iter().find(|(known, _)| *known == name)?;
            read.values.extend(match inline {
                None if *takes_value => args.next_if(|next| !next.starts_with("--")),
                inline => inline,
            });
        } else if arg.len() > 1 && arg.starts_with('-') {
            return None;
        } else {
            read.words.push(arg);
        }
    }
    Some(read)
}

/// `ghostex --help`, and `ghostex <command> --help` for the commands that only print it.
fn is_help(args: &[String]) -> bool {
    let Some((last, words)) = args.split_last() else {
        return false;
    };
    matches!(last.as_str(), "--help" | "-h")
        && words.len() <= 3
        && words.iter().all(|word| {
            !word.starts_with('-') && word.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        })
        && words
            .first()
            .is_none_or(|command| crate::ghostex_cli::only_prints_help(command))
}

fn runs_quietly(args: &[String], own_server: &str) -> bool {
    if is_help(args) {
        return true;
    }
    let Some(quiet) = quiet_for(args) else {
        return false;
    };
    let Some(read) = tail(&args[quiet.command.len()..], &quiet.flags) else {
        return false;
    };
    read.words.len() <= quiet.words
        && (quiet.only.is_empty()
            || read
                .words
                .first()
                .is_none_or(|first| quiet.only.contains(first)))
        && !read.goes_elsewhere(own_server)
}

/// The command among [`REACHES`] that `args` is, when its Always allow would cover it.
fn reaches(args: &[String]) -> Option<&'static Reaches> {
    REACHES.iter().find(|reach| {
        reach.command.len() <= args.len()
            && reach
                .command
                .iter()
                .zip(args)
                .all(|(word, arg)| word == arg)
    })
}

/// Who `agents send` sends to, when the command reads only one way: its first word, never a value
/// given to one of its flags.
pub(super) fn send_goes_to(args: &[String]) -> Option<&str> {
    let send = reaches(args).filter(|reach| reach.command == ["agents", "send"])?;
    tail(&args[send.command.len()..], send.flags)?
        .words
        .first()
        .copied()
}

/// The rule for exactly this command, its standard input included.
fn exact_rule(command: &Command) -> String {
    use sha2::{Digest, Sha256};
    let text = serde_json::to_string(&(&command.args, &command.stdin)).unwrap_or_default();
    format!("exact:{}", hex::encode(Sha256::digest(text.as_bytes())))
}

pub(super) fn decide(command: &Command, own_server: &str) -> Decision {
    if runs_quietly(&command.args, own_server) {
        return Decision::Run;
    }
    let reach = reaches(&command.args);
    let covered = reach.filter(|reach| {
        tail(&command.args[reach.command.len()..], reach.flags)
            .is_some_and(|read| read.words.len() <= reach.words && !read.goes_elsewhere(own_server))
    });
    Decision::Ask(match covered {
        Some(reach) => Ask {
            asks: reach.asks.to_string(),
            covers: format!(
                "Always allow covers {}, from every chat in this project.",
                reach.covers
            ),
            rule: format!("command:{}", reach.command.join(" ")),
        },
        None => Ask {
            asks: reach
                .map_or("run this Ghostex command", |reach| reach.asks)
                .to_string(),
            covers: "Always allow covers exactly this command, from every chat in this project."
                .to_string(),
            rule: exact_rule(command),
        },
    })
}
