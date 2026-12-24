//! `ghostex lanes`: Ghostex Flow's lanes, listed with their chats and changed, for the user in a
//! terminal and for the agent that keeps them in order.

mod change;
mod holds;
mod load;
mod open;
mod pick;
mod print;
mod projects;
mod suggestions;

use ghostex_settings_catalog::built_in_extensions::ISLANDS;

use super::args::parse_args;
use super::built_in_extensions::require_built_in_extension;
use super::rpc::{CliError, CliResult};

pub(crate) fn run(args: &[String]) -> CliResult<()> {
    let asks_help = |arg: &String| matches!(arg.as_str(), "-h" | "--help");
    if args.iter().any(asks_help) || args.first().is_some_and(|arg| arg == "help") {
        println!("{HELP}");
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "guide") {
        print!("{}", crate::flow_agent::FLOW_PLAYBOOK);
        return Ok(());
    }
    let (verb, rest) = match args.split_first() {
        Some((verb, rest)) if !verb.starts_with('-') => (verb.as_str(), rest),
        _ => ("list", args),
    };
    // Where a chat stands counts in Ghostex Classic too; the rest is Flow's. `open` and `projects`
    // run on the main computer, which may have no Flow at all (Linux and Windows).
    let in_classic = [
        "list", "show", "history", "undo", "own", "add", "remove", "move", "open", "projects",
    ];
    if !in_classic.contains(&verb) {
        require_built_in_extension(ISLANDS)?;
    }
    let parsed = parse_args(rest);
    match verb {
        "list" => print::list(&parsed, None),
        "show" => print::list(&parsed, Some(change::argument(&parsed, 0, "a lane")?)),
        "history" => print::history(&parsed),
        "new" => change::new_lane(rest, &parsed),
        "rename" => change::rename(&parsed),
        "delete" => change::delete(&parsed),
        "merge" => change::merge(&parsed),
        "split" => change::split(&parsed),
        "move" => change::move_lane(&parsed),
        "add" => change::add(&parsed),
        "own" => change::own(&parsed),
        "open" => open::run(&parsed),
        "projects" => projects::run(&parsed),
        "remove" => change::remove(&parsed),
        "hide" => change::hide(&parsed, true),
        "unhide" => change::hide(&parsed, false),
        "coordinator" => change::coordinator(&parsed),
        "holds" => holds::run(rest, &parsed),
        "undo" => change::undo(&parsed),
        "suggestions" => suggestions::run(rest, &parsed),
        other => Err(CliError::Other(format!(
            "`ghostex lanes {other}` is not a command. Run `ghostex lanes --help`."
        ))),
    }
}

const HELP: &str = "Ghostex Flow's lanes (beta)

Every project is a lane of its own until you put it in another, and the projects of a Group are one
lane. A lane holds the chats of its projects and any chat that you, Flow or another agent put in it.
A chat can have a lane of its own too, which its threads go to with it. Ghostex AI and the chats
without a project are at Home, the first Space. The lanes are the same on all your computers while
Sidebar organization is on in Settings > Sync, and nothing here changes your projects, Groups or
Spaces. Ghostex Classic shows a chat where you put it: with another project, or on a line of its own.

Usage:
  ghostex lanes [--space <name>] [--all] [--hidden] [--json]
                                    What is at Home, then each Space's lanes with their chats, and
                                    who put a chat where it is
  ghostex lanes show <lane> [--json]
  ghostex lanes new [<name>] [--space <name>] [--project <project>...] [--chat <chat>...]
  ghostex lanes rename <lane> <name>         (--own-name gives it its project's name again)
  ghostex lanes merge <lane>... --into <lane>
                                    Put everything of one lane in another, which keeps its name
  ghostex lanes split <lane>        Give each of its projects a lane of its own again
  ghostex lanes delete <lane>       What was in it goes back where it was
  ghostex lanes move <lane> --above <lane> | --below <lane> | --top | --bottom
  ghostex lanes move <lane> --space <name>   (none takes it out of its Space)
  ghostex lanes add <lane> <project or chat>...
  ghostex lanes remove <project or chat>...  A project gets its own lane, a chat goes to No project
                                    (--to-project puts chats back in their project's lane)
  ghostex lanes own <chat> [--above <lane> | --below <lane>] [--space <name>]
                                    Give a chat, usually a coordinator, a lane of its own with its
                                    threads. It keeps working in its own project
  ghostex lanes projects [<words>] [--json]
                                    Where a project could be: in Ghostex on this computer, in the
                                    projects folder, on your other computers and on GitHub
  ghostex lanes open <project or folder> [--chat <chat>] [--json]
                                    For the coordinator that New lane started: its lane becomes the
                                    project's, or stands under it when another chat leads that one
  ghostex lanes coordinator <lane> <chat>    (--auto lets the lane pick it)
  ghostex lanes hide <lane>...      Take lanes off the list with their chats; nothing is closed, and
                                    Ghostex Classic keeps showing their projects
  ghostex lanes unhide <lane>...    Bring them back (`ghostex lanes --hidden` lists them too)
  ghostex lanes holds <space> [--json]
                                    The accounts, connected apps and browser sign-ins its chats use
  ghostex lanes holds <space> --on <account or app>... --off <account or app>...
                                    [--every-app] [--browser own|shared]
                                    Change them, for you and for agents alike
  ghostex lanes undo [<change id>]  Take back the last change, or that one
  ghostex lanes history [--json]    The last changes, who made them and when
  ghostex lanes suggestions [--json]        Lanes Flow thinks belong together
  ghostex lanes suggestions --yes <id>... --no <id>... --later <id>...
                                    Merge the ones that do, never suggest the others again, or ask
                                    again another day
  ghostex lanes guide               What Flow, the agent that keeps the lanes organized, follows

A lane is named by its name or its id, a project by its name or its id, a chat by its ref
(S…:P…:G…), its session id or its title. Every change prints what it did and the command that takes
it back; add --json for both as JSON.";
