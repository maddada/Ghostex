//! The only way a page check's browser reaches anything: a loopback proxy of its own that serves
//! the page being checked and lets `https` out to public addresses. One per check, gone with it.
//!
//! CDXC:AgentSandbox 2026-12-18 WHY:
//! GitHub #1797: gxserver runs the check's browser outside the sandbox of the agent that wrote the page, so the page must not read for the agent what its sandbox keeps from it. Opened as a `file://` page it could walk to any file on the computer (no page policy stops a page navigating itself) and the check would hand back its text and picture. So the page is an `http` page, which browsers never let near `file://`, and every connection the browser makes, loopback included, comes here: the page itself at an address nobody else can guess, `https` as a published page gets it (prepare.rs `PAGE_CONTENT_SECURITY_POLICY`), and nothing on this computer or its network (gxserver's own port, a router, a cloud metadata address). The address is checked after the name is resolved, and that same address is dialled.

use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use crate::{
    ghostex_cli::rpc::{CliError, CliResult},
    visual_pages::PAGE_CONTENT_SECURITY_POLICY,
};

/// The checked page's host. Browsers treat `*.localhost` as a secure context, as they do the
/// loopback address a published page is opened at.
pub(super) const PAGE_HOST: &str = "page.localhost";
const MAX_CONNECTIONS: usize = 64;
const REQUEST_HEAD_MAX_BYTES: usize = 32 * 1024;
const REQUEST_HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
/// A connection that moves nothing for this long is dropped; a check ends well before.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) struct Gate {
    address: SocketAddr,
    page_url: String,
    closed: Arc<AtomicBool>,
}

struct Served {
    page_url: String,
    html: String,
    closed: Arc<AtomicBool>,
    connections: AtomicUsize,
}

impl Gate {
    pub(super) fn open(html: &str) -> CliResult<Gate> {
        let failed =
            |error: std::io::Error| CliError::Other(format!("Could not open the page: {error}"));
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(failed)?;
        let address = listener.local_addr().map_err(failed)?;
        let page_url = format!("http://{PAGE_HOST}/{}", uuid::Uuid::new_v4().simple());
        let closed = Arc::new(AtomicBool::new(false));
        let served = Arc::new(Served {
            page_url: page_url.clone(),
            html: crate::visual_pages::with_pictures_inside(html),
            closed: Arc::clone(&closed),
            connections: AtomicUsize::new(0),
        });
        std::thread::Builder::new()
            .name("gx-page-gate".to_string())
            .spawn(move || accept(&listener, &served))
            .map_err(failed)?;
        Ok(Gate {
            address,
            page_url,
            closed,
        })
    }

    pub(super) fn page_url(&self) -> &str {
        &self.page_url
    }

    /// What makes the browser use this gate for everything, its own loopback requests included.
    pub(super) fn browser_args(&self) -> [String; 4] {
        [
            format!("--proxy-server=http://{}", self.address),
            "--proxy-bypass-list=<-loopback>".to_string(),
            // Page calls (WebRTC) would otherwise send UDP around the proxy.
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string(),
            "--webrtc-ip-handling-policy=disable_non_proxied_udp".to_string(),
        ]
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // Wakes the listener, which then sees it is closed.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_secs(1));
    }
}

fn accept(listener: &TcpListener, served: &Arc<Served>) {
    for client in listener.incoming() {
        if served.closed.load(Ordering::SeqCst) {
            return;
        }
        let Ok(client) = client else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if served.connections.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            served.connections.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let own = Arc::clone(served);
        let started = std::thread::Builder::new()
            .name("gx-page-gate-conn".to_string())
            .spawn(move || {
                let _ = answer(client, &own);
                own.connections.fetch_sub(1, Ordering::SeqCst);
            });
        if started.is_err() {
            served.connections.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

fn answer(mut client: TcpStream, served: &Served) -> std::io::Result<()> {
    client.set_read_timeout(Some(REQUEST_HEAD_TIMEOUT))?;
    client.set_write_timeout(Some(IDLE_TIMEOUT))?;
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    // Read a byte at a time: what follows a CONNECT's head belongs to the tunnel.
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= REQUEST_HEAD_MAX_BYTES || client.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let mut words = head.lines().next().unwrap_or_default().split(' ');
    let (method, target) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    if method == "CONNECT" {
        return match dial_public(target) {
            Some(server) => {
                client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
                tunnel(client, server)
            }
            None => refuse(client),
        };
    }
    if method == "GET" && target.split('?').next() == Some(served.page_url.as_str()) {
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nContent-Security-Policy: {PAGE_CONTENT_SECURITY_POLICY}\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            served.html.len(),
        )?;
        client.write_all(served.html.as_bytes())?;
        return client.shutdown(Shutdown::Write);
    }
    refuse(client)
}

fn refuse(mut client: TcpStream) -> std::io::Result<()> {
    client
        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
    client.shutdown(Shutdown::Write)
}

fn dial_public(target: &str) -> Option<TcpStream> {
    target
        .to_socket_addrs()
        .ok()?
        .filter(|address| is_public(address.ip()))
        .take(4)
        .find_map(|address| TcpStream::connect_timeout(&address, DIAL_TIMEOUT).ok())
}

/// Whether an address is on the open internet: not this computer, its network, a VPN or Tailscale
/// peer, a cloud's metadata service, or an IPv6 spelling of one of those.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (18..20).contains(&b)))
        }
        // Only global unicast (2000::/3), without the ranges that carry an IPv4 address inside
        // (6to4, Teredo) or are documentation. NAT64 and mapped addresses are outside 2000::/3.
        IpAddr::V6(ip) => {
            let [first, second, ..] = Ipv6Addr::segments(&ip);
            first & 0xe000 == 0x2000
                && first != 0x2002
                && !(first == 0x2001 && (second < 0x200 || second == 0xdb8))
        }
    }
}

fn tunnel(client: TcpStream, server: TcpStream) -> std::io::Result<()> {
    for end in [&client, &server] {
        end.set_read_timeout(Some(IDLE_TIMEOUT))?;
        end.set_write_timeout(Some(IDLE_TIMEOUT))?;
    }
    let (from_client, to_server) = (client.try_clone()?, server.try_clone()?);
    let upload = std::thread::Builder::new()
        .name("gx-page-gate-up".to_string())
        .spawn(move || carry(from_client, to_server))?;
    carry(server, client);
    let _ = upload.join();
    Ok(())
}

/// Copies one way until it ends, then closes both so the other way ends too.
fn carry(mut from: TcpStream, mut to: TcpStream) {
    let finished = std::io::copy(&mut from, &mut to).is_ok();
    let _ = to.shutdown(if finished {
        Shutdown::Write
    } else {
        Shutdown::Both
    });
    if !finished {
        let _ = from.shutdown(Shutdown::Both);
    }
}
