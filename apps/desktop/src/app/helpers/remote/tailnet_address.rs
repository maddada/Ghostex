//! The Tailscale address of a page that another computer shows on its own localhost.
//!
//! CDXC:Browser 2027-01-02 DECISION:
//! User: "make sure to use tailscale address if opening localhost address from another machine externally here on my machine also no reason why not always to this even if openinig embeded in all cases in the app when tailscale is enabled so please change this about this app so it's better ux for user if he copies the url and uses it in his browser". So a page of another computer opens, in Ghostex and outside it, and is copied at that computer's Tailscale address whenever the page answers there. A server that listens only to its own computer does not; its page keeps opening over Ghostex's connection (`outside_address.rs`, `browser_tunnel.rs`). Pages an agent opens for itself out of sight stay on localhost, where the agent's tools look for them.
//!
//! CDXC:Browser 2027-01-02 WHY:
//! The number, not the MagicDNS name: dev servers (Vite, webpack, Rails) refuse a host name they were not told about, and take any number. Only http: a certificate made for localhost is not valid for the number.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use gpui::http_client::Url;

use crate::GhostexGpuiApp;
use crate::app::helpers::board_gxserver::typed_operations::parse_gpui_gxserver_rpc_result;
use crate::app::helpers::remote::ide_open::gpui_remote_gxserver_post_typed_operation;
use crate::app::helpers::remote::machine_urls::{GpuiRemoteMachineUrl, gpui_remote_machine_url};
use crate::app::model::runtime_state::GpuiRemoteGxserverRequestTarget;

/// How long a computer's answer holds: its address hardly ever changes.
const KNOWN_FOR: Duration = Duration::from_secs(300);
/// Tailscale may be turned on meanwhile.
const UNKNOWN_FOR: Duration = Duration::from_secs(30);
const COMPUTER_ANSWERS_WITHIN: Duration = Duration::from_secs(2);
/// A server that is not there says so at once. Only a firewall says nothing.
const CONNECTS_WITHIN: Duration = Duration::from_millis(700);
const PAGE_ANSWERS_WITHIN: Duration = Duration::from_millis(1500);

/// Each computer's address and when it was asked for, by machine id.
type Known = HashMap<String, (Instant, Option<Ipv4Addr>)>;
static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);

/// A page that may have a Tailscale address.
pub(crate) struct TailnetLook {
    url: Url,
    target: GpuiRemoteGxserverRequestTarget,
}

impl TailnetLook {
    /// The page's address there, when it answers this computer. Blocks for a moment.
    pub(crate) fn address(self) -> Option<String> {
        address_at(self.url, tailnet_ip(&self.target)?)
    }
}

impl GhostexGpuiApp {
    /// `None` for a page of this computer, for Ghostex's own pages (they have a way of their own),
    /// and for one that has another address than localhost already.
    pub(crate) fn tailnet_look(&self, url: &str, machine_id: Option<&str>) -> Option<TailnetLook> {
        let target = self.gpui_remote_gxserver_request_target(machine_id?)?;
        let own = gpui_remote_machine_url(url, &target);
        if !matches!(own, GpuiRemoteMachineUrl::MachineLoopback) {
            return None;
        }
        let url = Url::parse(&crate::app::helpers::normalize_address(url)?).ok()?;
        has_tailnet_address(&url).then_some(TailnetLook { url, target })
    }
}

/// A `*.localhost` name tells one server from another, which a number can't.
fn has_tailnet_address(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    url.scheme() == "http" && !host.to_ascii_lowercase().ends_with(".localhost")
}

/// The computer's Tailscale address, as its gxserver says it. Blocks for a moment.
pub(crate) fn tailnet_ip(target: &GpuiRemoteGxserverRequestTarget) -> Option<Ipv4Addr> {
    // One that is only linked answers no such question.
    if !matches!(target.linked_server(), Ok(None)) {
        return None;
    }
    let known = KNOWN.lock().ok().and_then(|known| {
        let (asked, ip) = *known.get(&target.machine_id)?;
        let holds = if ip.is_some() { KNOWN_FOR } else { UNKNOWN_FOR };
        (asked.elapsed() < holds).then_some(ip)
    });
    if let Some(ip) = known {
        return ip;
    }
    let ip = ask_for_tailnet_ip(target);
    if let Ok(mut known) = KNOWN.lock() {
        known.insert(target.machine_id.clone(), (Instant::now(), ip));
    }
    ip
}

fn ask_for_tailnet_ip(target: &GpuiRemoteGxserverRequestTarget) -> Option<Ipv4Addr> {
    let (status, body) = gpui_remote_gxserver_post_typed_operation(
        target,
        "/api/remoteAccessStatus",
        &serde_json::json!({}),
        COMPUTER_ANSWERS_WITHIN,
    )
    .ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    tailnet_ip_of_status(&parse_gpui_gxserver_rpc_result(&body).ok()?)
}

fn tailnet_ip_of_status(status: &serde_json::Value) -> Option<Ipv4Addr> {
    let tailscale = &status["tailscale"];
    if tailscale["running"] != true {
        return None;
    }
    let ip: Ipv4Addr = tailscale["ip"].as_str()?.parse().ok()?;
    let [a, b, ..] = ip.octets();
    (a == 100 && (64..128).contains(&b)).then_some(ip)
}

/// `url`, a page on the localhost of the computer at `ip`, as it answers there. Blocks for a
/// moment.
pub(crate) fn tailnet_address(url: &str, ip: Ipv4Addr) -> Option<String> {
    let url = Url::parse(url).ok().filter(has_tailnet_address)?;
    address_at(url, ip)
}

fn address_at(mut url: Url, ip: Ipv4Addr) -> Option<String> {
    let port = url.port_or_known_default()?;
    url.set_host(Some(&ip.to_string())).ok()?;
    TcpStream::connect_timeout(&SocketAddr::from((ip, port)), CONNECTS_WITHIN).ok()?;
    shows_its_page(url.as_str()).then(|| url.to_string())
}

/// Asked with HEAD, as in `outside_address.rs`. A server that refuses the host (Django, a proxy)
/// answers with one of these, and its page works at localhost. One that takes long builds the page.
fn shows_its_page(url: &str) -> bool {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(PAGE_ANSWERS_WITHIN))
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    match ureq::Agent::new_with_config(config).head(url).call() {
        Ok(answer) => !matches!(answer.status().as_u16(), 400 | 403 | 421),
        Err(error) => matches!(error, ureq::Error::Timeout(_)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    fn status(running: bool, ip: &str) -> serde_json::Value {
        serde_json::json!({"tailscale": {"running": running, "ip": ip}})
    }

    #[test]
    fn only_a_running_tailscale_has_an_address() {
        let ip = Some(Ipv4Addr::new(100, 64, 0, 7));
        assert_eq!(tailnet_ip_of_status(&status(true, "100.64.0.7")), ip);
        assert_eq!(tailnet_ip_of_status(&status(false, "100.64.0.7")), None);
        assert_eq!(tailnet_ip_of_status(&status(true, "192.168.1.7")), None);
        assert_eq!(tailnet_ip_of_status(&serde_json::json!({})), None);
    }

    /// A server that answers every request with `answer`.
    fn server(answer: &'static str) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut visit in listener.incoming().flatten() {
                let _ = visit.set_read_timeout(Some(Duration::from_millis(200)));
                let _ = visit.read(&mut [0; 1024]);
                let _ = visit.write_all(answer.as_bytes());
            }
        });
        port
    }

    #[test]
    fn a_page_is_taken_where_it_answers() {
        let here = Ipv4Addr::LOCALHOST;
        let port = server("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(
            tailnet_address(&format!("http://localhost:{port}/a?b=c#d"), here),
            Some(format!("http://127.0.0.1:{port}/a?b=c#d"))
        );
        let port = server("HTTP/1.1 400 No\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(
            tailnet_address(&format!("http://localhost:{port}/"), here),
            None
        );
    }

    #[test]
    fn https_and_named_servers_stay_at_localhost() {
        let here = Ipv4Addr::LOCALHOST;
        assert_eq!(tailnet_address("https://localhost:3000/", here), None);
        assert_eq!(tailnet_address("http://shop.localhost:3000/", here), None);
    }

    #[test]
    fn a_server_that_is_not_there_has_none() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let url = format!("http://localhost:{port}/");
        assert_eq!(tailnet_address(&url, Ipv4Addr::LOCALHOST), None);
    }
}
