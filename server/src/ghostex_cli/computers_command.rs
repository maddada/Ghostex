use super::computers::connected_computers;
use serde_json::{json, Value};

use super::args::Flags;
use super::rpc::{request_gxserver_rpc, CliResult, Target};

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
        Some("add") => {
            super::computers::refuse_other_computer(&args[1..], "ghostex computers add")?;
            return super::server_links_cli::add(&args[1..]);
        }
        Some("remove") => {
            super::computers::refuse_other_computer(&args[1..], "ghostex computers remove")?;
            return super::server_links_cli::remove(&args[1..]);
        }
        Some("access") => {
            super::computers::refuse_other_computer(&args[1..], "ghostex computers access")?;
            return super::server_links_cli::access(&args[1..]);
        }
        _ => {}
    }
    super::computers::refuse_other_computer(args, "ghostex computers")?;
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
