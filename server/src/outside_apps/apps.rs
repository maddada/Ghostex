//! The apps the connect window offers, and how each one is told about Ghostex's address.
//! gxserver keeps the list so every window and the phone show the same steps.

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::{json, Value};

const GROK_BOT: &str = "grok-bot";

const QUERY: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// The main button of the connect step.
enum Handoff {
    /// Opens the app's own form with the name and address filled in.
    Open(fn(&str) -> String),
    /// Copies the address, then opens the page it goes on.
    CopyAddress(&'static str),
    /// Copies a message for the app's chat, then opens the app.
    CopyMessage {
        link: &'static str,
        message: fn(&str) -> String,
    },
    /// Commands to run where the app runs.
    Commands(fn(&str) -> Vec<String>),
}

struct Kind {
    id: &'static str,
    name: &'static str,
    handoff: Handoff,
    /// What to press in the app after that.
    then: Option<&'static str>,
    /// "Set up another way".
    steps: &'static [&'static str],
    note: Option<&'static str>,
}

fn encoded(value: &str) -> String {
    utf8_percent_encode(value, QUERY).to_string()
}

/// CDXC:OutsideApps 2026-12-30 DECISION:
/// The user: "put everything that t3 has in pls not just the few u showed in the screen". So every app T3 Code offers is here, each with T3's own way of connecting it. Gemini is left out because T3 hides it too: its sign-in doesn't work there yet.
const KINDS: &[Kind] = &[
    Kind {
        id: GROK_BOT,
        name: "Grok Bot",
        handoff: Handoff::CopyMessage {
            link: "https://x.ai/bot",
            message: |url| format!("Add the MCP server {url} with the name Ghostex and connect it."),
        },
        // Seen with the real app on 1 Jan 2027.
        then: Some("Send it to any of your Grok Bots, then press Add connector, Connect and Continue there. A sign-in page opens in your browser."),
        steps: &["Send this message to any of your Grok Bots."],
        note: Some("Shared with all your Grok Bots."),
    },
    Kind {
        id: "claude",
        name: "Claude",
        handoff: Handoff::Open(|url| {
            format!(
                "https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=Ghostex&connectorUrl={}",
                encoded(url)
            )
        }),
        then: None,
        steps: &[
            "In Claude, open Customize, then Connectors.",
            "Choose Add custom connector and paste the address.",
        ],
        note: Some("Claude's Free plan allows one custom connector."),
    },
    Kind {
        id: "chatgpt",
        name: "ChatGPT",
        handoff: Handoff::CopyAddress("https://chatgpt.com/plugins"),
        then: None,
        steps: &[
            "Open chatgpt.com/plugins on the web, then + and Add custom MCP server.",
            "Paste the address and choose OAuth.",
            "Create it as a plugin, then install it.",
        ],
        note: None,
    },
    Kind {
        id: "poke",
        name: "Poke",
        handoff: Handoff::Open(|url| {
            format!(
                "https://poke.com/integrations/new?name=Ghostex&url={}",
                encoded(url)
            )
        }),
        then: None,
        steps: &[
            "Open poke.com/integrations/new.",
            "Paste the address and add the integration.",
        ],
        note: None,
    },
    Kind {
        id: "muse",
        name: "Muse",
        handoff: Handoff::CopyMessage {
            link: "https://muse.ai",
            message: |url| format!("Create a custom connector for the MCP server {url}."),
        },
        then: None,
        steps: &["Send this message to Muse."],
        note: None,
    },
    Kind {
        id: "instinct",
        name: "Instinct",
        handoff: Handoff::CopyMessage {
            link: "https://app.instinct.com",
            message: |url| format!("Connect the MCP server {url}."),
        },
        then: None,
        steps: &["In Instinct, open Settings, then MCP connections, if your account has it."],
        note: None,
    },
    Kind {
        id: "openclaw",
        name: "OpenClaw",
        handoff: Handoff::Commands(|url| {
            vec![
                // Its MCP commands refuse to write while the Gateway runs.
                "openclaw gateway stop".into(),
                format!(
                    "openclaw mcp add ghostex --url {url} --transport streamable-http --auth oauth"
                ),
                "openclaw mcp login ghostex".into(),
                "openclaw gateway start".into(),
            ]
        }),
        then: None,
        steps: &[
            "Open the Control UI, then + and Plugins, and choose Add MCP server.",
            "Paste the address, and choose Streamable HTTP and OAuth.",
            "Select Sign in for it under Settings, then MCP.",
        ],
        note: None,
    },
    Kind {
        id: "hermes-agent",
        name: "Hermes Agent",
        // Signing in happens on the first connection; its usual 30 seconds are too short for that.
        handoff: Handoff::Commands(|url| {
            vec![format!(
                "hermes mcp add ghostex --url {url} --auth oauth --connect-timeout 315"
            )]
        }),
        then: None,
        steps: &[
            "Add ghostex under mcp_servers in ~/.hermes/config.yaml, with the address and auth: oauth.",
            "Run hermes mcp login ghostex.",
        ],
        note: Some("On another computer, paste the final address back when it asks."),
    },
    Kind {
        id: "other",
        name: "Another app",
        handoff: Handoff::CopyAddress(""),
        then: None,
        steps: &["Add a remote MCP server with this address and OAuth."],
        note: None,
    },
];

/// Where these apps' sign-ins are known to come back to. Only apps whose own pages say so are
/// listed; for the others Ghostex just shows the host.
const RETURN_HOSTS: &[(&str, &[&str])] = &[
    ("claude", &["claude.ai", "claude.com"]),
    ("chatgpt", &["chatgpt.com", "openai.com"]),
];

pub(crate) fn is_unusual_host(kind: Option<&str>, host: &str) -> bool {
    let known = kind.and_then(|kind| RETURN_HOSTS.iter().find(|(id, _)| *id == kind));
    known.is_some_and(|(_, hosts)| {
        !hosts.iter().any(|own| {
            host == *own
                || host
                    .strip_suffix(own)
                    .is_some_and(|before| before.ends_with('.'))
        })
    })
}

pub(crate) fn is_kind(id: &str) -> bool {
    KINDS.iter().any(|kind| kind.id == id)
}

/// The list for the connect window. Without an address yet, only names.
pub(crate) fn list(mcp_url: Option<&str>) -> Value {
    KINDS
        .iter()
        .map(|kind| {
            let mut row = json!({ "id": kind.id, "name": kind.name });
            if let Some(url) = mcp_url {
                row["steps"] = json!(kind.steps);
                row["note"] = json!(kind.note);
                row["then"] = json!(kind.then);
                row["handoff"] = handoff(&kind.handoff, url);
                // The window opens the app itself where it is installed, not its website.
                row["installed"] = json!(kind.id == GROK_BOT && crate::grokbot::is_app_here());
            }
            row
        })
        .collect()
}

fn handoff(handoff: &Handoff, url: &str) -> Value {
    match handoff {
        Handoff::Open(link) => json!({ "kind": "open", "link": link(url) }),
        Handoff::CopyAddress(link) => {
            let link = (!link.is_empty()).then_some(*link);
            json!({ "kind": "copyAddress", "copy": url, "link": link })
        }
        Handoff::CopyMessage { link, message } => {
            json!({ "kind": "copyMessage", "copy": message(url), "link": link })
        }
        Handoff::Commands(commands) => json!({ "kind": "commands", "commands": commands(url) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strange_return_host_is_noticed() {
        assert!(!is_unusual_host(Some("claude"), "claude.ai"));
        assert!(!is_unusual_host(Some("claude"), "www.claude.ai"));
        assert!(is_unusual_host(Some("claude"), "notclaude.ai"));
        assert!(is_unusual_host(Some("claude"), "claude.ai.evil.example"));
        assert!(!is_unusual_host(Some("poke"), "poke.com"));
    }

    #[test]
    fn every_link_is_https_and_carries_the_address_whole() {
        let url = "https://apps.k3f9x2.opentunnel.xyz/mcp";
        let list = list(Some(url));
        assert_eq!(list.as_array().unwrap().len(), KINDS.len());
        for row in list.as_array().unwrap() {
            let handoff = &row["handoff"];
            if let Some(link) = handoff["link"].as_str() {
                assert!(link.starts_with("https://"), "{link}");
            }
            let text = handoff.to_string();
            assert!(text.contains(url) || text.contains(&encoded(url)), "{text}");
        }
    }
}
