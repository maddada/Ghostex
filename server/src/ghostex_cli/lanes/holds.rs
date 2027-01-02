//! `ghostex lanes holds`: the accounts, connected apps and browser sign-ins of a Space.

use ghostex_gx_core::flow_lanes::{flow_connected_apps, FlowEdit, FlowHeld, FlowSpaceRef};
use ghostex_settings_catalog::built_in_extensions::CONNECTORS;
use serde_json::{json, Value};

use crate::ghostex_cli::args::{multi_value_flag, Flags, ParsedArgs};
use crate::ghostex_cli::built_in_extensions::built_in_extension_enabled;
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{
    request_gxserver_rpc, resolve_local_gxserver_target, CliError, CliResult,
};

use super::change::{argument, send};
use super::load::load;
use super::pick::{one, pick};

/// Something to turn on or off, with what it can be called.
struct Held {
    names: Vec<String>,
    shown: String,
    on: bool,
    what: What,
}

enum What {
    Account(FlowHeld),
    App(FlowHeld),
}

pub(super) fn run(args: &[String], parsed: &ParsedArgs) -> CliResult<()> {
    let wanted = argument(parsed, 0, "a Space")?;
    let loaded = load()?;
    let space = loaded.space(wanted)?;
    if space.id.is_empty() {
        return Err(CliError::Other(
            "Lanes outside every Space have nothing of their own: their chats use what every chat uses.".to_string(),
        ));
    }
    let holds = read(&space)?;
    let apps = connected_apps()?;
    let (on, off) = (
        multi_value_flag(args, &["on"]),
        multi_value_flag(args, &["off"]),
    );
    let every = parsed.flags.truthy("every-app");
    let browser = parsed.flags.string_value("browser");
    if on.is_empty() && off.is_empty() && !every && browser.is_none() {
        match parsed.flags.truthy("json") {
            true => print_json(&json!({ "ok": true, "holds": holds, "apps": apps })),
            false => print(&holds, &apps),
        }
        return Ok(());
    }

    let all = held(&holds, &apps);
    let others: Vec<FlowHeld> = all
        .iter()
        .filter(|held| held.on)
        .filter_map(|held| match &held.what {
            What::App(app) => Some(app.clone()),
            What::Account(_) => None,
        })
        .collect();
    let mut edits = Vec::new();
    if every {
        edits.push(FlowEdit::SpaceEveryConnector {
            space: space.clone(),
        });
    }
    let named = on.iter().map(|name| (name, true));
    for (name, on) in named.chain(off.iter().map(|name| (name, false))) {
        let (found, _) = pick(&all, name, |held| {
            held.names.iter().map(String::as_str).collect()
        });
        if found.is_empty() {
            return Err(CliError::Other(format!(
                "There is no saved account or connected app called \"{name}\". `ghostex lanes holds \"{}\"` lists them.",
                space.name
            )));
        }
        let found = one(found, "account or connected app", name, |held| {
            held.shown.clone()
        })?;
        edits.push(match &found.what {
            What::Account(account) => FlowEdit::SpaceAccount {
                space: space.clone(),
                account: account.clone(),
                on,
            },
            What::App(app) => FlowEdit::SpaceConnector {
                space: space.clone(),
                app: app.clone(),
                on,
                others: others.clone(),
            },
        });
    }
    if let Some(browser) = browser {
        let own = match browser {
            "own" => true,
            "shared" => false,
            _ => return Err(CliError::Other(
                "--browser takes own or shared. A browser profile is picked in the app: right-click the Space, then Edit Space > Browser (Home: Accounts and connectors).".to_string(),
            )),
        };
        edits.push(FlowEdit::SpaceBrowser {
            space,
            own,
            profile: None,
        });
    }
    send(&loaded, edits, &parsed.flags)
}

fn read(space: &FlowSpaceRef) -> CliResult<Value> {
    let local = resolve_local_gxserver_target()?;
    let params = json!({ "space": space });
    let mut answer =
        request_gxserver_rpc(&local, "/api/readFlowLanes", &params, &Flags::default())?;
    Ok(answer.get_mut("holds").map(Value::take).unwrap_or_default())
}

/// None while Connectors is off: no chat gets any then.
fn connected_apps() -> CliResult<Vec<FlowHeld>> {
    if !built_in_extension_enabled(CONNECTORS) {
        return Ok(Vec::new());
    }
    let local = resolve_local_gxserver_target()?;
    let map = request_gxserver_rpc(
        &local,
        "/api/readConnectorsMap",
        &json!({}),
        &Flags::default(),
    )?;
    Ok(flow_connected_apps(&map))
}

fn rows<'a>(holds: &'a Value, list: &str) -> impl Iterator<Item = &'a Value> {
    holds[list].as_array().into_iter().flatten()
}

/// Whether the Space's chats get the app `id`.
fn gets(holds: &Value, id: &str) -> bool {
    match holds["connectors"].is_array() {
        true => rows(holds, "connectors").any(|app| app["id"] == id),
        false => !rows(holds, "elsewhere").any(|app| app == id),
    }
}

fn held(holds: &Value, apps: &[FlowHeld]) -> Vec<Held> {
    let accounts = rows(holds, "accounts").filter_map(|row| {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
        let account: FlowHeld = serde_json::from_value(row.clone()).ok()?;
        let agent = text("provider");
        Some(Held {
            names: vec![
                account.name.clone(),
                format!("{agent} {}", account.name),
                text("email"),
                account.id.clone(),
            ],
            shown: format!("{agent} {}", account.name),
            on: row["on"] == true,
            what: What::Account(account),
        })
    });
    let apps = apps.iter().map(|app| Held {
        // Two connections of one service carry the names the user gave them.
        names: std::iter::once(app.name.as_str())
            .chain(app.name.split_once(" \u{b7} ").map(|(_, label)| label))
            .chain([app.id.as_str()])
            .map(str::to_string)
            .collect(),
        shown: app.name.clone(),
        on: gets(holds, &app.id),
        what: What::App(app.clone()),
    });
    accounts.chain(apps).collect()
}

fn print(holds: &Value, apps: &[FlowHeld]) {
    let line = |on: bool, name: &str, note: &str| {
        let mark = if on { "[x]" } else { "[ ]" };
        println!("  {}", format!("{mark} {name}  {note}").trim_end());
    };
    println!("# {}", holds["space"]["name"].as_str().unwrap_or_default());
    println!("Accounts");
    let mut ticked = std::collections::BTreeSet::new();
    for row in rows(holds, "accounts") {
        let on = row["on"] == true;
        let agent = match row["provider"].as_str() {
            Some("codex") => "Codex",
            _ => "Claude",
        };
        if on {
            ticked.insert(agent);
        }
        let note = match row {
            row if row["here"] == false => ", not on this computer",
            row if row["off"] == true => ", turned off",
            row if row["manual"] == true => ", only when you pick it",
            _ => "",
        };
        let name = row["name"].as_str().unwrap_or_default();
        line(on, name, &format!("({agent}{note})"));
    }
    println!(
        "  {}",
        match (ticked.first(), ticked.len()) {
            (None, _) => "None ticked, so chats use any account.".to_string(),
            (Some(agent), 1) =>
                format!("{agent} chats use only the ticked ones and ask when they run out."),
            _ => "Chats use only the ticked ones and ask you when they run out.".to_string(),
        }
    );
    if built_in_extension_enabled(CONNECTORS) {
        println!("Connected apps");
        for app in apps {
            line(gets(holds, &app.id), &app.name, "");
        }
        println!(
            "  {}",
            match (apps.is_empty(), holds["connectors"].is_array()) {
                (true, _) => "None connected.",
                (_, true) => "Chats get the ticked apps. New ones stay off.",
                (_, false) => "Chats get the ticked apps. New ones are on too.",
            }
        );
    }
    let browser = &holds["browser"];
    let sign_ins = match browser["profile"]["name"].as_str() {
        _ if browser["own"].is_string() => "Its own sign-ins, apart from other Spaces",
        Some(profile) => profile,
        None => "Shared sign-ins, as in every Space",
    };
    println!("Browser\n  {sign_ins}");
}
