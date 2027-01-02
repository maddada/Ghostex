//! What happens to a command line an agent's tool call stands for: it runs, the user is asked
//! first, or it is refused.

use super::argv::Command;
use super::quiet::{quiet_for, Reaches, REACHES};
use super::scope::{of_thread, Lookup, START_THREAD_FLAGS};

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
    /// How `ghostex tools allowed` lists a rule that covers more than the command on the card.
    pub(super) family: Option<String>,
    pub(super) screenshot_folder: Option<String>,
}

/// A command's words after its name, read the way the CLI's parsers read them.
struct Tail<'a> {
    words: Vec<&'a str>,
    /// The values given to flags.
    values: Vec<&'a str>,
    /// Each flag in the order given, with its value.
    flags: Vec<(&'static str, Option<&'a str>)>,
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
        flags: Vec::new(),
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
            let (name, takes_value) = known.iter().find(|(known, _)| *known == name)?;
            let value = match inline {
                None if *takes_value => args.next_if(|next| !next.starts_with("--")),
                inline => inline,
            };
            read.values.extend(value);
            read.flags.push((*name, value));
        } else if arg.len() > 1 && arg.starts_with('-') {
            return None;
        } else {
            read.words.push(arg);
        }
    }
    Some(read)
}

/// `ghostex --help`, and `ghostex <command> --help` for the commands that only print it, also with
/// `--all` after it: each of them looks for `--help` before anything else.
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
    let (last, words) = match words.split_last() {
        Some((help, words)) if last == "--all" => (help, words),
        _ => (last, words),
    };
    // `accounts hub` and `accounts use-reset` change things, so only these two of its commands.
    if words.first().is_some_and(|word| word == "accounts") {
        return matches!(last.as_str(), "--help" | "-h")
            && (words.len() == 1 || words.len() == 2 && words[1] == "status");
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

fn runs_quietly(args: &[String], own_server: &str, look: &dyn Lookup) -> bool {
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
        && (quiet.command != ["question", "show"]
            || read
                .words
                .first()
                .is_some_and(|tags| look.own_questions(tags)))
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
fn screenshot_ask(
    command: &Command,
    own_server: &str,
    project: &std::path::Path,
    look: &dyn Lookup,
) -> Option<Ask> {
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
    if !runs_quietly(&check, own_server, look) {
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
        family: None,
        screenshot_folder: Some(identity),
    })
}

/// What an Always allow of `command` covers beyond the command itself: its words, its rule, and how
/// `ghostex tools allowed` lists it.
fn covered(
    reach: &Reaches,
    command: &Command,
    own_server: &str,
    look: &dyn Lookup,
) -> Option<(String, String, String)> {
    let args = &command.args[reach.command.len()..];
    let fits = |read: &Tail| read.words.len() <= reach.words && !read.goes_elsewhere(own_server);
    let rule = format!("command:{}", reach.command.join(" "));
    let listed = format!("ghostex {} …", reach.command.join(" "));
    if tail(args, reach.flags).is_some_and(|read| fits(&read)) {
        return Some((reach.covers.to_string(), rule, listed));
    }
    if reach.command != ["coordinator", "start-thread"] {
        return None;
    }
    let flags: Vec<_> = reach
        .flags
        .iter()
        .chain(START_THREAD_FLAGS)
        .copied()
        .collect();
    let scope = of_thread(&tail(args, &flags).filter(fits)?.flags, look)?;
    if scope.rule.is_empty() {
        // The rule without a scope, so in its words.
        return Some((reach.covers.to_string(), rule, listed));
    }
    let covers = format!("every thread started {}", scope.words);
    let listed = format!("{listed} ({covers})");
    Some((covers, format!("{rule}{}", scope.rule), listed))
}

pub(super) fn decide(
    command: &Command,
    own_server: &str,
    _project: &std::path::Path,
    look: &dyn Lookup,
) -> Decision {
    if runs_quietly(&command.args, own_server, look) {
        return Decision::Run;
    }
    #[cfg(unix)]
    if let Some(ask) = screenshot_ask(command, own_server, _project, look) {
        return Decision::Ask(ask);
    }
    let reach = reaches(&command.args);
    let covered = reach.and_then(|reach| Some((reach, covered(reach, command, own_server, look)?)));
    Decision::Ask(match covered {
        Some((reach, (covers, rule, listed))) => Ask {
            asks: reach.asks.to_string(),
            covers: format!("Always allow covers {covers}, from every chat in this project."),
            screenshot_folder: None,
            family: Some(listed),
            rule,
        },
        None => Ask {
            family: None,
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
    use crate::ghostex_tools::scope::Named;
    use serde_json::json;

    /// A chat whose own question is Q4, on "this" computer, with a few saved accounts.
    struct Made;

    impl Lookup for Made {
        fn own_questions(&self, tags: &str) -> bool {
            tags == "Q4"
        }
        fn computer(&self, case: &str, _work: &str, wanted: &str) -> Option<Option<Named>> {
            let dell = || Named {
                id: "S2".into(),
                name: "dell".into(),
            };
            match (case, wanted) {
                (_, "this" | "S1") | ("", "") => Some(None),
                (_, "dell" | "S2") | ("2", "") => Some(Some(dell())),
                _ => None,
            }
        }
        fn project(&self, id: &str) -> Option<Option<Named>> {
            match id {
                "P1" => Some(None),
                "P2" => Some(Some(Named {
                    id: "P2".into(),
                    name: "Web\n\nsite".into(),
                })),
                _ => None,
            }
        }
        fn account(&self, wanted: &str, agent: &str) -> Option<Named> {
            let id = match (wanted, agent) {
                ("2" | "me@example.com", "codex") => "codex-a",
                ("2", "claude") => "claude-a",
                ("3", _) => "codex-b",
                _ => return None,
            };
            Some(Named {
                id: id.into(),
                name: id.into(),
            })
        }
    }

    fn decided(line: &str) -> Decision {
        let words: Vec<&str> = line.split(' ').collect();
        let command = command_of("ghostex", json!({"args": words}).as_object().unwrap()).unwrap();
        decide(&command, "S1", std::path::Path::new(""), &Made)
    }

    fn asked(line: &str) -> Ask {
        match decided(line) {
            Decision::Ask(ask) => ask,
            Decision::Run => panic!("{line} ran without a question"),
        }
    }

    #[test]
    fn only_the_reading_commands_run_without_a_card() {
        for line in [
            "question show Q4",
            "question show Q4 --json",
            "question --help",
            "coordinator thread G9jt7 --json",
            "accounts status --json",
            "accounts --help",
            "accounts status --help",
            "--help --all",
            "coordinator --help --all",
            "coordinator item --help --all",
        ] {
            assert_eq!(decided(line), Decision::Run, "{line}");
        }
        for line in [
            "question show",
            "question show Q5",
            "question show G9jt7.Q4",
            "question show Q4 --session G9jt7",
            "question withdraw Q4",
            "coordinator thread G9jt7 --computer dell",
            "coordinator thread S2:P1:G9jt7",
            "accounts",
            "accounts status --refresh",
            "accounts status --server other",
            "accounts use-reset 2",
            "accounts use-reset --help",
            "accounts hub --help",
            "coordinator create --all",
            "coordinator create --all --help x",
        ] {
            asked(line);
        }
    }

    /// Every start below is another scope, so none of their Always allows covers another.
    #[test]
    fn always_allow_of_a_thread_covers_only_its_account_project_and_computer() {
        let scopes = [
            "",
            "--account 2 --agent codex",
            "--account 2 --agent claude",
            "--account 3",
            "--account 2 --agent codex --user-named",
            "--account 2 --agent codex --project-id P2",
            "--project-id P2",
            "--computer dell",
            "--computer dell --project-id P1",
            "--computer dell --project-id P2",
            "--computer dell --account 2 --agent codex",
            "--computer dell --account 2 --agent claude",
            "--computer dell --account 2 --agent codex --user-named",
        ];
        let start = |scope: &str, title: &str| {
            asked(
                format!("coordinator start-thread --title {title} --task {title} {scope}")
                    .trim_end(),
            )
        };
        let mut rules = std::collections::HashSet::new();
        for scope in scopes {
            let (first, later) = (start(scope, "One"), start(scope, "Two"));
            assert_eq!(first.rule, later.rule, "{scope}");
            assert!(first.rule.starts_with("command:"), "{scope}");
            assert!(!first.covers.contains('\n'), "{scope}");
            assert!(rules.insert(first.rule), "{scope} shares its rule");
        }
        // The same place in other words.
        for (one, same) in [
            ("--project-id P1", ""),
            ("--computer S1", ""),
            ("--computer S2", "--computer dell"),
            (
                "--account me@example.com --agent codex",
                "--account 2 --agent codex",
            ),
            // The Control panel's case sends it to dell.
            (
                "--rule 2 --account 2 --agent codex",
                "--computer dell --account 2 --agent codex",
            ),
        ] {
            let (one, same) = (start(one, "One"), start(same, "Two"));
            assert_eq!((one.rule, one.covers), (same.rule, same.covers));
        }
        // What can't be told for certain, and every flag nobody named, covers only that command.
        for scope in [
            "--account 2",
            "--account 9 --agent codex",
            "--account 2 --agent codex --account 3",
            "--account 2 --agent codex --agent claude",
            "--account=",
            "--user-named",
            "--project-id P9",
            "--computer auto",
            "--computer dell --computer this",
            "--computer dell --account 2",
            "--computer dell --account a,b --agent codex",
            "--account 3 --path /tmp",
            "--account 3 --install-release",
            "--account 3 --coordinator G9jt7",
            "--account 3 --server other",
            "--account 3 --from S2:P1:G9jt7",
            "--rule 9 --account 3",
        ] {
            assert!(start(scope, "One").rule.starts_with("exact:"), "{scope}");
        }
    }

    #[test]
    fn a_thread_s_always_allow_is_listed_with_its_scope() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(dir.path().into()));
        let command = command_of(
            "ghostex",
            json!({"args": ["coordinator", "start-thread", "--title", "One", "--task", "secret words", "--account", "3"]})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        let Decision::Ask(ask) = decide(&command, "S1", dir.path(), &Made) else {
            panic!()
        };
        super::super::rules::allow(&paths, "P1", &ask, &command).unwrap();
        assert_eq!(
            super::super::rules::load(&paths, "P1")[0].command,
            "ghostex coordinator start-thread … (every thread started in this project with codex-b)"
        );
    }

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
                std::path::Path::new(""),
                &Made
            ),
            Decision::Run
        );
        for help in ["--help", "-h"] {
            assert_eq!(
                decide(&check(&[help]), "S1", std::path::Path::new(""), &Made),
                Decision::Run
            );
        }
    }

    #[test]
    fn always_allow_covers_another_screenshot_in_the_same_folder() {
        let dir = tempfile::tempdir().unwrap();
        let ask = |name: &str| {
            let out = dir.path().join(name);
            let command = check(&[
                "page.html",
                "--width",
                "1440",
                "--out",
                out.to_str().unwrap(),
            ]);
            let Decision::Ask(ask) = decide(&command, "S1", dir.path(), &Made) else {
                panic!("first write needs consent")
            };
            ask
        };
        let rule = |name: &str| ask(name).rule;
        assert_eq!(rule("first.png"), rule("second.png"));
        assert_ne!(rule("first.png"), rule("other.txt"));
        std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
        assert_ne!(rule("first.png"), rule("elsewhere/next.png"));
        let Decision::Ask(relative) = decide(
            &check(&["page.html", "--width", "1440", "--out", "relative.png"]),
            "S1",
            dir.path(),
            &Made,
        ) else {
            panic!()
        };
        assert_eq!(rule("first.png"), relative.rule);
        let paths = crate::paths::get_gxserver_paths(Some(dir.path().into()));
        let first = check(&["page.html", "--width", "1440", "--out", "first.png"]);
        super::super::rules::allow(&paths, "P1", &ask("first.png"), &first).unwrap();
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
            let Decision::Ask(ask) = decide(&check(&args), "S1", dir.path(), &Made) else {
                panic!("unexpected quiet command")
            };
            assert_ne!(ask.rule, saved[0].rule);
        }
    }
}
