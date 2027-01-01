//! Preview of "Use Ghostex in Another App", against made-up answers of gxserver. States: `pick`
//! (default: the apps), `loading`, `opening` (the address never comes), `offline` (it can't be
//! opened), `way` (the ways in), `funnel` (Tailscale isn't there), `funnel-https`, `funnel-allow`,
//! `funnel-command`, `funnel-ready` (its next steps), `funnel-hand` (its address handed over),
//! `claude`, `grok-bot`, `chatgpt`, `openclaw`, `other` (each app's hand-over with an empty
//! code), `own` (the user's own address open), `wrong` (a wrong code), `ask` (the
//! right code, nothing picked), `ask-send` (Send messages, two projects), `ask-computers` (two
//! more computers, one of them away), `ask-unusual` (it signs
//! in from an unusual address), `finishing`, `done`, `works` (it has come).
use super::connect_app_modal::*;
use gpui::{App, AppContext as _, Task};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

const URL: &str = "https://k7m2p9qx4trd.opentunnel.example/mcp";

fn kinds(url: &str) -> Value {
    let kind = |id: &str, name: &str, handoff: Value, steps: Value, note: Value| json!({ "id": id, "name": name, "handoff": handoff, "steps": steps, "note": note });
    let open =
        |kind: &str, link: &str, copy: Value| json!({ "kind": kind, "link": link, "copy": copy });
    let mut all = json!([
        kind(
            "grok-bot",
            "Grok Bot",
            open(
                "copyMessage",
                "https://x.ai/bot",
                json!(format!(
                    "Add the MCP server {url} with the name Ghostex and connect it."
                ))
            ),
            json!(["Send this message to any of your Grok Bots."]),
            json!("Shared with all your Grok Bots.")
        ),
        kind(
            "claude",
            "Claude",
            open("open", "https://claude.ai", Value::Null),
            json!([
                "In Claude, open Customize, then Connectors.",
                "Choose Add custom connector and paste the address."
            ]),
            json!("Claude's Free plan allows one custom connector.")
        ),
        kind(
            "chatgpt",
            "ChatGPT",
            open("copyAddress", "https://chatgpt.com/plugins", json!(url)),
            json!([
                "Open chatgpt.com/plugins on the web, then + and Add custom MCP server.",
                "Paste the address and choose OAuth.",
                "Create it as a plugin, then install it."
            ]),
            Value::Null
        ),
        kind(
            "poke",
            "Poke",
            open("open", "https://poke.com", Value::Null),
            json!([]),
            Value::Null
        ),
        kind(
            "muse",
            "Muse",
            open(
                "copyMessage",
                "https://muse.ai",
                json!("Create a custom connector.")
            ),
            json!([]),
            Value::Null
        ),
        kind(
            "instinct",
            "Instinct",
            open(
                "copyMessage",
                "https://app.instinct.com",
                json!("Connect the MCP server.")
            ),
            json!([]),
            Value::Null
        ),
        kind(
            "openclaw",
            "OpenClaw",
            json!({ "kind": "commands", "commands": ["openclaw gateway stop", format!("openclaw mcp add ghostex --url {url} --transport streamable-http --auth oauth"), "openclaw mcp login ghostex", "openclaw gateway start"] }),
            json!(["Open the Control UI, then + and Plugins, and choose Add MCP server."]),
            Value::Null
        ),
        kind(
            "hermes-agent",
            "Hermes Agent",
            json!({ "kind": "commands", "commands": [format!("hermes mcp add ghostex --url {url} --auth oauth --connect-timeout 315")] }),
            json!([]),
            json!("On another computer, paste the final address back when it asks.")
        ),
        kind(
            "other",
            "Another app",
            json!({ "kind": "copyAddress", "link": null, "copy": url }),
            json!(["Add a remote MCP server with this address and OAuth."]),
            Value::Null
        ),
    ]);
    all[0]["then"] = json!(
        "Send it to any of your Grok Bots, then press Add connector, Connect and Continue there. A sign-in page opens in your browser."
    );
    all
}

/// What gxserver would remember.
#[derive(Default)]
struct Fake {
    approved: Cell<bool>,
    own: Cell<bool>,
    /// How often Tailscale was looked at: each time one more step is done.
    looks: Cell<usize>,
}

const HOST: &str = "studio.example.ts.net";

fn read(state: &str, fake: &Fake) -> Value {
    let connected = fake.approved.get() && matches!(state, "done" | "works");
    let app = json!({
        "id": "app-1", "name": "Grok Bot", "kind": "grok-bot", "returnHost": "grok.com",
        "level": "send", "projects": ["shop", "website"], "enabled": true, "signedIn": true,
        "connectedAtMs": 1, "lastUsedAtMs": (state == "works").then_some(2),
    });
    let own = fake.own.get().then(|| format!("https://{HOST}"));
    let url = own
        .as_ref()
        .map_or(URL.to_string(), |own| format!("{own}/mcp"));
    json!({
        "on": true, "way": if own.is_some() { "own" } else { "tunnel" }, "ownAddress": own,
        "ownPort": 58761, "url": url,
        "apps": if connected { json!([app]) } else { json!([]) },
        "kinds": kinds(&url),
        "projects": [
            { "id": "shop", "name": "Shop" },
            { "id": "website", "name": "Website" },
            { "id": "recipes", "name": "Recipes" },
            { "id": "weather", "name": "Weather app" },
        ],
    })
}

/// Tailscale on this computer: `funnel` has nothing yet, the others all up to MagicDNS.
fn funnel(state: &str, fake: &Fake) -> Value {
    let begun = if state == "funnel" { 0 } else { 3 };
    let done = begun + fake.looks.get();
    fake.looks.set(fake.looks.get() + 1);
    let host = (done > 1).then_some(HOST);
    json!({
        "installed": done > 0, "signedIn": done > 1, "magicDns": done > 2, "https": done > 3,
        "allowed": done > 4, "passes": done > 5, "host": host,
        "address": host.map(|host| format!("https://{host}")),
        "command": "tailscale funnel --bg --https=443 http://127.0.0.1:58761",
        "portsTaken": false, "signInCommand": null,
    })
}

fn answer(state: &str, params: &Value, fake: &Fake) -> ConnectAppAnswer {
    let refuse = |code: &str, message: &str| {
        Err(ConnectAppRefusal {
            code: code.to_string(),
            message: message.to_string(),
        })
    };
    match params["op"].as_str().unwrap_or_default() {
        "read" => Ok(read(state, fake)),
        "funnel" => Ok(funnel(state, fake)),
        "openWindow" if state == "offline" => refuse(
            "outsideAppsFailed",
            "Ghostex couldn't get an address for this computer. Check that it is online, then try again.",
        ),
        "openWindow" => {
            fake.own.set(params["way"] == "own");
            let mut opened = read(state, fake);
            opened["windowId"] = json!("window-1");
            opened["letsInAgain"] = json!([]);
            Ok(opened)
        }
        "look" if state == "wrong" => refuse(
            "wrongCode",
            "No app is waiting with this code. Check the characters on its page.",
        ),
        "look" if state == "ask-unusual" => Ok(json!({
            "name": "Claude", "returnHost": "claude-login.example", "unusualHost": true,
        })),
        "look" => Ok(json!({
            "name": "Grok Bot", "returnHost": "grok.com", "unusualHost": false,
        })),
        "computers" if state == "ask-computers" => Ok(json!({ "computers": [
            { "id": "S2", "name": "Mini", "projects": [
                { "id": "api", "name": "Shop API" },
                { "id": "notes", "name": "Notes" },
            ] },
            { "id": "S3", "name": "Studio", "why": "Studio can't be reached right now." },
        ] })),
        "decide" => {
            fake.approved.set(params["yes"] == true);
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}

fn calls(state: String) -> ConnectAppCalls {
    let fake = Fake::default();
    Rc::new(move |params, cx: &mut App| {
        let op = params["op"].as_str().unwrap_or_default();
        if state == "loading" || (state == "opening" && op == "openWindow") {
            return cx.background_executor().spawn(std::future::pending());
        }
        Task::ready(answer(&state, &params, &fake))
    })
}

/// The same made-up answers for the steps in Settings' page (`remote-apps-wizard-<state>`).
pub(super) fn offer_to_settings(state: &str, cx: &mut App) {
    if let Some(state) = state.strip_prefix("remote-apps-wizard-") {
        cx.set_global(ConnectAppCallsInSettings(calls(state.to_string())));
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    let palette = demo.palette;
    let calls = calls(state.clone());
    let host: ConnectAppHost = Rc::new(|command, cx: &mut App| match command {
        ConnectAppCommand::Copied => eprintln!("copied"),
        ConnectAppCommand::OpenUrl(url) => eprintln!("open {url}"),
        ConnectAppCommand::OpenSettings => eprintln!("open Settings > Devices"),
        ConnectAppCommand::Closed => cx.quit(),
    });
    let (window, view) = super::open_modal_window(
        CONNECT_APP_MODAL_WIDTH,
        CONNECT_APP_MODAL_INITIAL_HEIGHT,
        move |window, cx| cx.new(|cx| GpuiConnectAppWindow::new(palette, calls, host, window, cx)),
        cx,
    );
    let _ = window.update(cx, |_, window, cx| {
        view.update(cx, |_, cx| {
            GpuiConnectAppWindow::preview_walk(state, window, cx)
        })
    });
}
