//! `ghostex visual guide`: the whole guide to Ghostex visuals, Ghostex forms and Live pages, built
//! into the CLI, and `ghostex visual boosts`: the Boosts' prompts (`/api/boosts`).
//!
//! CDXC:Boosts 2026-11-20 DECISION:
//! User (Q4217 on the Boosts page): agents learn how to make these from the CLI help, not skills ("if we say use ghostex cli to read instructions the agent always gets latest info and he always can read this info, unlike with skills cuz they need to be invoked with /skillname always"), and the help must be "complete enough that a Boost's prompt can just point to it". So the guide is the ghostex-visuals skill's own text, embedded when the CLI is built, split by topic so an agent reads only what its Boost needs; the skill stays for people who invoke it by name, and the two can never differ.
//! CDXC:AgentSkills 2026-11-20 DECISION:
//! User (Q4262 "B"): Ghostex's own skills are retired for CLI help, superseding "the skill stays for people who invoke it by name" above: the ghostex-visuals skill is gone, its text lives on as visual_guide.md beside this file, and `ghostex visual guide` is the only way agents read it (the remaining `ghostex` skill sends them here).
//! CDXC:LivePages 2026-12-30 DECISION:
//! User (Q3798, Q3799): the guide says first that pages "shouldn't focus on deep technical details like files and functions" but help "the user to understand or action on the UX/architecture/decisions/designs"; and it is two guides, a short one for every page and one for drawing by hand, "but discourage building by hand unless really necessary i think vast majority of cases no need for drawing by hand? (can draw in the freeform containers we give it anyways I mean)". So `pages` is only about pages made of parts, and `pages html` opens by sending the reader back.
//! SEE-ALSO: server/src/ghostex_cli/visual_guide.md (the text), packages/gx-chat-core/src/extras/boosts.rs (the prompts that point here), server/src/ghostex_cli/agent_guide.rs.

use serde_json::{json, Value};

use super::args::Flags;
use super::rpc::{call_gxserver_rpc, CliError, CliResult};

static SKILL: &str = include_str!("visual_guide.md");
const EXAMPLE: &str = include_str!("visual_guide_example.html");

const GUIDE_HELP: &str = "Usage: ghostex visual guide <topic>

The full guide to showing things in the Ghostex chat. Read the topic you need
before you make one, once per conversation:

  ghostex visual guide visuals   Ghostex visuals: charts, stat tiles, tables
                                 and text layouts in a ```visual block
  ghostex visual guide forms     Ghostex forms: questions in a ```questions
                                 block, and one-click answers
  ghostex visual guide pages     Live pages: what they are for, making one of
                                 ready-made parts, asking on it, publishing
                                 it, and the answers that come back
  ghostex visual parts           The ready-made parts, one line each
  ghostex visual guide pages mockups  Drawing an app so it looks like the app
  ghostex visual guide pages export   Exporting a Live page
  ghostex visual guide pages html     A whole page written by hand: almost
                                 never needed, a canvas holds any drawing
  ghostex visual guide pages picks    Its lists with picks on rows
  ghostex visual guide example   A complete page written by hand
  ghostex visual guide all       Everything above but the example";

/// The skill's text after its front matter and comments: the opening (names and when to use
/// which) and one part per `## ` heading.
fn parts() -> (String, Vec<(String, String)>) {
    let body = SKILL
        .strip_prefix("---")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(SKILL, |(_, body)| body);
    let lines: Vec<&str> = body
        .lines()
        .filter(|line| !line.starts_with("# CDXC:"))
        .collect();
    let mut opening = String::new();
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut in_fence = false;
    for line in lines {
        // A sentence can wrap right before "```questions block (`…`)": that opens nothing, as in Markdown.
        if let Some(info) = line.trim_start().strip_prefix("```") {
            in_fence = !in_fence && !info.contains('`');
        }
        if !in_fence && line.starts_with("## ") {
            sections.push((line[3..].to_string(), String::new()));
        }
        let into = match sections.last_mut() {
            Some((_, text)) => text,
            None => &mut opening,
        };
        into.push_str(line);
        into.push('\n');
    }
    (
        opening.replace("# ghostex-visuals", "# Ghostex visuals guide"),
        sections,
    )
}

/// The words of the skill that name itself, as the CLI says them.
fn as_cli(text: &str) -> String {
    text.replace(
        "`examples/plan-review.html` beside this skill",
        "the example `ghostex visual guide example` prints",
    )
    .replace(
        "older copy of this skill: load the skill again",
        "older guide: run `ghostex visual guide pages` again",
    )
    .replace("this skill", "this guide")
}

/// The part whose heading starts with `heading`.
fn section(heading: &str) -> Option<String> {
    parts()
        .1
        .into_iter()
        .find(|(title, _)| title.starts_with(heading))
        .map(|(_, text)| text)
}

/// The guide to a page written by hand, and its last part, the lists with picks on their rows.
fn by_hand() -> Option<(String, String)> {
    const PICKS: &str = "### Lists you ask about: picks on rows";
    let text = section("A Live page drawn by hand")?;
    let (page, picks) = text.split_once(PICKS)?;
    Some((
        format!("{page}For lists with picks on their rows: `ghostex visual guide pages picks`.\n"),
        format!("{PICKS}{picks}"),
    ))
}

fn guide_text(topic: &str) -> Option<String> {
    let (opening, sections) = parts();
    let text = match topic {
        "visuals" | "visual" | "charts" => format!("{opening}\n{}", section("Ghostex visuals")?),
        "forms" | "form" | "questions" => format!("{opening}\n{}", section("Ghostex forms")?),
        "pages" | "page" | "live-pages" => format!("{opening}\n{}", section("Live pages")?),
        "pages-mockups" => section("Mockups in a Live page")?,
        "pages-export" => section("Exported Live pages")?,
        "pages-html" => by_hand()?.0,
        "pages-picks" => by_hand()?.1,
        "example" => return Some(EXAMPLE.to_string()),
        "all" => {
            let mut all = opening;
            for (_, text) in sections {
                all.push('\n');
                all.push_str(&text);
            }
            all
        }
        _ => return None,
    };
    Some(as_cli(&text))
}

pub(crate) fn guide_command(args: &[String]) -> CliResult<()> {
    let topic = args.first().map(String::as_str).unwrap_or("help");
    if matches!(topic, "help" | "-h" | "--help") {
        println!("{GUIDE_HELP}");
        return Ok(());
    }
    let topic = if matches!(topic, "pages" | "page" | "live-pages") {
        match args.get(1).map(String::as_str) {
            Some("export") => "pages-export",
            Some("picks") => "pages-picks",
            Some("mockups" | "mockup") => "pages-mockups",
            Some("html" | "by-hand") => "pages-html",
            Some(_) => {
                return Err(CliError::Other(format!(
                    "Unknown pages topic.\n\n{GUIDE_HELP}"
                )))
            }
            None => topic,
        }
    } else {
        topic
    };
    match guide_text(topic) {
        Some(text) => {
            println!("{}", text.trim_end());
            Ok(())
        }
        None => Err(CliError::Other(format!(
            "Unknown guide topic: {topic}\n\n{GUIDE_HELP}"
        ))),
    }
}

const BOOSTS_HELP: &str =
    "Usage: ghostex visual boosts [list|show <id>|set <id> <prompt|->|reset <id>|on|off] [--json]
       ghostex visual boosts triage-sources [get|set <app> [<app> ...]|mark-read <app> <unix-seconds>] [--json]

Boosts are the pills a person adds to a chat message from the Boost pill in
the chat box, or by typing * (Live page, Chart it, Computer use, Plan with
workers and the rest, plus their own). Ghostex adds each Boost's prompt under
that message, in a <ghostex-system> block, for that one message. Prompts,
the user's own Boosts and the on/off switch are kept for every chat on this
computer; Settings > Boosts edits them all, and Settings > Sync > Boosts (on by
default) carries the user's own Boosts and edited prompts to their other computers.

  ghostex visual boosts              Every Boost, and whether its prompt was edited
  ghostex visual boosts show <id>    One Boost's prompt
  ghostex visual boosts set <id> <prompt>
                                     Edit a Boost's prompt (- reads it from stdin)
  ghostex visual boosts reset <id>   Go back to the prompt Ghostex ships
  ghostex visual boosts on | off     Show or hide Boosts in every chat

  triage-sources get --json          Read this computer's Triage picks and this workspace's last-read times
  triage-sources set <app> [<app> ...]  Replace the picks with connector slugs, such as github gmail slack
  triage-sources mark-read <app> <unix-seconds>  Advance a message source's last-read time after a successful run
  Last-read times use GHOSTEX_WORKSPACE_ID when set and Personal otherwise.";

fn call(params: Value) -> CliResult<Value> {
    call_gxserver_rpc(crate::boosts::BOOSTS_ENDPOINT, &params, &Flags::default())
}

fn rows(answer: &Value) -> Vec<Value> {
    answer["boosts"].as_array().cloned().unwrap_or_default()
}

fn triage_sources_command(words: &[&str], json_out: bool) -> CliResult<()> {
    let workspace = std::env::var("GHOSTEX_WORKSPACE_ID").ok();
    let params = match words {
        [] | ["get"] => json!({ "op": "getTriageSources", "workspace": workspace }),
        ["set", apps @ ..] if !apps.is_empty() => {
            json!({ "op": "setTriageSources", "workspace": workspace, "sources": apps })
        }
        ["mark-read", app, timestamp] => {
            let timestamp = timestamp.parse::<u64>().map_err(|_| {
                CliError::Other("Use a last-read time in Unix seconds.".to_string())
            })?;
            json!({ "op": "markTriageRead", "workspace": workspace, "source": app, "timestamp": timestamp })
        }
        _ => return Err(CliError::Other(BOOSTS_HELP.to_string())),
    };
    let answer = call(params)?;
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&answer).unwrap_or_default()
        );
    } else if let Some(sources) = answer["sources"].as_array() {
        if sources.is_empty() {
            println!("No Triage sources saved yet.");
        } else {
            for source in sources.iter().filter_map(Value::as_str) {
                println!("{source}");
            }
        }
    }
    Ok(())
}

pub(crate) fn boosts_command(args: &[String]) -> CliResult<()> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help" | "help"))
    {
        println!("{BOOSTS_HELP}");
        return Ok(());
    }
    let json_out = args.iter().any(|arg| arg == "--json");
    let words: Vec<&String> = args.iter().filter(|arg| *arg != "--json").collect();
    let id = || {
        words
            .get(1)
            .map(|id| id.to_string())
            .ok_or_else(|| CliError::Other(format!("Say which Boost.\n\n{BOOSTS_HELP}")))
    };
    let answer = match words.first().map(|word| word.as_str()).unwrap_or("list") {
        "triage-sources" => {
            let rest: Vec<&str> = words[1..].iter().map(|word| word.as_str()).collect();
            return triage_sources_command(&rest, json_out);
        }
        "list" => call(json!({ "op": "list" }))?,
        "show" => {
            let id = id()?;
            let id = ghostex_gx_chat_core::extras::boosts::canonical_id(&id);
            let answer = call(json!({ "op": "list" }))?;
            let Some(row) = rows(&answer)
                .into_iter()
                .chain(answer["custom"].as_array().cloned().unwrap_or_default())
                .find(|row| row["id"] == id)
            else {
                return Err(CliError::Other(format!("No Boost is called \"{id}\".")));
            };
            if json_out {
                println!("{}", serde_json::to_string_pretty(&row).unwrap_or_default());
            } else {
                println!("{}", row["prompt"].as_str().unwrap_or_default());
            }
            return Ok(());
        }
        "set" => {
            let id = id()?;
            let prompt = match words.get(2).map(|word| word.as_str()) {
                Some("-") | None => {
                    let mut text = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
                        .map_err(|error| CliError::Other(error.to_string()))?;
                    text
                }
                Some(_) => words[2..]
                    .iter()
                    .map(|word| word.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            call(json!({ "op": "set", "id": id, "prompt": prompt }))?
        }
        "reset" => call(json!({ "op": "reset", "id": id()? }))?,
        "on" | "off" => call(json!({ "op": "setOn", "on": words[0] == "on" }))?,
        other => {
            return Err(CliError::Other(format!(
                "Unknown boosts command: {other}\n\n{BOOSTS_HELP}"
            )))
        }
    };
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&answer).unwrap_or_default()
        );
        return Ok(());
    }
    if answer["on"] == false {
        println!("Boosts are off (ghostex visual boosts on shows them again).");
    }
    for row in rows(&answer) {
        println!(
            "{:<15} {:<20} {}",
            row["id"].as_str().unwrap_or_default(),
            row["label"].as_str().unwrap_or_default(),
            if row["edited"] == true {
                "edited prompt"
            } else {
                "Ghostex's prompt"
            }
        );
    }
    for row in answer["custom"].as_array().into_iter().flatten() {
        println!(
            "{:<15} {:<20} your Boost",
            row["id"].as_str().unwrap_or_default(),
            row["label"].as_str().unwrap_or_default(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_to_a_page_is_short_and_starts_with_whom_it_is_for() {
        let text = guide_text("pages").unwrap();
        let at = |words: &str| text.find(words).unwrap_or_else(|| panic!("{words}"));
        assert!(at("### What a page is for") < at("### Build the page from ready-made parts"));
        assert!(at("Leave out the code") < at("### Ask on the page"));
        // It was 8,600 words with everything about writing HTML in it.
        let words = text.split_whitespace().count();
        assert!(words < 2_600, "{words}");
        for by_hand in ["<gx-question", "<!doctype", ".gx-options", "color-scheme"] {
            assert!(!text.contains(by_hand), "{by_hand}");
        }
    }

    #[test]
    fn every_part_of_the_guide_is_found_by_itself() {
        let titles: Vec<String> = parts().1.into_iter().map(|(title, _)| title).collect();
        let written = SKILL.lines().filter(|line| line.starts_with("## "));
        assert_eq!(titles.len(), written.count(), "{titles:?}");
    }

    #[test]
    fn a_page_by_hand_is_discouraged_before_it_is_explained() {
        let text = guide_text("pages-html").unwrap();
        assert!(text.find("### Almost never needed").unwrap() < 60);
        assert!(text.contains("### Writing the HTML yourself") && !text.contains("<gx-pick value"));
        assert!(guide_text("pages-picks")
            .unwrap()
            .contains("<gx-pick value"));
    }

    #[test]
    fn every_topic_and_every_part_of_the_guide_can_be_read() {
        let all = guide_text("all").unwrap();
        let mut told = String::new();
        for topic in [
            "visuals",
            "forms",
            "pages",
            "pages-mockups",
            "pages-export",
            "pages-html",
            "pages-picks",
        ] {
            told.push_str(&guide_text(topic).expect(topic));
        }
        for heading in all.lines().filter(|line| line.starts_with("### ")) {
            assert!(told.contains(heading), "{heading}");
        }
    }
}
