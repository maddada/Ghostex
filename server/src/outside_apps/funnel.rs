//! What Tailscale Funnel still needs before the apps can come in through it, for the connect
//! window's steps.
//!
//! CDXC:OutsideApps 2027-01-01 DECISION:
//! The user, asked to switch Funnel on by hand: "this has to be part of the wizard we have for enabling grok bot if it's necessary please". So Ghostex reads what is set and names the missing step, and the user does it on Tailscale's own pages and in their own terminal. Ghostex runs nothing here that changes Tailscale: Funnel opens a public address.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{json, Value};

use crate::remote_access::tailscale::{
    installed_tailscale_binaries, tailscale_in_use, tailscale_json,
};

/// The only ports Funnel offers.
const PUBLIC_PORTS: [u16; 3] = [443, 8443, 10000];
const SERVE_WITHIN: Duration = Duration::from_secs(5);

/// How the user calls Tailscale in a terminal. The Mac app puts no `tailscale` on the PATH, and on
/// Linux only root may change what Tailscale passes on.
fn called(binary: &Path) -> String {
    if cfg!(target_os = "macos") && binary.starts_with("/Applications") {
        return binary.display().to_string();
    }
    if cfg!(target_os = "linux") {
        "sudo tailscale".into()
    } else {
        "tailscale".into()
    }
}

/// `door`: the port on this computer the apps are answered on. BLOCKING.
pub(super) fn read(door: u16) -> Value {
    let Some((binary, status)) = tailscale_in_use() else {
        return steps(None, None, door, "tailscale");
    };
    let status = status.unwrap_or(Value::Null);
    let serve = (status["BackendState"] == "Running")
        .then(|| tailscale_json(&binary, &["funnel", "status", "--json"], SERVE_WITHIN));
    // Not knowing what Tailscale already passes on, a command could replace it.
    let serve = serve.and_then(Result::ok);
    steps(Some(&status), serve.as_ref(), door, &called(&binary))
}

/// Whether this node has Tailscale's capability `name` (`CapMap`; `Capabilities` before 1.50).
fn has(status: &Value, name: &str) -> bool {
    let node = &status["Self"];
    let old = node["Capabilities"].as_array();
    node["CapMap"].get(name).is_some() || old.is_some_and(|all| all.iter().any(|one| one == name))
}

fn steps(status: Option<&Value>, serve: Option<&Value>, door: u16, tailscale: &str) -> Value {
    let on = status.filter(|status| status["BackendState"] == "Running");
    let host = on
        .and_then(|status| status["Self"]["DNSName"].as_str())
        .map(|name| name.trim_end_matches('.'))
        .filter(|name| name.contains('.'));
    let public = serve.and_then(|serve| public_port(serve, host?, door));
    let (port, passes) = public.unwrap_or((0, false));
    json!({
        "installed": status.is_some(),
        "signedIn": on.is_some(),
        "magicDns": on.is_some_and(|on| on["CurrentTailnet"]["MagicDNSEnabled"] == true),
        "https": on.is_some_and(|on| has(on, "https")),
        "allowed": on.is_some_and(|on| has(on, "funnel")),
        "passes": passes,
        "host": host,
        "address": host.filter(|_| port != 0).map(|host| match port {
            443 => format!("https://{host}"),
            _ => format!("https://{host}:{port}"),
        }),
        // None while Tailscale didn't say what it passes on, or all of its ports are taken.
        "command": (port != 0)
            .then(|| format!("{tailscale} funnel --bg --https={port} http://127.0.0.1:{door}")),
        "portsTaken": serve.is_some() && host.is_some() && port == 0,
        "signInCommand": cfg!(target_os = "linux").then_some("sudo tailscale up"),
    })
}

/// The public port that leads to `door` already (`true`), or else the one the command may take:
/// Funnel makes everything on a port public, so never one with something else on it.
fn public_port(serve: &Value, host: &str, door: u16) -> Option<(u16, bool)> {
    let here = [format!("127.0.0.1:{door}"), format!("localhost:{door}")];
    let leads = |port: u16| {
        let name = format!("{host}:{port}");
        let handlers = serve["Web"][&name]["Handlers"].as_object()?;
        let to = handlers.get("/")?["Proxy"].as_str()?;
        let to = to.trim_start_matches("http://").trim_end_matches('/');
        let public = serve["AllowFunnel"][&name] == true;
        let ours = here.iter().any(|one| one == to) && (public || handlers.len() == 1);
        ours.then_some((port, public))
    };
    if let Some(known) = PUBLIC_PORTS.iter().find_map(|port| leads(*port)) {
        return Some(known);
    }
    let running = serve["Foreground"].as_object();
    let used = |port: u16| {
        let own = |config: &Value| config["TCP"].get(port.to_string()).is_some();
        own(serve) || running.is_some_and(|all| all.values().any(own))
    };
    let free = PUBLIC_PORTS.iter().find(|port| !used(**port))?;
    Some((*free, false))
}

/// How the user switches Funnel off again, for an own address that is Tailscale's.
pub(super) fn off_command(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    url.host_str().filter(|host| host.ends_with(".ts.net"))?;
    let port = url.port().unwrap_or(443);
    // Asked once a second while the window waits; looked up on the disk only once.
    static CALLED: OnceLock<String> = OnceLock::new();
    let tailscale = match CALLED.get() {
        Some(known) => known,
        None => {
            let binary = installed_tailscale_binaries().into_iter().next()?;
            CALLED.get_or_init(|| called(&binary))
        }
    };
    Some(format!("{tailscale} funnel --https={port} off"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "studio.example.ts.net";

    fn status(caps: &[&str]) -> Value {
        let caps: serde_json::Map<String, Value> = caps
            .iter()
            .map(|cap| (cap.to_string(), Value::Null))
            .collect();
        json!({
            "BackendState": "Running",
            "Self": { "DNSName": format!("{HOST}."), "CapMap": caps },
            "CurrentTailnet": { "MagicDNSEnabled": true },
        })
    }

    fn passed(port: u16, to: &str, public: bool) -> Value {
        let name = format!("{HOST}:{port}");
        json!({
            "TCP": { (port.to_string()): { "HTTPS": true } },
            "Web": { (name.clone()): { "Handlers": { "/": { "Proxy": to } } } },
            "AllowFunnel": { (name): public },
        })
    }

    fn at(caps: &[&str], serve: &Value) -> Value {
        steps(Some(&status(caps)), Some(serve), 58761, "tailscale")
    }

    #[test]
    fn each_step_is_done_only_when_tailscale_says_so() {
        let none = steps(None, None, 58761, "tailscale");
        assert_eq!(none["installed"], false);
        let off = json!({ "BackendState": "NeedsLogin" });
        let off = steps(Some(&off), None, 58761, "tailscale");
        assert_eq!(
            (&off["installed"], &off["signedIn"]),
            (&json!(true), &json!(false))
        );
        assert_eq!(off["command"], Value::Null);

        let begun = at(&[], &Value::Null);
        assert_eq!(begun["magicDns"], true);
        assert_eq!(
            (&begun["https"], &begun["allowed"]),
            (&json!(false), &json!(false))
        );
        let allowed = at(&["https", "funnel"], &json!({}));
        assert_eq!(
            (&allowed["https"], &allowed["allowed"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(allowed["passes"], false);
        assert_eq!(
            allowed["command"],
            "tailscale funnel --bg --https=443 http://127.0.0.1:58761"
        );
        // Unread is not "nothing there".
        let unread = steps(Some(&status(&["https"])), None, 58761, "tailscale");
        assert_eq!(unread["command"], Value::Null);
        assert_eq!(unread["portsTaken"], false);
    }

    #[test]
    fn it_never_replaces_what_tailscale_already_passes_on() {
        let public = at(&[], &passed(443, "http://127.0.0.1:58761", true));
        assert_eq!(public["passes"], true);
        assert_eq!(public["address"], format!("https://{HOST}"));
        // Only inside the tailnet: not public yet.
        assert_eq!(
            at(&[], &passed(443, "http://127.0.0.1:58761", false))["passes"],
            false
        );

        // Its command would make /files public too.
        let mut shared = passed(443, "http://127.0.0.1:58761", false);
        let web = &mut shared["Web"][format!("{HOST}:443")]["Handlers"];
        web["/files"] = json!({ "Proxy": "http://127.0.0.1:3000" });
        let shared = at(&[], &shared);
        assert_eq!(shared["passes"], false);
        assert_eq!(shared["address"], format!("https://{HOST}:8443"));

        let other = at(&[], &passed(443, "http://127.0.0.1:3000", true));
        assert_eq!(other["passes"], false);
        assert_eq!(other["address"], format!("https://{HOST}:8443"));
        let busy = json!({
            "TCP": { "443": {}, "8443": {} },
            "Foreground": { "a": { "TCP": { "10000": {} } } },
        });
        let busy = at(&[], &busy);
        assert_eq!(busy["command"], Value::Null);
        assert_eq!(busy["portsTaken"], true);
    }
}
