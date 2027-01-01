//! Preview of "Use Ghostex in Another App", against made-up answers of gxserver. States: `pick`
//! (default: the apps), `loading`, `opening` (the address never comes), `offline` (it can't be
//! opened), `claude`, `grok-bot`, `chatgpt`, `openclaw`, `other` (each app's hand-over with an empty
//! code), `own` (`claude` with the user's own address open), `wrong` (a wrong code), `ask` (the
//! right code, nothing picked), `ask-send` (Send messages, two projects), `ask-computers` (two
//! more computers, one of them away), `ask-unusual` (it signs
//! in from an unusual address), `finishing`, `done`.
use super::connect_app_modal::*;
use gpui::{App, AppContext as _, Entity, Task, WindowHandle};
use gpui_component::Root;
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const URL: &str = "https://k7m2p9qx4trd.opentunnel.example/mcp";

fn kinds() -> Value {
    let kind = |id: &str, name: &str, handoff: Value, steps: Value, note: Value| json!({ "id": id, "name": name, "handoff": handoff, "steps": steps, "note": note });
    let open =
        |kind: &str, link: &str, copy: Value| json!({ "kind": kind, "link": link, "copy": copy });
    json!([
        kind(
            "grok-bot",
            "Grok Bot",
            open(
                "copyMessage",
                "https://x.ai/bot",
                json!(format!("Add the MCP server {URL} and connect it."))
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
            open("copyAddress", "https://chatgpt.com/plugins", json!(URL)),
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
            json!({ "kind": "commands", "commands": ["openclaw gateway stop", format!("openclaw mcp add ghostex --url {URL} --transport streamable-http --auth oauth"), "openclaw mcp login ghostex", "openclaw gateway start"] }),
            json!(["Open the Control UI, then + and Plugins, and choose Add MCP server."]),
            Value::Null
        ),
        kind(
            "hermes-agent",
            "Hermes Agent",
            json!({ "kind": "commands", "commands": [format!("hermes mcp add ghostex --url {URL} --auth oauth --connect-timeout 315")] }),
            json!([]),
            json!("On another computer, paste the final address back when it asks.")
        ),
        kind(
            "other",
            "Another app",
            json!({ "kind": "copyAddress", "link": null, "copy": URL }),
            json!(["Add a remote MCP server with this address and OAuth."]),
            Value::Null
        ),
    ])
}

fn read(connected: bool) -> Value {
    let app = json!({
        "id": "app-1", "name": "Claude", "kind": "claude", "returnHost": "claude.ai",
        "level": "send", "projects": ["shop", "website"], "enabled": true, "signedIn": true,
        "connectedAtMs": 1, "lastUsedAtMs": 1,
    });
    json!({
        "on": true, "way": "tunnel", "ownAddress": null, "ownPort": 58790, "url": URL,
        "apps": if connected { json!([app]) } else { json!([]) },
        "kinds": kinds(),
        "projects": [
            { "id": "shop", "name": "Shop" },
            { "id": "website", "name": "Website" },
            { "id": "recipes", "name": "Recipes" },
            { "id": "weather", "name": "Weather app" },
        ],
    })
}

fn answer(state: &str, params: &Value, approved: &Cell<bool>) -> ConnectAppAnswer {
    let refuse = |code: &str, message: &str| {
        Err(ConnectAppRefusal {
            code: code.to_string(),
            message: message.to_string(),
        })
    };
    match params["op"].as_str().unwrap_or_default() {
        "read" => Ok(read(approved.get() && state == "done")),
        "openWindow" if state == "offline" => refuse(
            "outsideAppsFailed",
            "Ghostex couldn't get an address for this computer. Check that it is online, then try again.",
        ),
        "openWindow" => {
            let mut opened = read(false);
            opened["windowId"] = json!("window-1");
            opened["letsInAgain"] = json!([]);
            Ok(opened)
        }
        "look" if state == "wrong" => refuse(
            "wrongCode",
            "No app is waiting with this code. Check the characters on its page.",
        ),
        "look" => {
            let unusual = state == "ask-unusual";
            Ok(json!({
                "name": "Claude",
                "returnHost": if unusual { "claude-login.example" } else { "claude.ai" },
                "unusualHost": unusual,
            }))
        }
        "computers" if state == "ask-computers" => Ok(json!({ "computers": [
            { "id": "S2", "name": "Mini", "projects": [
                { "id": "api", "name": "Shop API" },
                { "id": "notes", "name": "Notes" },
            ] },
            { "id": "S3", "name": "Studio", "why": "Studio can't be reached right now." },
        ] })),
        "decide" => {
            approved.set(params["yes"] == true);
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}

type Opened = (WindowHandle<Root>, Entity<GpuiConnectAppWindow>);

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    let palette = demo.palette;
    let approved = Rc::new(Cell::new(false));
    let calls: ConnectAppCalls = {
        let state = state.clone();
        Rc::new(move |params, cx: &mut App| {
            let op = params["op"].as_str().unwrap_or_default().to_string();
            if state == "loading" || (state == "opening" && op == "openWindow") {
                return cx.background_executor().spawn(std::future::pending());
            }
            Task::ready(answer(&state, &params, &approved))
        })
    };
    let host: ConnectAppHost = Rc::new(|command, cx: &mut App| match command {
        ConnectAppCommand::Copied => eprintln!("copied"),
        ConnectAppCommand::OpenUrl(url) => eprintln!("open {url}"),
        ConnectAppCommand::OpenSettings => eprintln!("open Settings > Devices"),
        ConnectAppCommand::Closed => cx.quit(),
    });
    let opened = super::open_modal_window(
        CONNECT_APP_MODAL_WIDTH,
        CONNECT_APP_MODAL_INITIAL_HEIGHT,
        move |window, cx| cx.new(|cx| GpuiConnectAppWindow::new(palette, calls, host, window, cx)),
        cx,
    );
    cx.spawn(async move |cx| walk(&state, opened, cx).await)
        .detach();
}

/// Goes to the state the way a user does, one step after the other.
async fn walk(state: &str, (window, view): Opened, cx: &mut gpui::AsyncApp) {
    let step = async |cx: &mut gpui::AsyncApp,
                      run: &dyn Fn(
        &mut GpuiConnectAppWindow,
        &mut gpui::Window,
        &mut gpui::Context<GpuiConnectAppWindow>,
    )| {
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
        let _ = window.update(cx, |_, window, cx| {
            view.update(cx, |modal, cx| run(modal, window, cx))
        });
    };
    let kind = match state {
        "pick" | "loading" => return,
        "grok-bot" | "chatgpt" | "openclaw" | "other" => state,
        _ if state.is_empty() => return,
        _ => "claude",
    };
    step(cx, &|modal, window, cx| {
        modal.preview_pick(kind, window, cx)
    })
    .await;
    if state == "own" {
        return step(cx, &|modal, _, cx| modal.preview_own(cx)).await;
    }
    let asks = state.starts_with("ask");
    if !(asks || matches!(state, "wrong" | "finishing" | "done")) {
        return;
    }
    step(cx, &|modal, window, cx| {
        modal.preview_code("H4W8PC", window, cx)
    })
    .await;
    if matches!(state, "ask" | "wrong") {
        return;
    }
    step(cx, &|modal, _, cx| {
        modal.preview_choose(1, &["shop", "website"], cx)
    })
    .await;
    if state == "ask-computers" {
        step(cx, &|modal, _, cx| {
            modal.preview_elsewhere(&[("S2", "api")], cx)
        })
        .await;
    }
    if !asks {
        step(cx, &|modal, window, cx| modal.preview_approve(window, cx)).await;
    }
}
