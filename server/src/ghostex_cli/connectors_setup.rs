//! `ghostex connectors how | setup | check | open | guide`: what an agent runs to connect a
//! service for the user the best way (guide/connectors.md), check what works, and hand the steps
//! that need the user's hands (a browser sign-in, an admin's approval, Settings) to the user as a
//! to-do above the chat (`ghostex needs-you`) or by opening Settings › Connectors for them. No step
//! ever asks for or types a password: every sign-in happens on the service's own page.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User: "allow agents like Ghostex AI to be able to configure connections for me and add a guide about these features so any agent the user uses can help him connect stuff correctly or tell him to go to settings to connect slack/google etc and what's best way for each one based on different criteria". So `how` says the best way for one service in this workspace (from Settings › Connectors' own catalog, decision 4 for Slack and decision 7 for a Claude login's own claude.ai connector), `setup` does it, and each sign-in it starts inside a Ghostex chat becomes a Needs you to-do with the link, cleared by `--wait` once the sign-in lands.
//! SEE-ALSO: server/src/connectors/owner_only.rs (what agents may change), server/src/ghostex_cli/guide/connectors.md (the chapter).

use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::args::Flags;
use super::connectors::slow;
use super::rpc::{self, CliError, CliResult};

/// The Connectors chapter of the guide (`ghostex connectors guide`, `ghostex guide connectors`).
pub const CONNECTORS_GUIDE_MD: &str = include_str!("guide/connectors.md");

/// How long `--wait` waits for a sign-in when it names no minutes.
const DEFAULT_WAIT_MINUTES: u64 = 10;
const POLL_EVERY: Duration = Duration::from_secs(3);

/// Settings › Connectors' sections `open` reaches, by the Settings search row that shows each.
const SECTIONS: &[(&str, &str)] = &[
    ("map", "connectorsMap"),
    ("services", "connectorsConnectService"),
    ("start", "connectorsStartWhenUsed"),
    ("composio", "composioSignIn"),
    ("sources", "composioSignIn"),
    ("executor", "executorCli"),
    ("cli", "connectorCliSignIns"),
    ("gh", "connectorCliSignIns"),
    ("gws", "connectorCliSignIns"),
    ("rules", "connectorRulesDefault"),
];

fn text<'a>(value: &'a Value, pointer: &str) -> &'a str {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn truthy(value: &Value, pointer: &str) -> bool {
    value.pointer(pointer).and_then(Value::as_bool) == Some(true)
}

/// `/api/readConnectors` for the workspace the command is about: `--workspace`, else the calling
/// chat's own (gxserver names it), else the default one. Answers the whole reply and the workspace.
fn read(params: &Map<String, Value>, flags: &Flags, recheck: bool) -> CliResult<(Value, Value)> {
    let mut asked = params.clone();
    if recheck {
        asked.insert("recheckApps".to_string(), json!("wait"));
    }
    let flags = if recheck { slow(flags) } else { flags.clone() };
    let all = rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(asked), &flags)?;
    let workspaces = all
        .get("workspaces")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let own = all.get("callerWorkspaceId").and_then(Value::as_str);
    let workspace = workspaces
        .iter()
        .find(|workspace| own.is_some_and(|own| text(workspace, "/workspaceId") == own))
        .or_else(|| {
            workspaces.iter().find(|workspace| {
                text(workspace, "/workspaceId") == crate::workspaces::DEFAULT_WORKSPACE_ID
            })
        })
        .or_else(|| workspaces.first())
        .cloned()
        .ok_or_else(|| CliError::Other("No workspace has connectors here.".to_string()))?;
    Ok((all, workspace))
}

/// Params naming the workspace read, so every call after the read lands in it.
fn in_workspace(params: &Map<String, Value>, workspace: &Value) -> Map<String, Value> {
    let mut params = params.clone();
    params.insert(
        "workspaceId".to_string(),
        json!(text(workspace, "/workspaceId")),
    );
    params
}

/// A service as the command treats it: one of Settings' Connect dialog's (`serverCatalog`), or
/// any other name as a Composio app.
struct Service {
    id: String,
    name: String,
    /// `server`, `gh`, `composio`, `slack` or `custom`.
    path: String,
    composio_app: Option<String>,
    why: String,
    known: bool,
}

fn find_service(all: &Value, wanted: &str) -> CliResult<Service> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return Err(CliError::Other(
            "Name the service, like linear, gmail, slack or github.".to_string(),
        ));
    }
    if wanted.starts_with("https://") || wanted.starts_with("http://") {
        return Ok(Service {
            id: wanted.to_string(),
            name: wanted.to_string(),
            path: "custom".to_string(),
            composio_app: None,
            why: String::new(),
            known: false,
        });
    }
    let key = crate::connectors::connector_service_key(wanted);
    if matches!(key.as_str(), "google" | "googleworkspace" | "gsuite") {
        return Err(CliError::Other(
            "Google has one connection per app: name gmail, googlecalendar or googledrive (the guide's Google part: ghostex connectors guide).".to_string(),
        ));
    }
    let catalog = all
        .get("serverCatalog")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let known = catalog.iter().find(|entry| {
        text(entry, "/id") == key
            || crate::connectors::connector_service_key(text(entry, "/name")) == key
    });
    Ok(match known {
        Some(entry) => Service {
            id: text(entry, "/id").to_string(),
            name: text(entry, "/name").to_string(),
            path: text(entry, "/path").to_string(),
            composio_app: entry
                .get("composioApp")
                .and_then(Value::as_str)
                .map(str::to_string),
            why: text(entry, "/why").to_string(),
            known: true,
        },
        None => Service {
            name: wanted.to_string(),
            composio_app: Some(key.clone()),
            id: key,
            path: "composio".to_string(),
            why: "Ghostex has no direct way for it; Composio has hundreds of apps.".to_string(),
            known: false,
        },
    })
}

/// The workspace's server connections to `service`.
fn connections_for<'a>(workspace: &'a Value, service: &Service) -> Vec<&'a Value> {
    workspace
        .pointer("/servers/connections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|connection| {
            text(connection, "/service") == service.id || text(connection, "/url") == service.id
        })
        .collect()
}

fn composio_connected(workspace: &Value, app: &str) -> bool {
    workspace
        .pointer("/composio/apps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|entry| text(entry, "/slug") == app && truthy(entry, "/connected"))
}

/// Where the service stands in the workspace, in one line, and whether it works now.
fn standing(workspace: &Value, service: &Service) -> (bool, String) {
    let mut ways = Vec::new();
    let mut broken = Vec::new();
    for connection in connections_for(workspace, service) {
        let name = text(connection, "/name");
        if truthy(connection, "/signedIn") {
            match connection.get("toolCount").and_then(Value::as_u64) {
                Some(count) => ways.push(format!("its own server as \"{name}\" ({count} tools)")),
                None => ways.push(format!("its own server as \"{name}\"")),
            }
        } else {
            broken.push(format!(
                "\"{name}\" needs a sign-in again (ghostex connectors reconnect \"{name}\")"
            ));
        }
    }
    if let Some(app) = &service.composio_app {
        if composio_connected(workspace, app) {
            ways.push("Composio".to_string());
        }
    }
    if service.id == "github" && truthy(workspace, "/cli/gh/signedIn") {
        ways.push("the workspace's gh sign-in".to_string());
    }
    if service.id == "slack" {
        let accounts: Vec<String> = workspace
            .pointer("/claudeSlack/accounts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|account| text(account, "/state") == "signedIn")
            .map(|account| text(account, "/label").to_string())
            .collect();
        if !accounts.is_empty() {
            ways.push(format!(
                "Claude accounts signed in to it ({}; other agents don't get it)",
                accounts.join(", ")
            ));
        }
    }
    let works = !ways.is_empty();
    let mut line = if works {
        format!("connected through {}", ways.join(" and "))
    } else {
        "not connected in the Connectors Hub".to_string()
    };
    if !broken.is_empty() {
        line.push_str(&format!("; {}", broken.join("; ")));
    }
    (works, line)
}

/// The agent accounts that already reach the service on their own (a Claude login's claude.ai
/// connector, or the agent's own MCP settings), from the map.
fn own_reach(
    params: &Map<String, Value>,
    flags: &Flags,
    workspace_id: &str,
    service: &Service,
) -> Vec<String> {
    let mut params = params.clone();
    params.insert("workspaceId".to_string(), json!(workspace_id));
    let Ok(map) = rpc::call_gxserver_rpc(
        "/api/readConnectorsMap",
        &Value::Object(params),
        &slow(flags),
    ) else {
        return Vec::new();
    };
    let Some(workspace) = map
        .get("workspaces")
        .and_then(Value::as_array)
        .and_then(|all| {
            all.iter()
                .find(|w| text(w, "/workspaceId") == workspace_id)
                .or(all.first())
        })
    else {
        return Vec::new();
    };
    let Some(row) = workspace
        .get("rows")
        .and_then(Value::as_array)
        .and_then(|rows| rows.iter().find(|row| text(row, "/service") == service.id))
    else {
        return Vec::new();
    };
    let agents = workspace
        .get("agents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut reach = Vec::new();
    for agent in &agents {
        let id = text(agent, "/id");
        let ways: Vec<&str> = row
            .pointer(&format!("/cells/{id}/ways"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let label = text(agent, "/label");
        // Both load only when the hub shares it as well (Q2122).
        let both = if ways.contains(&"hub") {
            " too (both load)"
        } else {
            ""
        };
        if ways.contains(&"claudeAi") {
            reach.push(format!("{label}: its own claude.ai connector{both}"));
        } else if ways.contains(&"own") {
            reach.push(format!("{label}: its own MCP settings{both}"));
        }
    }
    reach
}

/// The best way for `service`, as lines for the agent, and the command that does it.
fn best_way(service: &Service, composio_signed_in: bool) -> (Vec<String>, String) {
    let setup = format!("ghostex connectors setup {}", service.id);
    match service.path.as_str() {
        "server" => (
            vec![
                format!("Best way: {}'s own server on the Connectors Hub: one sign-in in the browser on this computer, and every agent in this workspace gets it.", service.name),
                format!("Also possible: Composio (ghostex connectors setup {} --via composio), or each agent's own connector settings.", service.id),
            ],
            setup,
        ),
        "gh" => (
            vec![
                "Best way: the workspace's GitHub CLI sign-in: one code in the browser, and every agent here uses gh as that account.".to_string(),
                "Also possible: Composio's GitHub tools (ghostex connectors setup github --via composio).".to_string(),
            ],
            setup,
        ),
        "slack" => (
            vec![
                "Two ways:".to_string(),
                "- On the user's Claude accounts: the user signs each one in under Settings > Connectors > Connect app > Slack, once per workspace and computer. Usually needs no new approval where Slack already allows Claude.".to_string(),
                "- Composio, once for every agent: the Slack admin must approve Composio's Slack app (or the user is the admin).".to_string(),
                "Ask the user which. setup puts that question above the chat.".to_string(),
            ],
            setup,
        ),
        "custom" => (
            vec![
                "A server by its address is added by the user: Settings > Connectors > Connect app > Custom MCP server.".to_string(),
            ],
            "ghostex connectors open services".to_string(),
        ),
        _ => {
            let mut lines = vec![format!("Best way: Composio, signed in once for this workspace, then {} connected there. {}", service.name, service.why)];
            if !composio_signed_in {
                lines.push("This workspace isn't signed in to Composio yet: setup does that first.".to_string());
            }
            if matches!(service.id.as_str(), "gmail" | "googlecalendar" | "googledrive") {
                lines.push("For an agent that works in the terminal: the workspace's gws sign-in (ghostex connectors gws sign-in) also reaches Google; it needs a Google Cloud OAuth client.".to_string());
            }
            if !service.known {
                lines.push(format!("If Composio has no app called \"{}\", the service's own MCP server can be added by the user in Settings > Connectors.", service.id));
            }
            (lines, setup)
        }
    }
}

/// `how <service>`: where the service stands and the best way to connect it here.
pub(super) fn how(rest: &[String], params: Map<String, Value>, flags: &Flags) -> CliResult<()> {
    let (all, workspace) = read(&params, flags, false)?;
    let service = find_service(&all, &rest.join(" "))?;
    let workspace_id = text(&workspace, "/workspaceId").to_string();
    println!("{} (workspace {})", service.name, text(&workspace, "/name"));
    let (works, line) = standing(&workspace, &service);
    println!("Now: {line}.");
    let reach = own_reach(&params, flags, &workspace_id, &service);
    if !reach.is_empty() {
        println!("Already reaches on its own: {}.", reach.join("; "));
    }
    let (lines, next) = best_way(&service, truthy(&workspace, "/composio/signedIn"));
    for line in lines {
        println!("{line}");
    }
    if works {
        println!(
            "Next: nothing to connect. Check it with: ghostex connectors check {}",
            service.id
        );
    } else {
        println!("Next: {next}");
    }
    Ok(())
}

/// A step only the user can do: printed with its link, opened in this computer's browser, and,
/// inside a Ghostex chat, put above the chat box as a Needs you to-do. Answers the to-do's tag.
pub(super) struct UserStep<'a> {
    pub(super) title: String,
    pub(super) url: &'a str,
    pub(super) code: Option<&'a str>,
    /// The page sends the browser back to this computer, so it must be opened here.
    pub(super) this_computer_only: bool,
}

pub(super) fn hand_to_user(
    step: UserStep<'_>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
) -> CliResult<Option<String>> {
    println!("{}: {}", step.title, step.url);
    if let Some(code) = step.code {
        println!("The page asks for the code {code}.");
    }
    if open {
        open_in_browser(step.url)?;
    }
    let Some((project_id, session_id)) =
        super::notify::session_reference_from_environment().filter(|_| !flags.contains("no-todo"))
    else {
        return Ok(None);
    };
    // A sign-in started again replaces its earlier to-do, whose link no longer works.
    if let Ok(open_items) = rpc::call_gxserver_rpc(
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
        &json!({ "projectId": project_id, "sessionId": session_id, "op": "list" }),
        flags,
    ) {
        for item in open_items
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if text(item, "/title") == step.title {
                let _ = rpc::call_gxserver_rpc(
                    crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
                    &json!({ "projectId": project_id, "sessionId": session_id, "op": "drop", "tag": text(item, "/tag") }),
                    flags,
                );
            }
        }
    }
    let mut detail = format!("[Open the page]({})", step.url);
    if let Some(code) = step.code {
        detail.push_str(&format!(" and enter the code `{code}`"));
    }
    detail.push_str(". Sign in on the service's own page; nobody needs your password here.");
    if step.this_computer_only {
        detail.push_str(
            " Open it in a browser on this computer: the page comes back to Ghostex here.",
        );
    }
    let params = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "op": "add",
        "title": step.title,
        "detail": detail,
    });
    match rpc::call_gxserver_rpc(
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
        &params,
        flags,
    ) {
        Ok(answer) => {
            let tag = text(&answer, "/tag").to_string();
            println!("{tag} is above the chat with the link for the user.");
            Ok(Some(tag).filter(|tag| !tag.is_empty()))
        }
        Err(error) => {
            eprintln!("Couldn't add the to-do above the chat: {error}");
            Ok(None)
        }
    }
}

/// Puts a question with buttons above the chat (Slack's two ways); the user's pick arrives as a
/// message.
fn ask_user(title: &str, detail: &str, answers: &[&str], flags: &Flags) -> CliResult<bool> {
    let Some((project_id, session_id)) = super::notify::session_reference_from_environment() else {
        return Ok(false);
    };
    let params = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "op": "add",
        "title": title,
        "detail": detail,
        "answers": answers,
    });
    let answer = rpc::call_gxserver_rpc(
        crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
        &params,
        flags,
    )?;
    let tag = text(&answer, "/tag");
    println!("{tag} is above the chat with the two ways; the user's pick arrives as a message (\"{tag}: <pick>\").");
    Ok(true)
}

/// The minutes `--wait` asks for, if it was given.
fn wait_minutes(flags: &Flags) -> Option<u64> {
    if !flags.contains("wait") {
        return None;
    }
    Some(
        flags
            .number("wait")
            .filter(|minutes| *minutes >= 1.0)
            .map(|minutes| minutes.min(60.0) as u64)
            .unwrap_or(DEFAULT_WAIT_MINUTES),
    )
}

/// With `--wait`, waits for `done` (read again every few seconds) and clears the to-do; without
/// it, says how to check later. Answers whether it is done.
pub(super) fn follow(
    flags: &Flags,
    tag: Option<&str>,
    check: &str,
    done: &dyn Fn() -> CliResult<Option<String>>,
) -> CliResult<bool> {
    let Some(minutes) = wait_minutes(flags) else {
        println!("Once the user is done: {check}");
        return Ok(false);
    };
    println!(
        "Waiting up to {minutes} minute{} for the user…",
        if minutes == 1 { "" } else { "s" }
    );
    let deadline = Instant::now() + Duration::from_secs(minutes * 60);
    loop {
        std::thread::sleep(POLL_EVERY);
        if let Some(said) = done()? {
            println!("{said}");
            if let (Some(tag), Some((project_id, session_id))) =
                (tag, super::notify::session_reference_from_environment())
            {
                let _ = rpc::call_gxserver_rpc(
                    crate::session_needs_you::SESSION_NEEDS_YOU_ENDPOINT,
                    &json!({ "projectId": project_id, "sessionId": session_id, "op": "done", "tag": tag }),
                    flags,
                );
            }
            return Ok(true);
        }
        if Instant::now() >= deadline {
            println!("Not done yet. Check later with: {check}");
            return Ok(false);
        }
    }
}

/// `setup <service> [--via server|composio|gh] [--name <name>] [--wait [minutes]] [--no-open]
/// [--no-todo]`: connects the service the best way for this workspace.
pub(super) fn setup(
    rest: &[String],
    params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
) -> CliResult<()> {
    // `--wait linear` read the service as the minutes.
    let mut wanted = rest.join(" ");
    if wanted.trim().is_empty() {
        if let Some(value) = flags
            .string_value("wait")
            .filter(|value| value.parse::<f64>().is_err())
        {
            wanted = value.to_string();
        }
    }
    let (all, workspace) = read(&params, flags, true)?;
    let mut service = find_service(&all, &wanted)?;
    if let Some(via) = flags.string_value("via") {
        service.path = match via {
            "server" | "composio" | "gh" => via.to_string(),
            other => {
                return Err(CliError::Other(format!(
                    "--via takes server, composio or gh, not \"{other}\"."
                )))
            }
        };
    }
    let params = in_workspace(&params, &workspace);
    let check = format!("ghostex connectors check {}", service.id);
    let (works, line) = standing(&workspace, &service);
    if works && !flags.contains("via") {
        println!(
            "{} is already {line}. Nothing to do; check it with: {check}",
            service.name
        );
        return Ok(());
    }
    match service.path.as_str() {
        "server" => setup_server(&service, &workspace, params, flags, open, open_in_browser, &check),
        "gh" => setup_gh(params, flags, open, open_in_browser, &check),
        "slack" => {
            let (lines, _) = best_way(&service, truthy(&workspace, "/composio/signedIn"));
            for line in &lines {
                println!("{line}");
            }
            let asked = ask_user(
                "Pick how to connect Slack",
                "**On your Claude accounts**: you sign each Claude account in to this workspace's Slack, once per computer. Usually needs no new approval where Slack already allows Claude.\n\n**Composio for every agent**: one setup that every agent in this workspace gets, but your Slack admin must approve Composio's Slack app (or you are the admin).",
                &["On my Claude accounts", "Composio for every agent"],
                flags,
            )?;
            if !asked {
                println!("Ask the user which. For Composio: ghostex connectors setup slack --via composio");
            } else {
                println!("If they pick Composio: ghostex connectors setup slack --via composio. For their Claude accounts, open it for them with `ghostex connectors open services` and point them to Connect app > Slack.");
            }
            Ok(())
        }
        "custom" => Err(CliError::Other(format!(
            "A server by its address is added by the user. Open it for them with `ghostex connectors open services` (Connect app > Custom MCP server) and tell them the address, {}.",
            service.id
        ))),
        _ => setup_composio(&service, &workspace, params, flags, open, open_in_browser, &check),
    }
}

fn setup_server(
    service: &Service,
    workspace: &Value,
    mut params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
    check: &str,
) -> CliResult<()> {
    if service.path == "server" && !service.known {
        return Err(CliError::Other(format!(
            "Ghostex knows no server of its own for \"{}\". Try ghostex connectors setup {} --via composio.",
            service.name, service.id
        )));
    }
    // A connection that only needs its sign-in again is signed in again, not added twice.
    let existing = connections_for(workspace, service)
        .into_iter()
        .find(|connection| !truthy(connection, "/signedIn"))
        .filter(|_| !flags.contains("name"))
        .map(|connection| text(connection, "/id").to_string());
    let result = match existing {
        Some(id) => {
            params.insert("connection".to_string(), json!(id));
            rpc::call_gxserver_rpc(
                "/api/signInConnectorServer",
                &Value::Object(params.clone()),
                &slow(flags),
            )?
        }
        None => {
            params.insert("server".to_string(), json!(service.id));
            if let Some(name) = flags.string_value("name") {
                params.insert("name".to_string(), json!(name));
            }
            rpc::call_gxserver_rpc(
                "/api/addConnectorServer",
                &Value::Object(params.clone()),
                &slow(flags),
            )?
        }
    };
    server_sign_in_step(&result, params, flags, open, open_in_browser, check)
}

/// After `/api/addConnectorServer` or `/api/signInConnectorServer`: the sign-in for the user, and
/// with `--wait` the wait for it. Shared with `add` and `reconnect`.
pub(super) fn server_sign_in_step(
    result: &Value,
    mut params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
    check: &str,
) -> CliResult<()> {
    let name = text(result, "/connection/name").to_string();
    let id = text(result, "/connection/id").to_string();
    params.insert(
        "workspaceId".to_string(),
        json!(text(result, "/workspaceId")),
    );
    let Some(url) = result.get("signInUrl").and_then(Value::as_str) else {
        println!(
            "{name} is connected. Agents in this workspace find its tools with mcp_search_tools."
        );
        return Ok(());
    };
    let tag = hand_to_user(
        UserStep {
            title: format!("Sign in to {name} for your agents"),
            url,
            code: None,
            this_computer_only: true,
        },
        flags,
        open,
        open_in_browser,
    )?;
    let signed_in = follow(flags, tag.as_deref(), check, &|| {
        let all =
            rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(params.clone()), flags)?;
        let signed_in = all
            .pointer("/workspaces/0/servers/connections")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|connection| text(connection, "/id") == id)
            .is_some_and(|connection| truthy(connection, "/signedIn"));
        Ok(signed_in.then(|| {
            format!("{name} is connected. Agents in this workspace find its tools with mcp_search_tools.")
        }))
    })?;
    // The Sign in button reads the exit code: a wait that ran out must not count as done.
    if !signed_in && wait_minutes(flags).is_some() {
        return Err(CliError::Other(format!("Nobody signed in to {name} yet.")));
    }
    Ok(())
}

fn setup_gh(
    mut params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
    check: &str,
) -> CliResult<()> {
    params.insert("tool".to_string(), json!("gh"));
    cli_sign_in_step("gh", params, flags, open, open_in_browser, check)
}

/// `gh`/`gws` sign-in: the page (and gh's code) for the user, then the wait. Shared with
/// `ghostex connectors gh|gws sign-in`.
pub(super) fn cli_sign_in_step(
    tool: &str,
    params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
    check: &str,
) -> CliResult<()> {
    let mut sign_in_flags = flags.clone();
    if !sign_in_flags.contains("timeout") && !sign_in_flags.contains("timeoutMs") {
        sign_in_flags.insert_text("timeout", "60000");
    }
    let result = rpc::call_gxserver_rpc(
        "/api/signInConnectorCli",
        &Value::Object(params.clone()),
        &sign_in_flags,
    )?;
    let mut params = params;
    params.insert(
        "workspaceId".to_string(),
        json!(text(&result, "/workspaceId")),
    );
    let url = text(&result, "/url");
    let code = result.get("code").and_then(Value::as_str);
    let label = if tool == "gh" {
        "GitHub"
    } else {
        "Google Workspace"
    };
    if url.is_empty() {
        println!("{}", text(&result, "/message"));
        return Ok(());
    }
    let tag = hand_to_user(
        UserStep {
            title: format!("Sign in to {label} for your agents"),
            url,
            code,
            this_computer_only: tool == "gws",
        },
        flags,
        open,
        open_in_browser,
    )?;
    follow(flags, tag.as_deref(), check, &|| {
        let all =
            rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(params.clone()), flags)?;
        Ok(truthy(&all, &format!("/workspaces/0/cli/{tool}/signedIn"))
            .then(|| format!("{label} is signed in for this workspace's agents.")))
    })?;
    Ok(())
}

fn setup_composio(
    service: &Service,
    workspace: &Value,
    params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
    check: &str,
) -> CliResult<()> {
    let app = service
        .composio_app
        .clone()
        .unwrap_or_else(|| service.id.clone());
    if !truthy(workspace, "/composio/signedIn") {
        let result =
            rpc::call_gxserver_rpc("/api/signInComposio", &Value::Object(params.clone()), flags)?;
        if let Some(url) = result.get("signInUrl").and_then(Value::as_str) {
            println!(
                "{} goes through Composio, and this workspace isn't signed in to it yet.",
                service.name
            );
            let tag = hand_to_user(
                UserStep {
                    title: "Sign in to Composio for your agents".to_string(),
                    url,
                    code: None,
                    this_computer_only: true,
                },
                flags,
                open,
                open_in_browser,
            )?;
            let again = format!("ghostex connectors setup {}", service.id);
            let mut signed_in_params = params.clone();
            signed_in_params.insert(
                "workspaceId".to_string(),
                json!(text(&result, "/workspaceId")),
            );
            let signed_in = follow(flags, tag.as_deref(), &again, &|| {
                let all = rpc::call_gxserver_rpc(
                    "/api/readConnectors",
                    &Value::Object(signed_in_params.clone()),
                    flags,
                )?;
                Ok(truthy(&all, "/workspaces/0/composio/signedIn")
                    .then(|| "Composio is signed in.".to_string()))
            })?;
            if !signed_in {
                return Ok(());
            }
        }
    }
    let mut connect = params.clone();
    connect.insert("app".to_string(), json!(app));
    let result = rpc::call_gxserver_rpc(
        "/api/connectComposioApp",
        &Value::Object(connect),
        &slow(flags),
    )?;
    composio_connect_step(&result, &app, params, flags, open, open_in_browser, check)
}

/// After `/api/connectComposioApp`: the app's own page for the user, then the wait. Shared with
/// `ghostex connectors connect`.
pub(super) fn composio_connect_step(
    result: &Value,
    app: &str,
    mut params: Map<String, Value>,
    flags: &Flags,
    open: bool,
    open_in_browser: &dyn Fn(&str) -> CliResult<()>,
    check: &str,
) -> CliResult<()> {
    let name = result
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(app)
        .to_string();
    params.insert(
        "workspaceId".to_string(),
        json!(text(result, "/workspaceId")),
    );
    if truthy(result, "/alreadyConnected") {
        println!("{name} is already connected.");
        return Ok(());
    }
    let Some(url) = result.get("url").and_then(Value::as_str) else {
        return Ok(());
    };
    let tag = hand_to_user(
        UserStep {
            title: format!("Connect {name} for your agents"),
            url,
            code: None,
            this_computer_only: false,
        },
        flags,
        open,
        open_in_browser,
    )?;
    let slug = result
        .get("app")
        .and_then(Value::as_str)
        .unwrap_or(app)
        .to_string();
    follow(flags, tag.as_deref(), check, &|| {
        let mut asked = params.clone();
        asked.insert("recheckApps".to_string(), json!("wait"));
        let all =
            rpc::call_gxserver_rpc("/api/readConnectors", &Value::Object(asked), &slow(flags))?;
        let workspace = all.pointer("/workspaces/0").cloned().unwrap_or(Value::Null);
        Ok(composio_connected(&workspace, &slug)
            .then(|| format!("{name} is connected. Agents in this workspace get its tools.")))
    })?;
    Ok(())
}

/// `check [<service>]`: what works in the workspace, with the command that fixes what doesn't.
pub(super) fn check(rest: &[String], params: Map<String, Value>, flags: &Flags) -> CliResult<()> {
    let (all, workspace) = read(&params, flags, true)?;
    let workspace_id = text(&workspace, "/workspaceId").to_string();
    let wanted = rest.join(" ");
    if !wanted.trim().is_empty() {
        let service = find_service(&all, &wanted)?;
        let (works, line) = standing(&workspace, &service);
        println!("{}: {line}.", service.name);
        let reach = own_reach(&params, flags, &workspace_id, &service);
        if !reach.is_empty() {
            println!("Already reaches on its own: {}.", reach.join("; "));
        }
        if !works {
            println!("Fix: ghostex connectors setup {}", service.id);
        }
        return Ok(());
    }
    println!("Workspace {}", text(&workspace, "/name"));
    if let Some(main) = all.get("connectorsMain").filter(|main| !main.is_null()) {
        if text(main, "/state") == "paused" {
            println!(
                "  Main computer {}: {}",
                text(main, "/name"),
                text(main, "/message")
            );
        }
    }
    let connections = workspace
        .pointer("/servers/connections")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for connection in &connections {
        let name = text(connection, "/name");
        if truthy(connection, "/signedIn") {
            let error = text(connection, "/error");
            if error.is_empty() {
                println!("  {name}: connected");
            } else {
                println!("  {name}: signed in, but {error}. Fix: ghostex connectors reconnect \"{name}\"");
            }
        } else {
            println!("  {name}: needs a sign-in. Fix: ghostex connectors reconnect \"{name}\"");
        }
    }
    if truthy(&workspace, "/composio/signedIn") {
        let apps: Vec<&str> = workspace
            .pointer("/composio/apps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entry| truthy(entry, "/connected"))
            .map(|entry| text(entry, "/name"))
            .collect();
        if apps.is_empty() {
            println!("  Composio: signed in, no apps yet. Add one: ghostex connectors setup <app>");
        } else {
            println!("  Composio: {}", apps.join(", "));
        }
        if let Some(error) = workspace
            .pointer("/composio/appsCheckFailed")
            .and_then(Value::as_str)
        {
            println!("  Composio didn't answer: {error}");
        }
    } else if truthy(&workspace, "/composio/unreadable") {
        println!(
            "  Composio: its sign-in can't be read here any more. Fix: ghostex connectors sign-in"
        );
    }
    for (tool, label) in [("gh", "GitHub CLI"), ("gws", "Google Workspace CLI")] {
        if truthy(&workspace, &format!("/cli/{tool}/signedIn")) {
            println!("  {label}: signed in");
        }
    }
    let executor = all.get("executor").cloned().unwrap_or(Value::Null);
    if truthy(&executor, "/signedIn") || truthy(&executor, "/local") {
        match executor.get("error").and_then(Value::as_str) {
            Some(error) => {
                println!("  Executor: {error}. Fix in Settings: ghostex connectors open executor")
            }
            None => println!("  Executor: on"),
        }
    }
    let nothing = connections.is_empty()
        && !truthy(&workspace, "/composio/signedIn")
        && !truthy(&workspace, "/cli/gh/signedIn")
        && !truthy(&workspace, "/cli/gws/signedIn");
    if nothing {
        println!("  Nothing connected yet. See the best way for a service: ghostex connectors how <service>");
    }
    Ok(())
}

/// `open [map|services|composio|executor|cli|rules]`: Settings › Connectors in the Ghostex app,
/// at that section.
pub(super) fn open(rest: &[String], flags: &Flags) -> CliResult<()> {
    let section = rest.first().map(|section| section.trim().to_lowercase());
    let mut args = match section.as_deref() {
        None | Some("") => vec!["--tab".to_string(), "connectors".to_string()],
        Some(section) => {
            let Some((_, key)) = SECTIONS.iter().find(|(name, _)| *name == section) else {
                return Err(CliError::Other(format!(
                    "Unknown section \"{section}\". Use map, services, composio, executor, cli or rules."
                )));
            };
            vec![key.to_string()]
        }
    };
    if flags.truthy("json") {
        args.push("--json".to_string());
    }
    super::settings::open_command(&args)?;
    println!("Tell the user what to click there. For a step they finish later, add a to-do: ghostex needs-you add \"<what>\" --detail \"<why>\"");
    Ok(())
}

/// `guide`: the Connectors chapter.
pub(super) fn guide() -> CliResult<()> {
    print!("{CONNECTORS_GUIDE_MD}");
    Ok(())
}
