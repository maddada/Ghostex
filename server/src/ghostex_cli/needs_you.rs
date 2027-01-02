//! `ghostex needs-you`: an agent puts a step only the user can do (a sudo command, a tap on the
//! phone, a sign-in, a check by eye) above its chat box as a to-do with a Done button
//! (server/src/session_needs_you/).

use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{parse_args, ParsedArgs};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};
use crate::ghostex_cli::{notify, selector, usage};

pub fn needs_you_command(args: &[String]) -> CliResult<()> {
    let subcommand = args.first().map(String::as_str).unwrap_or("help");
    let rest = args.get(1..).unwrap_or_default();
    if matches!(subcommand, "help" | "-h" | "--help")
        || rest
            .iter()
            .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
    {
        println!("{}", usage::needs_you_usage());
        return Ok(());
    }
    let parsed = parse_args(rest);
    let (project_id, session_id) = session(&parsed)?;
    let mut params = Map::new();
    params.insert("projectId".into(), json!(project_id));
    params.insert("sessionId".into(), json!(session_id));
    match subcommand {
        "add" => {
            // `--free-text`: the user answers in their own words (stored camel-cased by args.rs).
            // A bare `--free-text "Title"` takes the title as its value, so give it back.
            let (free_text, swallowed) = match parsed.flags.0.get("freeText") {
                Some(crate::ghostex_cli::args::FlagValue::Text(value)) => {
                    (true, Some(value.clone()))
                }
                _ => (parsed.flags.truthy("freeText"), None),
            };
            let title = parsed
                .rest
                .first()
                .cloned()
                .or(swallowed)
                .or_else(|| flag(&parsed, "title"))
                .ok_or_else(|| {
                    usage_error("add needs what the user should do, as a short title.")
                })?;
            params.insert("op".into(), json!("add"));
            params.insert("title".into(), json!(title));
            if free_text {
                params.insert("freeText".into(), json!(true));
            }
            if parsed.flags.truthy("holds") {
                params.insert("holds".into(), json!(true));
            }
            for key in ["detail", "command", "recommended", "window"] {
                if let Some(value) = flag(&parsed, key) {
                    params.insert(key.into(), json!(value));
                }
            }
            // `--answer` repeated keeps each answer whole, commas and all.
            let answers = repeated(rest, "answer");
            if !answers.is_empty() {
                params.insert("answers".into(), json!(answers));
            }
            // `--answer-detail "<label>=<text>"`, repeated: a short description per answer, shown
            // behind an "i" on its button (gxserver checks the labels).
            let details = repeated(rest, "answer-detail");
            if !details.is_empty() {
                params.insert("answerDetails".into(), json!(details));
            }
        }
        "connect" => {
            let what = parsed
                .rest
                .first()
                .ok_or_else(|| usage_error("connect needs what to connect: github-claude."))?;
            params.insert("op".into(), json!("connect"));
            params.insert("connect".into(), json!(what));
            for key in ["account", "repo"] {
                if let Some(value) = flag(&parsed, key) {
                    params.insert(key.into(), json!(value));
                }
            }
        }
        "suggest" => suggestion_params(&parsed, &mut params)?,
        "status" | "answer" => {
            let title = parsed
                .rest
                .first()
                .cloned()
                .or_else(|| flag(&parsed, "title"))
                .ok_or_else(|| usage_error(&format!("{subcommand} needs a short title.")))?;
            params.insert("op".into(), json!("status"));
            params.insert("title".into(), json!(title));
            for key in ["detail", "details", "link", "availability"] {
                if let Some(value) = flag(&parsed, key) {
                    params.insert(key.into(), json!(value));
                }
            }
            if let Some(what) = review_flag(rest)? {
                params.insert("review".into(), json!(what));
            }
            if parsed.flags.truthy("lookOnly") {
                params.insert("lookOnly".into(), json!(true));
            }
            if parsed.flags.truthy("checkpoint") {
                params.insert("checkpoint".into(), json!(true));
            }
        }
        "list" => {
            params.insert("op".into(), json!("list"));
            params.insert("all".into(), json!(parsed.flags.truthy("all")));
        }
        "done" | "drop" => {
            let tag = parsed.rest.first().cloned().ok_or_else(|| {
                usage_error(&format!(
                    "{subcommand} needs the to-do's tag (Q61) or a status's id (S3)."
                ))
            })?;
            params.insert("op".into(), json!(subcommand));
            params.insert("tag".into(), json!(tag));
        }
        other => {
            return Err(CliError::Other(format!(
                "Unknown needs-you command: {other}\n\n{}",
                usage::needs_you_usage()
            )))
        }
    }
    // A picture named by its path is one the user can't see (coordinators/ask_guard.rs).
    let picture_warning = matches!(subcommand, "add" | "status" | "answer" | "suggest")
        .then(|| {
            ["title", "detail", "details"]
                .iter()
                .filter_map(|key| params.get(*key).and_then(Value::as_str))
                .find_map(crate::coordinators::image_path_warning)
        })
        .flatten();
    let words_warning = (subcommand == "add")
        .then(|| {
            let words = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
            crate::coordinators::inside_words_warning(words("title"), words("detail"))
        })
        .flatten();
    let answer = call_gxserver_rpc(
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
        &Value::Object(params),
        &parsed.flags,
    )?;
    for warning in picture_warning
        .map(str::to_string)
        .into_iter()
        .chain(words_warning)
    {
        eprintln!("Warning: {warning}");
    }
    if parsed.flags.truthy("json") {
        print_json(&answer);
        return Ok(());
    }
    if subcommand == "suggest" {
        return print_suggestion(&answer);
    }
    print_answer(subcommand, &answer);
    Ok(())
}

/// What `suggest` sends, from a chat or a coordinator (session_needs_you/suggestions.rs): a new
/// suggestion, or (`suggest S715 --same S12`) what one saved before is.
pub(super) fn suggestion_params(
    parsed: &ParsedArgs,
    params: &mut Map<String, Value>,
) -> CliResult<()> {
    // `--new "…"` takes the words after it: what is different for a saved one, the title otherwise.
    let (is_new, after_new) = match parsed.flags.0.get("new") {
        Some(crate::ghostex_cli::args::FlagValue::Text(value)) => (true, Some(value.clone())),
        _ => (parsed.flags.truthy("new"), None),
    };
    let words = Some(parsed.rest.join(" "))
        .map(|words| words.trim().to_string())
        .filter(|words| !words.is_empty());
    let (card, words) = match words {
        Some(words) if is_saved_suggestion(&words) => (Some(words), None),
        words => (None, words),
    };
    let title = words.or_else(|| flag(parsed, "title"));
    let (title, different) = match (&card, title) {
        (None, None) => (after_new, None),
        (_, title) => (title, after_new),
    };
    let (same, belongs) = (flag(parsed, "same"), flag(parsed, "belongs"));
    if card.is_none() && title.is_none() && same.is_none() {
        return Err(usage_error("suggest needs one line about what is wrong."));
    }
    params.insert("op".into(), json!("status"));
    params.insert("kind".into(), json!("suggestion"));
    params.insert("isNew".into(), json!(is_new));
    for (key, value) in [
        ("card", card),
        ("title", title),
        ("same", same),
        ("belongs", belongs),
        ("different", different),
        ("suggestionType", flag(parsed, "type")),
        ("priority", flag(parsed, "priority")),
        ("detail", flag(parsed, "detail")),
        ("see", flag(parsed, "see")),
        ("cost", flag(parsed, "cost")),
    ] {
        if let Some(value) = value {
            params.insert(key.into(), json!(value));
        }
    }
    Ok(())
}

fn is_saved_suggestion(words: &str) -> bool {
    words
        .strip_prefix(['S', 's'])
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// Says what became of a suggestion, or asks what a saved one is.
pub(super) fn print_suggestion(answer: &Value) -> CliResult<()> {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_string();
    let (id, title) = (text(answer, "id"), text(answer, "title"));
    let minutes = answer["minutes"].as_u64().unwrap_or(3);
    let because = Some(text(answer, "reason"))
        .filter(|reason| !reason.is_empty())
        .map(|reason| format!(" (\"{reason}\")"))
        .unwrap_or_default();
    let outcome = text(answer, "outcome");
    match outcome.as_str() {
        "rated" if answer["byUser"] == true => println!(
            "The user rated {id} \"{title}\" {} themselves, and that stays.",
            text(answer, "priority").to_uppercase(),
        ),
        "rated" => println!(
            "{id} \"{title}\" is a {} now.",
            text(answer, "priority").to_uppercase(),
        ),
        "near" => {
            println!("Saved as {id}. These earlier ones are close. Is yours one of them?\n");
            for one in answer["near"].as_array().into_iter().flatten() {
                let about = Some(text(one, "about"))
                    .filter(|about| !about.is_empty())
                    .map(|about| format!("\n    {}", about.replace('\n', " ")))
                    .unwrap_or_default();
                println!(
                    "  {} ({}): {}{about}",
                    text(one, "id"),
                    text(one, "where"),
                    text(one, "title")
                );
            }
            println!(
                "\nAnswer now with one of these:\n  ghostex needs-you suggest {id} --same <ref>     the same problem or wish, also when yours is another example of it\n  ghostex needs-you suggest {id} --belongs <ref>  not the same, but one fix or one decision covers both\n  ghostex needs-you suggest {id} --new            none of them; sharing a screen or a word is new\nJoining loses nothing: the card keeps your words, and the user can take them out again. Without an answer it is shown as new in {minutes} minutes."
            );
        }
        "different" => println!(
            "Saved as {id}, but the user dismissed {} \"{title}\" on {}{because}, and yours is close to it. Answer now with one of these:\n  ghostex needs-you suggest {id} --same {}   it is that one: nothing is sent\n  ghostex needs-you suggest {id} --new \"<what is different now>\"   the user sees those words on the card",
            text(answer, "dismissed"),
            text(answer, "on"),
            text(answer, "dismissed"),
        ),
        "handled" if answer["answered"] == true => println!(
            "Nothing sent: the user answered {id} \"{title}\" on {}{because}, so it is being dealt with. Is it back after a fix? Send it again with --new \"<what you saw>\".",
            text(answer, "on"),
        ),
        "handled" => println!(
            "Nothing sent: the user dismissed {id} \"{title}\" on {}{because}. Leave it.",
            text(answer, "on"),
        ),
        "working" => println!(
            "{id} \"{title}\" is being worked on. Yours is a step of it now, and the thread on it was told if it is running."
        ),
        "repeated" => match answer["times"].as_u64().unwrap_or(1) {
            // The same agent sent its own one again.
            0 | 1 => println!("{id} \"{title}\" is in the Inbox already, from you."),
            times => println!(
                "Joined {id} \"{title}\": it came up {times} times now, and the card keeps your words."
            ),
        },
        "related" => println!("Joined {id} \"{title}\": yours is inside that card, under \"Belongs with it\"."),
        _ => {
            println!(
                "{id} is in the Inbox under Suggestions: \"{title}\". Silent; nothing starts until the user presses Handle it."
            );
            if text(answer, "suggestionType").is_empty() {
                println!(
                    "Next time say what it is about: --type \"{}\".",
                    ghostex_gx_protocol::suggestion_types::names()
                );
            }
        }
    }
    if answer["unrated"] == true {
        println!(
            "\nIt has no rating yet, and the user sorts by it. {}--priority with one of these; most are P2 or P3:\n{}",
            match outcome.as_str() {
                "near" | "different" => "Add to your answer ".to_string(),
                _ => format!("Rate it now: ghostex needs-you suggest {id} "),
            },
            ghostex_gx_protocol::suggestion_ratings::guide("  ")
        );
    }
    Ok(())
}

/// `--review "<what to check>"`: puts a finished report under the Inbox's Review section
/// (session_needs_you/review.rs), refused without saying what to check.
pub(super) fn review_flag(args: &[String]) -> CliResult<Option<String>> {
    let named = args
        .iter()
        .any(|arg| arg == "--review" || arg.starts_with("--review="));
    if !named {
        return Ok(None);
    }
    let what = repeated(args, "review")
        .pop()
        .filter(|what| !what.starts_with("--"));
    crate::session_needs_you::review_what_to_check(Some(&json!(what)))
        .map_err(|error| usage_error(&error.to_string()))
}

fn print_answer(subcommand: &str, answer: &Value) {
    let text = |key: &str| answer.get(key).and_then(Value::as_str).unwrap_or_default();
    match subcommand {
        "connect" => {
            let (tag, account, repo) = (text("tag"), text("account"), text("repo"));
            let account = match account {
                "" => "This Claude account".to_string(),
                email => format!("The Claude account {email}"),
            };
            match text("outcome") {
                "connected" => println!("{account} reads {repo} on GitHub already. Nothing was asked."),
                "notNow" => println!("The user just said Not now to connecting GitHub. Go on without it, and say in your answer what is missing."),
                _ => {
                    let why = if answer["checked"] == false {
                        format!("Ghostex couldn't check whether it can read {repo}.")
                    } else {
                        format!("{account} can't read {repo} yet.")
                    };
                    println!("{tag} asks the user to connect GitHub. {why} Ghostex keeps looking: \"{tag}: Done\" arrives here when it works, \"{tag}: Not now\" when they don't want it. Don't ask again. Go on with what doesn't need it, or end your turn.");
                }
            }
        }
        "add" if answer["coordinator"] == true => {
            let bucket = if answer["holds"] == true {
                "Blocked"
            } else {
                "Pings"
            };
            let window_note = window_note(answer);
            println!(
                "{} added to your coordinator's {bucket} ({}){window_note}. The user's answer routes directly back to you as \"{}: <answer>\".",
                text("tag"),
                text("item"),
                text("tag"),
            );
        }
        "add" => {
            let window_note = window_note(answer);
            println!(
                "{} added above the chat box{window_note}. The user's answer arrives as a message: \"{}: Done\".",
                text("tag"),
                text("tag"),
            );
        }
        "status" | "answer" if answer["heldMidstep"] == true => println!(
            "Updated In progress silently (\"{}\"): held out of Inbox > Finished while {}. Pass --checkpoint only if the user explicitly asked for a mid-task check-in.",
            text("title"),
            text("reason"),
        ),
        "status" | "answer"
            if answer["awaitsPullRequest"] == true && answer["lookOnly"] == true =>
        {
            println!(
                "{} added to {} Inbox (\"{}\"), only to look at: under Review until its pull request is merged, then under Finished. The user is not asked whether to merge it.",
                text("id"),
                if answer["coordinator"] == true { "your coordinator's" } else { "the" },
                text("title"),
            )
        }
        "status" | "answer" if answer["awaitsPullRequest"] == true => println!(
            "{} added to {} Inbox (\"{}\"). Once its pull request is ready and the user may merge it, Ghostex asks them under Pings whether to, and their answer reaches you as a message: don't ask again yourself. Until then it is under Review, and once merged under Finished.",
            text("id"),
            if answer["coordinator"] == true {
                "your coordinator's"
            } else {
                "the"
            },
            text("title"),
        ),
        "status" | "answer" if answer["review"] == true => println!(
            "{} added under Review in {} Inbox (\"{}\"). Silent; the user marks it Seen, which is no yes to anything. When you wait for their yes, ask it: `ghostex needs-you add`.",
            text("id"),
            if answer["coordinator"] == true {
                "your coordinator's"
            } else {
                "the"
            },
            text("title"),
        ),
        "status" | "answer" if answer["coordinator"] == true => println!(
            "{} added under Finished in your coordinator's Inbox (\"{}\"). Silent; the user marks it Seen.",
            text("id"),
            text("title"),
        ),
        "status" | "answer" => println!(
            "{} added under Finished in the Inbox (\"{}\"). Silent; the user marks it Seen.",
            text("id"),
            text("title"),
        ),
        "list" => {
            let items = answer["items"].as_array().cloned().unwrap_or_default();
            let asks = answer["asks"].as_array().cloned().unwrap_or_default();
            let pages = answer["pages"].as_array().cloned().unwrap_or_default();
            let forms = answer["forms"].as_array().cloned().unwrap_or_default();
            let statuses = answer["statuses"].as_array().cloned().unwrap_or_default();
            if items.is_empty() && asks.is_empty() && pages.is_empty() && forms.is_empty() {
                println!("No open items in Needs you.");
            }
            for item in &items {
                let field = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
                let mut line = format!("{} {}", field("tag"), field("title"));
                if !field("command").is_empty() {
                    line.push_str(&format!("  [{}]", field("command")));
                }
                println!("{line}");
            }
            if !asks.is_empty() {
                println!("Work item asks:");
                for ask in &asks {
                    let field =
                        |key: &str| ask.get(key).and_then(Value::as_str).unwrap_or_default();
                    let holds = if ask["holds"] == true {
                        " [holds]"
                    } else {
                        ""
                    };
                    println!(
                        "  {} {} {}{holds}",
                        field("tag"),
                        field("item"),
                        field("title")
                    );
                }
            }
            if !pages.is_empty() {
                println!("Live pages:");
                for page in &pages {
                    let field =
                        |key: &str| page.get(key).and_then(Value::as_str).unwrap_or_default();
                    let short_id: String = field("id").chars().take(8).collect();
                    let tags: Vec<String> = page["tags"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    let tag_label = if tags.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " ({})",
                            ghostex_gx_chat_core::transcript::open_questions::tag_range(&tags)
                        )
                    };
                    let unpasted = if page["unpasted"] == true {
                        " [unpasted]"
                    } else {
                        ""
                    };
                    println!("  {short_id} \"{}\"{tag_label}{unpasted}", field("title"));
                }
            }
            if !forms.is_empty() {
                println!("Forms:");
                for form in &forms {
                    let field =
                        |key: &str| form.get(key).and_then(Value::as_str).unwrap_or_default();
                    let tags: Vec<String> = form["tags"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    let tag_label = if tags.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " ({})",
                            ghostex_gx_chat_core::transcript::open_questions::tag_range(&tags)
                        )
                    };
                    println!("  \"{}\"{tag_label}", field("title"));
                }
            }
            if !statuses.is_empty() {
                println!("Statuses not seen yet:");
                for note in &statuses {
                    let field =
                        |key: &str| note.get(key).and_then(Value::as_str).unwrap_or_default();
                    println!("  {} {}", field("id"), field("title"));
                }
            }
            for settled in answer["settled"].as_array().into_iter().flatten() {
                let field =
                    |key: &str| settled.get(key).and_then(Value::as_str).unwrap_or_default();
                let how = if field("answer").is_empty() {
                    field("outcome").to_string()
                } else {
                    let note = match field("answerNote") {
                        "" => String::new(),
                        note => format!("; note: {note}"),
                    };
                    format!("{}: {}{note}", field("outcome"), field("answer"))
                };
                println!("{} {} ({how})", field("tag"), field("title"));
            }
        }
        _ => println!("{} cleared.", text("tag")),
    }
}

/// " (linked to <app> window <id>)" for a to-do about one window.
fn window_note(answer: &Value) -> String {
    let Some(win) = answer.get("window").and_then(Value::as_object) else {
        return String::new();
    };
    let Some(id) = win.get("windowId").and_then(Value::as_u64) else {
        return String::new();
    };
    let app = win
        .get("appName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match app {
        Some(name) => format!(" (linked to {name} window {id})"),
        None => format!(" (linked to window {id})"),
    }
}

/// Every value of a flag given more than once (`--answer A --answer B`), each kept whole.
fn repeated(args: &[String], name: &str) -> Vec<String> {
    let flag = format!("--{name}");
    let inline = format!("--{name}=");
    let mut values = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = args[index].strip_prefix(&inline) {
            values.push(value.to_string());
        } else if args[index] == flag {
            if let Some(value) = args.get(index + 1) {
                values.push(value.clone());
                index += 1;
            }
        }
        index += 1;
    }
    values
}

fn flag(parsed: &ParsedArgs, key: &str) -> Option<String> {
    parsed
        .flags
        .string_value(key)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn usage_error(message: &str) -> CliError {
    CliError::Other(format!("{message}\n\n{}", usage::needs_you_usage()))
}

/// The session the to-do is for: `--session`, else the session this command runs in.
fn session(parsed: &ParsedArgs) -> CliResult<(String, String)> {
    if let Some(selector_text) = flag(parsed, "sessionId").or_else(|| flag(parsed, "session")) {
        let session = selector::resolve_cli_session_selector(&selector_text, &parsed.flags)?;
        let text = |key: &str| session.get(key).and_then(Value::as_str).map(str::to_string);
        return match (text("projectId"), text("sessionId")) {
            (Some(project_id), Some(session_id)) => Ok((project_id, session_id)),
            _ => Err(CliError::Other(format!(
                "Session \"{selector_text}\" does not report a project id."
            ))),
        };
    }
    notify::session_reference_from_environment().ok_or_else(|| {
        CliError::Other(
            "needs-you must run inside a Ghostex session (the to-do shows above its chat box), or name one with --session."
                .to_string(),
        )
    })
}
