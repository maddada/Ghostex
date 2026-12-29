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
    pub(super) screenshot_folder: Option<String>,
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
    if words.first().is_some_and(|word| word == "visual") {
        return matches!(last.as_str(), "--help" | "-h")
            && (words.len() == 1
                || words.len() == 2
                    && matches!(
                        words[1].as_str(),
                        "check" | "build" | "guide" | "boost" | "boosts"
                    ));
    }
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
pub(super) fn exact_rule(command: &Command) -> String {
    use sha2::{Digest, Sha256};
    let text = serde_json::to_string(&(&command.args, &command.stdin)).unwrap_or_default();
    format!("exact:{}", hex::encode(Sha256::digest(text.as_bytes())))
}

#[cfg(unix)]
fn screenshot_ask(command: &Command, own_server: &str, project: &std::path::Path) -> Option<Ask> {
    let [verb, action, args @ ..] = command.args.as_slice() else {
        return None;
    };
    if verb != "visual" || action != "check" {
        return None;
    }
    let index = 2 + crate::ghostex_cli::check_output(args)?;
    let mut check = command.args.clone();
    let out = check.remove(index);
    check.remove(index - 1);
    if !runs_quietly(&check, own_server) {
        return None;
    }
    let (folder, identity) = super::screenshot::scope(project, &out)?;
    // Keep the source, options, stdin and flag position in the rule.
    let mut scoped = command.clone();
    scoped.args[index] = folder.clone();
    Some(Ask {
        asks: "save new PNG screenshots".into(),
        covers: format!("Always allow covers this same check with new PNG names in {folder} only, from every chat in this project."),
        rule: format!("png:{identity}:{}", exact_rule(&scoped)),
        screenshot_folder: Some(identity),
    })
}

pub(super) fn decide(command: &Command, own_server: &str, _project: &std::path::Path) -> Decision {
    if runs_quietly(&command.args, own_server) {
        return Decision::Run;
    }
    #[cfg(unix)]
    if let Some(ask) = screenshot_ask(command, own_server, _project) {
        return Decision::Ask(ask);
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
            screenshot_folder: None,
            rule: format!("command:{}", reach.command.join(" ")),
        },
        None => Ask {
            asks: reach
                .map_or("run this Ghostex command", |reach| reach.asks)
                .to_string(),
            covers: "Always allow covers exactly this command, from every chat in this project."
                .to_string(),
            screenshot_folder: None,
            rule: exact_rule(command),
        },
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::ghostex_tools::argv::command_of;
    use serde_json::json;

    fn check(args: &[&str]) -> Command {
        let mut words = vec!["visual", "check"];
        words.extend_from_slice(args);
        command_of("ghostex", json!({"args": words}).as_object().unwrap()).unwrap()
    }

    #[test]
    fn check_help_and_read_only_need_no_card() {
        assert_eq!(
            decide(
                &check(&["page.html", "--width", "1440"]),
                "S1",
                std::path::Path::new("")
            ),
            Decision::Run
        );
        for help in ["--help", "-h"] {
            assert_eq!(
                decide(&check(&[help]), "S1", std::path::Path::new("")),
                Decision::Run
            );
        }
    }

    #[test]
    fn always_allow_covers_another_screenshot_in_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        let rule = |name: &str| {
            let out = dir.path().join(name);
            let command = check(&[
                "page.html",
                "--width",
                "1440",
                "--out",
                out.to_str().unwrap(),
            ]);
            let Decision::Ask(ask) = decide(&command, "S1", dir.path()) else {
                panic!("first write needs consent")
            };
            ask.rule
        };
        assert_eq!(rule("first.png"), rule("second.png"));
        assert_ne!(rule("first.png"), rule("other.txt"));
        std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
        assert_ne!(rule("first.png"), rule("elsewhere/next.png"));
        let Decision::Ask(relative) = decide(
            &check(&["page.html", "--width", "1440", "--out", "relative.png"]),
            "S1",
            dir.path(),
        ) else {
            panic!()
        };
        assert_eq!(rule("first.png"), relative.rule);
        let paths = crate::paths::get_gxserver_paths(Some(dir.path().into()));
        let first = check(&["page.html", "--width", "1440", "--out", "first.png"]);
        super::super::rules::allow(&paths, "P1", &rule("first.png"), &first).unwrap();
        let saved = super::super::rules::load(&paths, "P1");
        assert_eq!(saved[0].rule, rule("second.png"));
        assert!(super::super::rules::load(&paths, "P2").is_empty());
        for args in [
            vec!["other.html", "--width", "1440", "--out", "second.png"],
            vec!["page.html", "--width", "900", "--out", "second.png"],
            vec!["page.html", "--out", "first.png", "--out", "second.png"],
            vec!["page.html", "--out", "../second.png"],
            vec!["page.html", "--out", "second.png", "--help"],
            vec!["page.html", "--out", "second.png", "--unknown"],
        ] {
            let Decision::Ask(ask) = decide(&check(&args), "S1", dir.path()) else {
                panic!("unexpected quiet command")
            };
            assert_ne!(ask.rule, saved[0].rule);
        }
    }
}
