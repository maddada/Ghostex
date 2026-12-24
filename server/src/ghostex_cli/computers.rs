//! `--computer <name>` and session refs of another computer: requests go to this computer's
//! gxserver, which relays them over the connection the desktop app already has to that computer.

use serde_json::{json, Value};

use super::args::Flags;
use super::rpc::{request_gxserver_rpc, CliError, CliResult, Target};

/// `ghostex computers [--json]`: the computers this one's agents can reach.
pub(crate) fn run(args: &[String]) -> CliResult<()> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "-h" | "--help" | "help"))
    {
        println!("{}", HELP);
        return Ok(());
    }
    match args.first().map(String::as_str) {
        Some(verb @ ("wake" | "reconnect" | "rename" | "icon")) => {
            return super::agent_controls::computers(verb, &args[1..])
        }
        Some("check") => return super::device_checks::run(&args[1..]),
        Some("add") => return super::server_links_cli::add(&args[1..]),
        Some("remove") => return super::server_links_cli::remove(&args[1..]),
        Some("access") => return super::server_links_cli::access(&args[1..]),
        _ => {}
    }
    let json = args.iter().any(|arg| arg == "--json");
    let local = super::rpc::resolve_local_gxserver_target()?;
    let computers = connected_computers(&local);
    let (this_name, this_server_id) = this_computer(&local);
    // Each one's newest reading, asked now; `None` from a gxserver older than the readings.
    let states = super::free_computers::states(&Flags::default());
    let state_of = |id: &str| -> Option<&Value> {
        states
            .iter()
            .flatten()
            .find(|row| row["serverId"].as_str() == Some(id))
    };
    if json {
        let with_state = |mut row: Value, id: &str| {
            if let Some(state) = state_of(id) {
                for (to, from) in JSON_STATE {
                    row[to] = state[from].clone();
                }
            }
            row
        };
        super::output::print_json(&json!({
            "ok": true,
            "thisComputer": with_state(
                json!({ "name": this_name, "serverId": this_server_id }),
                this_server_id.as_deref().unwrap_or_default(),
            ),
            "computers": computers
                .iter()
                .map(|computer| with_state(json!({
                    "name": computer.name,
                    "serverId": computer.server_id,
                    "agentAccess": computer.agent_access,
                    "waitingForApproval": computer.waiting,
                }), &computer.server_id))
                .collect::<Vec<_>>(),
        }));
        return Ok(());
    }
    if let Some(states) = &states {
        print_states(states);
        println!();
    }
    println!(
        "This computer: {this_name} ({})\n",
        this_server_id.as_deref().unwrap_or("server id unknown")
    );
    if computers.is_empty() {
        println!(
            "No computer is connected to this one. Open Settings > Devices > Saved computers (`ghostex settings open --tab remoteMachines`) so the user can connect one."
        );
        return Ok(());
    }
    println!("NAME\tSERVER ID\tAGENT ACCESS");
    for computer in &computers {
        println!(
            "{}\t{}\t{}",
            computer.name,
            computer.server_id,
            match (&computer.waiting, computer.agent_access) {
                (Some(_), _) => "waiting for your approval",
                (None, true) => "on",
                (None, false) => "off",
            }
        );
    }
    for waiting in computers
        .iter()
        .filter_map(|computer| computer.waiting.as_deref())
    {
        println!("\n{waiting}");
    }
    super::server_links_cli::print_summary();
    Ok(())
}

/// What `--json` adds to each computer, by its name in `/api/listComputerStates`.
const JSON_STATE: [(&str, &str); 9] = [
    ("newWork", "newWork"),
    ("reason", "reason"),
    ("free", "free"),
    ("rule", "rule"),
    ("use", "state"),
    ("since", "since"),
    ("status", "line"),
    ("readingAgeMs", "ageMs"),
    ("reading", "reading"),
];

/// The table of what each computer can take now, one row per computer.
fn print_states(states: &[Value]) {
    use crate::free_computers::view;
    let mut rows = vec![[
        "COMPUTER",
        "NEW WORK",
        "YOU",
        "SINCE",
        "CPU",
        "MEMORY FREE",
        "STORAGE FREE",
        "GRAPHICS",
        "POWER",
        "RUNNING",
        "READ",
    ]
    .map(str::to_string)];
    for state in states {
        let word = |key: &str| state[key].as_str().unwrap_or_default().to_string();
        let reading = &state["reading"];
        let size = |key: &str| reading[key].as_u64().map(view::size);
        let of = |free: &str, total: &str| match (size(free), size(total)) {
            (Some(free), Some(total)) => {
                // "44 of 63 GB": the unit once when both have the same.
                match (free.split_once(' '), total.split_once(' ')) {
                    (Some((n, a)), Some((_, b))) if a == b => format!("{n} of {total}"),
                    _ => format!("{free} of {total}"),
                }
            }
            (Some(free), None) => free,
            _ => "-".to_string(),
        };
        let new_work = match (word("newWork").as_str(), word("reason")) {
            ("yes", _) => "yes".to_string(),
            ("unknown", _) => "when named".to_string(),
            ("light", reason) => format!("light only, {reason}"),
            (_, reason) => format!("no, {reason}"),
        };
        let you = match word("state").as_str() {
            "inUse" => "in use".to_string(),
            "away" => "away".to_string(),
            "notSure" => "can't tell".to_string(),
            _ if state["olderGhostex"] == true => "update to see this".to_string(),
            _ => word("line").to_lowercase(),
        };
        let graphics = view::graphics(reading)
            .into_iter()
            .map(|(name, free, _)| match free {
                Some(free) => format!("{name}, {}", view::size(free)),
                None => name,
            })
            .collect::<Vec<_>>()
            .join("; ");
        let or_dash = |text: String| {
            if text.is_empty() {
                "-".to_string()
            } else {
                text
            }
        };
        rows.push([
            word("name"),
            new_work,
            you,
            or_dash(state["since"].as_i64().map(view::clock).unwrap_or_default()),
            or_dash(
                reading["cpuPercent"]
                    .as_f64()
                    .map(|cpu| format!("{cpu:.0}%"))
                    .unwrap_or_default(),
            ),
            of("memoryFreeBytes", "memoryTotalBytes"),
            of("storageFreeBytes", "storageTotalBytes"),
            or_dash(graphics),
            or_dash(view::power(reading).unwrap_or_default().to_lowercase()),
            or_dash(
                reading["running"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
            ),
            or_dash(state["ageMs"].as_i64().map(view::age).unwrap_or_default()),
        ]);
    }
    let widths: Vec<usize> = (0..rows[0].len())
        .map(|column| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    for row in &rows {
        let line: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        println!("{}", line.join("  ").trim_end());
    }
}

const HELP: &str = "Usage: ghostex computers [--json]
       ghostex computers check [--json]
       ghostex computers add <code>
       ghostex computers remove <name> [--force]
       ghostex computers access <name> on|off
       ghostex computers reconnect <name>
       ghostex computers wake <name>
       ghostex computers rename <new name for this computer>|--default
       ghostex computers icon [<icon>|default]

Reconnect connects again to a saved computer right away. Wake asks the user first, then wakes a
sleeping computer on the same network that allows waking over the network; Ghostex learns how while
that computer is on and connected. The rules for when agents may start work there still apply.
Rename and icon change how this computer shows on every device. Each change is in ghostex changes.

Check reads local services and paired devices and tests active agent links from here.
A live channel can read the session list and exchange a temporary diagnostic message.
It never starts a model, writes to a chat or changes a connection.

Shows which computers are free for new work: whether the user is using each one and since when,
its processor, memory, storage, graphics card and power, how many sessions run there, and how old
the reading is. NEW WORK follows the user's rules in Settings > Coordinators > Where threads run:
  yes                 start any work there
  light only, in use  only reading and writing, no builds or tests (pass --light)
  no, your rule       set to Never: nothing starts there
  when named          its Ghostex is too old to say; it starts work only when you name it
Pass --computer auto to coordinator start-thread or agents create to use the free computer with
the most room that has this project and the agent, and tell the user where the work ran.

Then names this computer and its server id (the start of its session refs), and lists the computers
this one is connected to (Settings > Devices > Saved computers on either
computer, while the desktop app keeps the connection, or a server link). Agents on this computer
can start, message and read sessions on each one, and its agents can do the same here, unless its
Agent access switch is off.

Server links connect two computers without the desktop app, for example two servers that run only
gxserver. Run ghostex computer-code on one, then ghostex computers add <its code> on the other, in
your own terminal. You approve in Ghostex or on your phone, once for each computer, to let the
other's agents in; when the Ghostex app you approve the first one in owns both computers, that one
Approve links both ways. A terminal can't approve a link, so a computer with no owner yet (no
Ghostex app enrolled, no phone paired) can't take one: add says so at once, before anything waits,
and says to connect it from your other computer's Settings > Devices > Connect a Computer with its
code instead. The link stays up while both computers run gxserver. It gives no sign-in to either
computer. ghostex computers remove <name> ends it on both, and so does removing the computer from
either one's paired devices (Settings > Devices, or your phone). While a link still waits for your
approval, remove leaves it alone and says so; --force cancels it, and its code stops working.

  ghostex sessions --computer <name>                     Its sessions and projects (with ids)
  ghostex agents create <agent> --computer <name> --project-id <id> --task \"...\"
  ghostex agents send <ref> \"...\"                       A ref from that computer goes there by itself
  ghostex read-session-chat <ref> --last 2 --format text
  ghostex coordinator start-thread --computer <name> --title \"...\" --task \"...\" [--project-id <id>]
  ghostex coordinator promote <ref> --computer <name>   Make a session there a coordinator
  ghostex agent-hooks install --all --computer <name>   Its session resume hooks
  ghostex project status [--computer <name>]            This project's git state there and here

--computer takes the computer's name (or the start of it) or its server id. Both computers need
Ghostex 10.44 or later; agents there can start, message, read, sleep, wake and close sessions,
make one a coordinator, check or install Ghostex's hooks there, and read a project's git state
there, nothing else. An agent started there from here gets its missing hook installed on its own.";

/// This computer's name and server id (the one its session refs start with), as `project status`
/// names it: gxserver's own answer first, else the name pairing uses.
fn this_computer(local: &Target) -> (String, Option<String>) {
    let name = request_gxserver_rpc(
        local,
        "/api/listConnectedComputers",
        &json!({}),
        &Flags::default(),
    )
    .ok()
    .and_then(|answer| {
        answer
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
    })
    .filter(|name| !name.is_empty())
    .unwrap_or_else(crate::connected_computers::this_computer_name);
    (name, super::rpc::local_gxserver_server_id())
}

/// A computer this one is connected to, as `listConnectedComputers` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConnectedComputer {
    pub(crate) server_id: String,
    pub(crate) name: String,
    pub(crate) agent_access: bool,
    /// Connected, but the owner's approval that lets agents reach it still waits: what to approve
    /// and where, in gxserver's words (CDXC:RemoteMachines 2026-11-10 in connected_computers/registry.rs).
    pub(crate) waiting: Option<String>,
}

/// Every computer the local gxserver can relay to. An older gxserver without the endpoint has none.
pub(crate) fn connected_computers(local: &Target) -> Vec<ConnectedComputer> {
    let Ok(answer) = request_gxserver_rpc(
        local,
        "/api/listConnectedComputers",
        &json!({}),
        &Flags::default(),
    ) else {
        return Vec::new();
    };
    answer
        .get("computers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|computer| {
            Some(ConnectedComputer {
                server_id: computer.get("serverId")?.as_str()?.to_string(),
                name: computer
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                agent_access: computer
                    .get("agentAccess")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                waiting: computer
                    .get("waitingForApproval")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect()
}

/// The target that relays to `server_id` through the local gxserver.
pub(crate) fn relay_target(local: &Target, server_id: &str) -> Target {
    Target {
        base_url: crate::connected_computers::relay_base_url(&local.base_url, server_id),
        forward_plan: None,
        kind: "computer".to_string(),
        profile_id: None,
        server_id: Some(server_id.to_string()),
        tailcat_plan: None,
        token: local.token.clone(),
    }
}

/// Picks the computer `--computer` names: its server id, or its name (exactly, then the one
/// whose name starts with or contains it). `None` means this computer.
/// A computer's name as `--computer` compares it: lower case, with a typographic apostrophe
/// (macOS writes "Mohamad’s MacBook Pro") the same as the one a keyboard types ("Mohamad's").
fn name_key(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .replace(['\u{2019}', '\u{2018}', '\u{02bc}', '`'], "'")
}

pub(crate) fn pick_computer<'a>(
    computers: &'a [ConnectedComputer],
    wanted: &str,
    this_server_id: Option<&str>,
) -> CliResult<Option<&'a ConnectedComputer>> {
    let wanted = wanted.trim();
    if matches!(wanted, "local" | "this") || Some(wanted) == this_server_id {
        return Ok(None);
    }
    if let Some(computer) = computers.iter().find(|c| c.server_id == wanted) {
        return Ok(Some(computer));
    }
    let lower = name_key(wanted);
    // This computer's own name means this computer, as `this` does.
    if lower == name_key(&crate::connected_computers::this_computer_name())
        && !computers.iter().any(|c| name_key(&c.name) == lower)
    {
        return Ok(None);
    }
    let exact: Vec<_> = computers
        .iter()
        .filter(|c| name_key(&c.name) == lower)
        .collect();
    let matches = if exact.is_empty() {
        let starts: Vec<_> = computers
            .iter()
            .filter(|c| name_key(&c.name).starts_with(&lower))
            .collect();
        if starts.is_empty() {
            computers
                .iter()
                .filter(|c| name_key(&c.name).contains(&lower))
                .collect()
        } else {
            starts
        }
    } else {
        exact
    };
    match matches.as_slice() {
        [one] => Ok(Some(one)),
        [] => Err(CliError::Other(if computers.is_empty() {
            "No computer is connected to this one. Open Settings > Devices > Saved computers (`ghostex settings open --tab remoteMachines`) so the user can connect one and open it in the sidebar.".to_string()
        } else {
            format!(
                "No connected computer is called \"{wanted}\". Connected: {}.",
                describe(computers)
            )
        })),
        several => Err(CliError::Other(format!(
            "\"{wanted}\" matches more than one computer: {}. Use the full name or its server id.",
            several
                .iter()
                .map(|c| format!("{} ({})", c.name, c.server_id))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn describe(computers: &[ConnectedComputer]) -> String {
    computers
        .iter()
        .map(|c| format!("{} ({})", c.name, c.server_id))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The target for `--computer <wanted>`, or `None` when it names this computer.
pub(crate) fn computer_flag_target(local: &Target, wanted: &str) -> CliResult<Option<Target>> {
    let this_server_id = super::rpc::local_gxserver_server_id();
    let computers = connected_computers(local);
    let Some(computer) = pick_computer(&computers, wanted, this_server_id.as_deref())? else {
        return Ok(None);
    };
    require_agent_access(computer)?;
    Ok(Some(relay_target(local, &computer.server_id)))
}

/// A computer whose Agent access switch is off is refused here, plainly, before a verb looks for
/// a session there and finds none.
fn require_agent_access(computer: &ConnectedComputer) -> CliResult<()> {
    if let Some(waiting) = &computer.waiting {
        return Err(CliError::Other(waiting.clone()));
    }
    if computer.agent_access {
        return Ok(());
    }
    if super::server_links_cli::is_server_link(&computer.server_id) {
        return Err(CliError::Other(format!(
            "Agent access between this computer and {name} is off, so agents can't use its sessions. It is turned back on, on the computer that turned it off, with ghostex computers access {name} on there, or from its ••• menu in Settings > Devices > Pairing & access.",
            name = computer.name
        )));
    }
    Err(CliError::Other(format!(
        "Agent access between this computer and {name} is off, so agents can't use its sessions. It is turned back on from {name}'s ••• menu in Settings > Devices > Saved computers on the computer that connected to the other.",
        name = computer.name
    )))
}

/// `args` with `--computer <server id>` added when the session they name (what the verb's own
/// `session_selector_from_args` reads: `--session-id`, `--selector`, `--session`,
/// `--session-title`, `--target`, else the first positional) is a ref of a connected computer
/// and nothing already says where to go; `None` leaves them as they are.
///
/// CDXC:RemoteMachines 2026-11-03 WHY:
/// Most session verbs (`read-text`, `send-message`, `send-key`, `wait-for-text`, the session actions) resolve their selector in a session list and then call gxserver with only the session's project and session ids, so a ref of another computer was looked up on this one ("No matching session found"). Saying `--computer` for them before they run sends both the lookup and the call there, for every verb at once. The selector is read with the same parser the verbs use, so a flag's value (`--body-file x`) is never taken for it. Only a ref whose server is not this computer's costs the one extra local call that lists the connected computers.
pub(crate) fn args_for_session_on_another_computer(
    name: &str,
    args: &[String],
) -> Option<Vec<String>> {
    // These choose their computer themselves (agents, coordinator) or take no session.
    if matches!(
        name,
        "computers"
            | "project"
            | "autopilot"
            | "security"
            | "coordinator"
            | "orchestrator"
            | "agents"
            | "server"
            | "help"
    ) {
        return None;
    }
    let parsed = super::args::parse_args(args);
    if parsed.flags.contains("computer") || parsed.flags.contains("server") {
        return None;
    }
    let reference = super::selector::session_selector_from_args(&parsed.rest, &parsed.flags)?;
    if !super::rpc::is_gxserver_global_session_ref(&reference) {
        return None;
    }
    let server_id = reference.split(':').next()?.to_string();
    if super::rpc::local_gxserver_server_id().as_deref() == Some(server_id.as_str()) {
        return None;
    }
    let local = super::rpc::resolve_local_gxserver_target().ok()?;
    connected_computers(&local)
        .iter()
        .any(|computer| computer.server_id == server_id)
        .then(|| {
            let mut routed = args.to_vec();
            routed.push("--computer".to_string());
            routed.push(server_id);
            routed
        })
}

/// `error` from a verb that named a session ref this computer does not have, with the connected
/// computer that does have that session and the ref that reaches it. Any other error is returned
/// as it is.
///
/// CDXC:RemoteMachines 2026-11-12 WHY:
/// A coordinator was handed the Mac's server id with a session's ids for a chat that lives on the user's Windows computer. The ref named this Mac, so `read-session-chat` asked this Mac's gxserver and answered "This chat was closed somewhere else. Pick another one in the sidebar. (The session no longer exists.)", and the coordinator took the session for lost in an app relaunch and set out to restore it, while it was running on Windows the whole time. A ref of a connected computer already goes there (`args_for_session_on_another_computer`); a ref naming this computer, or a computer that is not connected, for a session this computer does not have now says where that session is. Only a failed verb pays for the lookup: one `findSessions` here and one per connected computer.
pub(crate) fn point_to_session_on_another_computer(args: &[String], error: CliError) -> CliError {
    let Some(hint) = session_on_another_computer_hint(args) else {
        return error;
    };
    match error {
        CliError::Rpc { message, response } => CliError::Rpc {
            message: format!("{message}\n{hint}"),
            response,
        },
        CliError::Connection(message) => CliError::Connection(format!("{message}\n{hint}")),
        CliError::Timeout {
            message,
            request_id,
            created,
        } => CliError::Timeout {
            message: format!("{message}\n{hint}"),
            request_id,
            created,
        },
        CliError::Other(message) => CliError::Other(format!("{message}\n{hint}")),
    }
}

fn session_on_another_computer_hint(args: &[String]) -> Option<String> {
    let parsed = super::args::parse_args(args);
    if parsed.flags.contains("computer") || parsed.flags.contains("server") {
        return None;
    }
    // `agents send <ref>` and the like take the ref after a subverb, so any argument that is a ref
    // counts, not only the one `session_selector_from_args` reads.
    let reference = args
        .iter()
        .map(|arg| arg.trim())
        .find(|arg| super::rpc::is_gxserver_global_session_ref(arg))?;
    let local = super::rpc::resolve_local_gxserver_target().ok()?;
    let this_server_id = super::rpc::local_gxserver_server_id();
    let computers = connected_computers(&local);
    let (found, named) = locate_session_elsewhere(
        reference,
        this_server_id.as_deref(),
        &computers,
        |target, routing_id| {
            let target = match target {
                None => local.clone(),
                Some(server_id) => relay_target(&local, server_id),
            };
            request_gxserver_rpc(
                &target,
                "/api/findSessions",
                &json!({ "selector": routing_id }),
                &Flags::default(),
            )
            .ok()
        },
    )?;
    Some(session_elsewhere_text(reference, &named, &found))
}

/// Which computer `reference` names, in words, and the connected computers that have its session
/// (with its title) when this computer does not. `find` answers `/api/findSessions` for a
/// `project:session` selector on this computer (`None`) or a connected one (`Some(server id)`).
fn locate_session_elsewhere<'a>(
    reference: &str,
    this_server_id: Option<&str>,
    computers: &'a [ConnectedComputer],
    find: impl Fn(Option<&str>, &str) -> Option<Value>,
) -> Option<(Vec<(&'a ConnectedComputer, Option<String>)>, String)> {
    let mut parts = reference.split(':');
    let (server_id, project_id, session_id) = (parts.next()?, parts.next()?, parts.next()?);
    // A connected computer's ref already went there, and its own answer stands.
    if computers
        .iter()
        .any(|computer| computer.server_id == server_id)
    {
        return None;
    }
    let routing_id = format!("{project_id}:{session_id}");
    // `None`: no answer. `Some(None)`: no such session there. `Some(Some(title))`: it is there.
    let session_in = |answer: Option<Value>| -> Option<Option<String>> {
        let answer = answer?;
        let row = answer
            .get("sessions")
            .and_then(Value::as_array)?
            .iter()
            .find(|row| {
                row.get("projectId").and_then(Value::as_str) == Some(project_id)
                    && row.get("sessionId").and_then(Value::as_str) == Some(session_id)
            });
        Some(row.map(|row| {
            row.get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string()
        }))
    };
    // Here it is (or this computer could not say): the verb's own error is the answer.
    if session_in(find(None, &routing_id)) != Some(None) {
        return None;
    }
    let found: Vec<_> = computers
        .iter()
        .filter(|computer| computer.agent_access && computer.waiting.is_none())
        .filter_map(|computer| {
            let title = session_in(find(Some(&computer.server_id), &routing_id))??;
            Some((computer, Some(title).filter(|title| !title.is_empty())))
        })
        .collect();
    if found.is_empty() {
        return None;
    }
    let named = if Some(server_id) == this_server_id {
        format!(
            "{} ({server_id})",
            crate::connected_computers::this_computer_name()
        )
    } else {
        format!(
            "{server_id}, which is not a computer connected to this one, so it was looked up here"
        )
    };
    Some((found, named))
}

fn session_elsewhere_text(
    reference: &str,
    named: &str,
    found: &[(&ConnectedComputer, Option<String>)],
) -> String {
    let mut parts = reference.split(':');
    let (_, project_id, session_id) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    let places = found
        .iter()
        .map(|(computer, title)| {
            let title = title
                .as_deref()
                .map(|title| format!(" (\"{title}\")"))
                .unwrap_or_default();
            format!(
                "{}: {}:{project_id}:{session_id}{title}",
                computer.name, computer.server_id
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "{reference} names {named}, which has no session {project_id}:{session_id}. That session is on {places}. Use that ref, or add --computer <name>."
    )
}

/// The session ref `args` name, read the way the verbs read it (for the routing test).
#[cfg(test)]
fn named_session(args: &[&str]) -> Option<String> {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let parsed = super::args::parse_args(&args);
    super::selector::session_selector_from_args(&parsed.rest, &parsed.flags)
}

/// The target for a session ref of `server_id` when it is a connected computer.
pub(crate) fn ref_target(local: &Target, server_id: &str) -> CliResult<Option<Target>> {
    let computers = connected_computers(local);
    let Some(computer) = computers
        .iter()
        .find(|computer| computer.server_id == server_id)
    else {
        return Ok(None);
    };
    require_agent_access(computer)?;
    Ok(Some(relay_target(local, server_id)))
}

/// CDXC:RemoteMachines 2026-11-28 WHY:
/// GitHub #789: a call to another computer that ran past the CLI's wait said only "gxserver at
/// …/api/computers/S62/relay did not answer /api/listProjects within 15000 ms", the same words
/// whether this computer's gxserver was too busy to pass it on, the connection was stalled or the
/// other computer was slow. The CLI now asks this computer's gxserver where its call is
/// (`/relay/status`, connected_computers/relay_watch.rs) and says which side it waited on; no
/// answer to that question within two seconds means this computer's gxserver is the slow one.
pub(super) fn relayed_timeout_error(
    target: &Target,
    pathname: &str,
    body: &Value,
    request_id: &str,
    timeout_ms: f64,
    named: Option<&str>,
) -> CliError {
    let ms = timeout_ms.max(0.0) as u64;
    // The name `--computer` gave, until this computer's gxserver says its own name for it.
    let server_id = named
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "true")
        .or(target.server_id.as_deref())
        .unwrap_or("the other computer");
    let status = crate::http_agent::answering_agent()
        .get(format!("{}/status?requestId={request_id}", target.base_url))
        .header("authorization", format!("Bearer {}", target.token))
        .header(
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            crate::constants::GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .config()
        .timeout_global(Some(std::time::Duration::from_millis(2_000)))
        .build()
        .call()
        .ok()
        .map(super::rpc::status_and_json_body);
    let result = match &status {
        Some((true, _, Some(envelope))) => envelope.get("result"),
        _ => None,
    };
    let text = |key: &str| {
        result
            .and_then(|result| result.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let computer = text("computerName").unwrap_or(server_id);
    let mut created = None;
    let mut message = match (status.is_some(), text("state")) {
        (false, _) => format!(
            "This computer's Ghostex is the slow side: it did not answer {pathname} for {computer} within {ms} ms, and it does not answer a quick check either. It is running but busy; the request may still complete."
        ),
        (true, Some("localPrep" | "unknown")) => format!(
            "This computer's Ghostex is the slow side: after {ms} ms it had not passed {pathname} on to {computer} yet. The request may still complete."
        ),
        (true, Some("otherComputerSlow")) => format!(
            "{computer} is the slow side: it has {pathname} and had not finished it after {ms} ms, while it answers a quick check over the same connection. The request may still complete."
        ),
        (true, Some("connectionStalled")) => format!(
            "The connection to {computer} is the slow side: {pathname} went out, nothing came back within {ms} ms, and {computer} does not answer a quick check either (the link to it, or its Ghostex, is stalled). The request may still complete."
        ),
        (true, Some("completed")) => {
            if text("outcome") != Some("ok") {
                if let Some(error) = text("error") {
                    return CliError::Other(error.to_string());
                }
            }
            created = result.and_then(|result| result.get("created")).cloned();
            format!(
                "{computer} was slow: it finished {pathname} just after the {ms} ms the CLI waited."
            )
        }
        // An older gxserver here, which has no `/relay/status`.
        (true, _) => format!(
            "{computer} did not answer {pathname} through this computer's Ghostex within {ms} ms. The request may still complete."
        ),
    };
    super::rpc::append_send_retry_hint(&mut message, pathname, body);
    CliError::Timeout {
        message,
        request_id: Some(request_id.to_string()),
        created,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_matches_with_either_apostrophe() {
        let computers = vec![ConnectedComputer {
            server_id: "S5m".into(),
            name: "Mohamad\u{2019}s MacBook Pro (2)".into(),
            agent_access: true,
            waiting: None,
        }];
        for typed in [
            "Mohamad's MacBook Pro (2)",
            "mohamad\u{2019}s macbook",
            "Mohamad's",
        ] {
            let picked = pick_computer(&computers, typed, Some("S9l")).unwrap();
            assert_eq!(picked.map(|c| c.server_id.as_str()), Some("S5m"), "{typed}");
        }
    }

    fn computers() -> Vec<ConnectedComputer> {
        vec![
            ConnectedComputer {
                server_id: "S4k".into(),
                name: "Omarchy".into(),
                agent_access: true,
                waiting: None,
            },
            ConnectedComputer {
                server_id: "S7a".into(),
                name: "Windows PC".into(),
                agent_access: true,
                waiting: None,
            },
            ConnectedComputer {
                server_id: "S2b".into(),
                name: "Windows Laptop".into(),
                agent_access: false,
                waiting: None,
            },
        ]
    }

    #[test]
    fn a_computer_is_named_by_id_name_or_the_start_of_its_name() {
        let computers = computers();
        let pick = |wanted| {
            pick_computer(&computers, wanted, Some("S9l"))
                .unwrap()
                .map(|c| c.server_id.clone())
        };
        assert_eq!(pick("S4k").as_deref(), Some("S4k"));
        assert_eq!(pick("omarchy").as_deref(), Some("S4k"));
        assert_eq!(pick("oma").as_deref(), Some("S4k"));
        assert_eq!(pick("pc").as_deref(), Some("S7a"));
        assert_eq!(pick("local"), None);
        assert_eq!(pick("S9l"), None);
    }

    #[test]
    fn an_unknown_or_ambiguous_computer_says_which_ones_there_are() {
        let computers = computers();
        let error = pick_computer(&computers, "mac", None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("Omarchy (S4k)"), "{error}");
        let error = pick_computer(&computers, "windows", None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("more than one"), "{error}");
        let error = pick_computer(&[], "omarchy", None).unwrap_err().to_string();
        assert!(error.contains("Settings > Devices"), "{error}");
    }

    /// `findSessions` answers: Windows (S7a) has P7:G9, this computer (S9l) and Omarchy do not.
    fn find_on(target: Option<&str>, routing_id: &str) -> Option<Value> {
        assert_eq!(routing_id, "P7:G9");
        Some(match target {
            Some("S7a") => json!({ "sessions": [
                { "projectId": "P7", "sessionId": "G1", "title": "Other" },
                { "projectId": "P7", "sessionId": "G9", "title": "Coordinator" },
            ] }),
            _ => json!({ "sessions": [] }),
        })
    }

    #[test]
    fn a_ref_naming_this_computer_for_a_session_on_another_says_where_it_is() {
        let computers = computers();
        let (found, named) =
            locate_session_elsewhere("S9l:P7:G9", Some("S9l"), &computers, find_on).unwrap();
        let text = session_elsewhere_text("S9l:P7:G9", &named, &found);
        assert_eq!(
            text,
            format!(
                "S9l:P7:G9 names {} (S9l), which has no session P7:G9. That session is on Windows PC: S7a:P7:G9 (\"Coordinator\"). Use that ref, or add --computer <name>.",
                crate::connected_computers::this_computer_name()
            )
        );
        // A server id no connected computer has was looked up here too.
        let (_, named) =
            locate_session_elsewhere("S1x:P7:G9", Some("S9l"), &computers, find_on).unwrap();
        assert!(
            named.starts_with("S1x, which is not a computer connected"),
            "{named}"
        );
    }

    #[test]
    fn no_hint_when_the_session_is_here_unknown_or_the_ref_went_to_its_computer() {
        let computers = computers();
        // A connected computer's ref went there; its own answer stands.
        assert!(locate_session_elsewhere("S7a:P7:G9", Some("S9l"), &computers, find_on).is_none());
        // This computer has it, or could not say: the verb's own error is the answer.
        let here = |_: Option<&str>, _: &str| {
            Some(json!({ "sessions": [{ "projectId": "P7", "sessionId": "G9" }] }))
        };
        assert!(locate_session_elsewhere("S9l:P7:G9", Some("S9l"), &computers, here).is_none());
        let silent = |_: Option<&str>, _: &str| None;
        assert!(locate_session_elsewhere("S9l:P7:G9", Some("S9l"), &computers, silent).is_none());
        // Nowhere at all.
        let nowhere = |_: Option<&str>, _: &str| Some(json!({ "sessions": [] }));
        assert!(locate_session_elsewhere("S9l:P7:G9", Some("S9l"), &computers, nowhere).is_none());
        // A computer whose Agent access is off is not asked.
        let only_laptop = |target: Option<&str>, _: &str| match target {
            Some("S2b") => Some(json!({ "sessions": [{ "projectId": "P7", "sessionId": "G9" }] })),
            _ => Some(json!({ "sessions": [] })),
        };
        assert!(
            locate_session_elsewhere("S9l:P7:G9", Some("S9l"), &computers, only_laptop).is_none()
        );
    }

    #[test]
    fn the_session_a_verb_names_is_found_after_flags_that_take_a_value() {
        assert_eq!(
            named_session(&["--body-file", "x.md", "S4k:P1:G2", "--lines", "3"]).as_deref(),
            Some("S4k:P1:G2")
        );
        assert_eq!(
            named_session(&["--lines", "3", "S4k:P1:G2"]).as_deref(),
            Some("S4k:P1:G2")
        );
        assert_eq!(
            named_session(&["hello", "--session-id", "S4k:P1:G2"]).as_deref(),
            Some("S4k:P1:G2")
        );
        assert_eq!(
            named_session(&["S4k:P1:G2", "some text"]).as_deref(),
            Some("S4k:P1:G2")
        );
    }

    #[test]
    fn a_relay_target_goes_to_the_local_gxserver_with_its_own_token() {
        let local = Target {
            base_url: "http://127.0.0.1:58744".into(),
            forward_plan: None,
            kind: "local".into(),
            profile_id: None,
            server_id: None,
            tailcat_plan: None,
            token: "local-token".into(),
        };
        let target = relay_target(&local, "S4k");
        assert_eq!(
            target.base_url,
            "http://127.0.0.1:58744/api/computers/S4k/relay"
        );
        assert_eq!(target.token, "local-token");
        assert!(!super::super::rpc::is_local_gxserver_target(&target));
    }
}
