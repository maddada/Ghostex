//! Ghostex: the direct route, a second way for the picture to reach a far-away viewer.
//!
//! CDXC:RemoteScreen 2026-12-22 DECISION: offered "a second network route that survives lost
//! packets" for phones and far-away computers besides the faster picture, the user picked both
//! (Q2230 "plus-udp"); phones and older apps keep today's stream.
//!
//! CDXC:RemoteScreen 2026-12-22 WHY: the stream's own connection is TCP, mostly inside a tunnel.
//! On a 50 ms link that loses 1 packet in 100 it carried 2 Mbit/s of a possible 40 and 14 pictures
//! a second, because TCP slows down on every loss and holds everything behind the gap. So the
//! picture alone (and the viewer's acks for it) moves to a WebRTC data channel, the only UDP a web
//! page can open: packets carry spares that rebuild lost ones (`repair.rs`), what is still missing
//! is asked for again, and the speed follows delay and heavy loss instead of every single loss
//! (`ClientLinkCtl`). Input, sound and everything else stay on the WebSocket, which is also how the two
//! sides find each other, so only a viewer that is already let in can open this. The picture goes
//! back to the WebSocket when the route can't be opened or goes quiet.
//!
//! SEE-ALSO: web/src/direct.ts (the viewer's packets), web/src/client/direct.ts (its connection),
//! ../../sctp-proto-0.10.9 (the data channel, patched), server/src/remote_screen/helper/launch.rs
//! (the options gxserver passes).

mod repair;

use crate::hub::{Client, Hub, Out};
use bytes::Bytes;
use repair::{Sender, KEPT};
use std::cell::Cell;
use std::collections::VecDeque;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};
use str0m::channel::ChannelId;
use str0m::config::DtlsCert;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

pub struct Config {
    /// Servers (`host:port`) that tell each side its address as the internet sees it (STUN).
    pub stun: Vec<String>,
    /// Round trip from which a viewer is offered the route. Below it a lost packet is repaired
    /// about as fast by the WebSocket.
    pub min_rtt_ms: u32,
}

/// What the route's task is told.
pub enum In {
    /// A picture message for the route with this number.
    Picture(u8, Bytes),
    /// An address the viewer may be reached at.
    Candidate(String),
}
pub type Handle = mpsc::UnboundedSender<In>;

/// Where a viewer stands with the route.
#[derive(Default)]
pub struct State {
    /// The one lasting way to reach the route's task until the picture is on it, so dropping this
    /// ends it.
    task: Option<Handle>,
    asked: u32,
    /// Asked, not answered yet: one offer is taken for each time.
    expected: bool,
    /// When the viewer was last asked, or its route ended.
    since: Option<Instant>,
}

/// Times one connection is offered the route, counted anew once it held for `HELD`.
const TRIES: u32 = 3;
const HELD: Duration = Duration::from_secs(60);
/// Addresses taken from one viewer.
const ADDRESSES: usize = 32;
const RETRY: Duration = Duration::from_secs(20);
const CONNECT: Duration = Duration::from_secs(15);

/// Asks a far-away viewer to open the route, once its round trip is known. Viewers that don't know
/// the message ignore it.
pub fn offer(client: &Client, config: &Config, rtt_ms: u32) {
    let mut state = client.direct.lock();
    if rtt_ms < config.min_rtt_ms
        || !client.video.load(Ordering::Relaxed)
        || state.task.is_some()
        || state.asked >= TRIES
        || state.since.is_some_and(|t| t.elapsed() < RETRY)
    {
        return;
    }
    state.asked += 1;
    state.expected = true;
    state.since = Some(Instant::now());
    let stun: Vec<_> = config.stun.iter().map(|s| format!("stun:{s}")).collect();
    client.send(Out::Text(
        serde_json::json!({"t": "directAsk", "stun": stun}).to_string(),
    ));
}

/// The viewer's connection offer (SDP): starts its route.
pub fn start(hub: &Arc<Hub>, client: &Arc<Client>, config: &Arc<Config>, sdp: &str) {
    let mut state = client.direct.lock();
    if state.task.is_some() || !state.expected || sdp.len() > 64 * 1024 {
        return;
    }
    state.expected = false;
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = tx.downgrade();
    state.task = Some(tx);
    // Addresses come one by one (`candidate`), where they are looked at and counted.
    let sdp: String = sdp
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("a=candidate"))
        .collect();
    let config = config.clone();
    let route = Route {
        hub: hub.clone(),
        client: client.clone(),
        began: Instant::now(),
    };
    tokio::spawn(async move {
        let ended = contain(run(&route.hub, &route.client, &config, &sdp, handle, rx)).await;
        let ended = ended.unwrap_or_else(|| "it crashed".into());
        log::info!("client {}: direct route ended: {ended}", route.client.id);
    });
}

thread_local! {
    static CONTAINED: Cell<bool> = const { Cell::new(false) };
}

/// Whether a panic on this thread now is one of a route's, which ends only the route: strangers can
/// send its sockets anything, and the screen must not stop for that (`run` in lib.rs ends the
/// helper on every other panic).
pub fn contained() -> bool {
    CONTAINED.get()
}

/// What `f` comes to, or None when it panicked.
async fn contain<T>(f: impl Future<Output = T>) -> Option<T> {
    let mut f = std::pin::pin!(f);
    std::future::poll_fn(|cx| {
        CONTAINED.set(true);
        let polled = catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(cx)));
        CONTAINED.set(false);
        match polled {
            Ok(poll) => poll.map(Some),
            Err(_) => Poll::Ready(None),
        }
    })
    .await
}

/// Puts the picture back on the WebSocket when the route ends, however it does.
struct Route {
    hub: Arc<Hub>,
    client: Arc<Client>,
    began: Instant,
}

impl Drop for Route {
    fn drop(&mut self) {
        {
            let mut state = self.client.direct.lock();
            state.task = None;
            state.since = Some(Instant::now());
            // A viewer out of sight answers nothing, which says nothing about the route.
            let hidden = !self.client.video.load(Ordering::Relaxed);
            if hidden {
                state.since = None;
            }
            if hidden || self.began.elapsed() > HELD {
                state.asked = 0;
            }
        }
        if self.client.direct_on.swap(false, Ordering::Relaxed) {
            self.client.send(Out::Direct(None));
            change_ways(&self.hub, &self.client);
        }
    }
}

pub fn candidate(client: &Client, line: &str) {
    if let Some(task) = &client.direct.lock().task {
        let _ = task.send(In::Candidate(line.to_owned()));
    }
}

/// The viewer is gone, or closed the route: the task ends once nothing can reach it.
pub fn stop(client: &Client) {
    client.direct.lock().task = None;
}

/// The picture starts over on the other way with a whole frame. What is still on the old one is
/// late, or lost, and must neither be waited for nor slow the new one down.
fn change_ways(hub: &Hub, client: &Client) {
    client.started.store(false, Ordering::Relaxed);
    client.needs_keyframe.store(true, Ordering::Relaxed);
    client.new_path();
    hub.wake();
}

struct Arrived {
    at: SocketAddr,
    from: SocketAddr,
    data: Vec<u8>,
}

async fn run(
    hub: &Hub,
    client: &Client,
    config: &Config,
    sdp: &str,
    handle: mpsc::WeakUnboundedSender<In>,
    mut rx: mpsc::UnboundedReceiver<In>,
) -> String {
    let (sockets, mut net, _readers) = open_sockets().await;
    if sockets.is_empty() {
        return "no network".into();
    }
    let Some(certificate) = certificate() else {
        return "no certificate".into();
    };
    let mut rtc = Rtc::builder()
        .set_dtls_cert(certificate)
        .set_sctp_max_buffered_amount(4 << 20)
        .build(Instant::now());
    for (_, at) in &sockets {
        if let Ok(c) = Candidate::host(*at, "udp") {
            rtc.add_local_candidate(c);
        }
    }
    for (outside, base) in seen_from_outside(&config.stun, &sockets, &mut net).await {
        log::debug!("seen from outside as {outside}, sending from {base}");
        if let Ok(c) = Candidate::server_reflexive(outside, base, "udp") {
            rtc.add_local_candidate(c);
        }
    }
    let answer = str0m::change::SdpOffer::from_sdp_string(sdp)
        .map_err(|e| e.to_string())
        .and_then(|o| rtc.sdp_api().accept_offer(o).map_err(|e| e.to_string()));
    match answer {
        Ok(a) => client.send(Out::Text(
            serde_json::json!({"t": "directAnswer", "sdp": a.to_sdp_string()}).to_string(),
        )),
        Err(e) => return format!("bad offer: {e}"),
    }

    let opened = Instant::now();
    let mut addresses = 0;
    let mut channel: Option<ChannelId> = None;
    let mut sender = Sender::new(0);
    let mut queue: VecDeque<Bytes> = VecDeque::new();
    let mut loss = 0.01f32;
    let mut heard = Instant::now();
    let mut beat = Instant::now();
    // Bytes that may go out now: a big frame leaves in a few milliseconds instead of one burst,
    // which small buffers on the way would drop.
    let mut room = 0f64;
    let mut filled = Instant::now();
    loop {
        let wake = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => break t,
                Ok(Output::Transmit(t)) => {
                    if let Some((socket, _)) = sockets.iter().find(|(_, at)| *at == t.source) {
                        let _ = socket.try_send_to(&t.contents, t.destination);
                    }
                }
                Ok(Output::Event(event)) => match event {
                    Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                        return "disconnected".into()
                    }
                    Event::ChannelOpen(id, _) => {
                        channel = Some(id);
                        heard = Instant::now();
                        if !client.direct_on.load(Ordering::Relaxed) {
                            // From here on the writer keeps the task alive, so it ends with the
                            // viewer.
                            let Some(handle) = handle.upgrade() else {
                                return "viewer gone".into();
                            };
                            client.direct_on.store(true, Ordering::Relaxed);
                            client.send(Out::Direct(Some(handle)));
                            change_ways(hub, client);
                            log::info!("client {}: picture on the direct route", client.id);
                        }
                    }
                    Event::ChannelClose(_) => return "closed by the viewer".into(),
                    Event::ChannelData(d) => {
                        heard = Instant::now();
                        if let Ok(text) = std::str::from_utf8(&d.data) {
                            on_text(hub, client, text, &mut sender, &mut queue, &mut loss);
                        }
                    }
                    _ => {}
                },
                Err(e) => return e.to_string(),
            }
        };
        if !rtc.is_alive() {
            return "closed".into();
        }

        let now = Instant::now();
        let rtt = client.min_rtt_ms.load(Ordering::Relaxed);
        let mut next = wake;
        if let Some(id) = channel {
            if now - heard > Duration::from_millis(1000 + 4 * rtt as u64) {
                return "the viewer went quiet".into();
            }
            // Never slower than what empties the queue in time for the next picture: a queue that
            // grows here would look like a full connection.
            let waiting: usize = queue.iter().map(|p| p.len()).sum();
            let target = hub.target_kbps.load(Ordering::Relaxed) as f64 * 125.0;
            let speed = (target * 2.5).max(waiting as f64 / 0.012).max(500_000.0);
            room = (room + (now - filled).as_secs_f64() * speed).min(speed * 0.004);
            filled = now;
            let mut wrote = false;
            while room > 0.0 {
                let Some(packet) = queue.front() else { break };
                match rtc.channel(id).map(|mut c| c.write(true, packet)) {
                    Some(Ok(true)) => {}
                    Some(Ok(false)) => break,
                    Some(Err(e)) => return e.to_string(),
                    None => return "closed".into(),
                }
                room -= packet.len() as f64;
                queue.pop_front();
                wrote = true;
                beat = now;
            }
            // While pictures are on the way, say often what was last sent.
            let every = if client.backlog().0 > 0 { 20 } else { 250 };
            let due = beat + Duration::from_millis(every);
            if queue.is_empty() && now >= due {
                if let Some(mut c) = rtc.channel(id) {
                    let _ = c.write(true, &sender.beat(rtt));
                }
                beat = now;
                wrote = true;
            }
            if wrote {
                continue;
            }
            next = next.min(if queue.is_empty() {
                due
            } else {
                now + Duration::from_millis(1)
            });
        } else if opened.elapsed() > CONNECT {
            return "could not connect".into();
        } else {
            next = next.min(opened + CONNECT + Duration::from_millis(1));
        }

        tokio::select! {
            m = rx.recv() => match m {
                None => return "viewer gone".into(),
                Some(In::Picture(route, data)) => {
                    if route != sender.route() {
                        sender = Sender::new(route);
                        queue.clear();
                    }
                    sender.message(&data, loss, &mut queue);
                }
                // Phones hide some of theirs behind a made-up name; their packets still arrive.
                Some(In::Candidate(_)) if addresses >= ADDRESSES => {}
                Some(In::Candidate(line)) => match Candidate::from_sdp_string(&line) {
                    Ok(c) if !reachable(c.addr().ip()) => {}
                    Ok(c) => {
                        log::debug!("viewer at {}", c.addr());
                        rtc.add_remote_candidate(c);
                        addresses += 1;
                        // Its timer is still the one from before this address: without a nudge it
                        // never calls out, and a home router lets nobody in who was not called.
                        if let Err(e) = rtc.handle_input(Input::Timeout(Instant::now())) {
                            return e.to_string();
                        }
                    }
                    Err(e) => log::debug!("viewer address not used: {e}"),
                }
            },
            Some(p) = net.recv() => {
                if let Ok(r) = Receive::new(Protocol::Udp, p.from, p.at, &p.data) {
                    let input = Input::Receive(Instant::now(), r);
                    if rtc.accepts(&input) {
                        if let Err(e) = rtc.handle_input(input) {
                            return e.to_string();
                        }
                    }
                }
            }
            _ = tokio::time::sleep_until(next.into()) => {
                if let Err(e) = rtc.handle_input(Input::Timeout(Instant::now())) {
                    return e.to_string();
                }
            }
        }
    }
}

/// A certificate for this one route; the viewer knows it by the fingerprint in the answer.
fn certificate() -> Option<DtlsCert> {
    let key = rcgen::KeyPair::generate().ok()?;
    let cert = rcgen::CertificateParams::default().self_signed(&key).ok()?;
    Some(DtlsCert {
        certificate: cert.der().to_vec(),
        private_key: key.serialize_der(),
    })
}

/// The viewer's side of the route: acks, lost packets it wants again, whole pictures and its count
/// of losses.
fn on_text(
    hub: &Hub,
    client: &Client,
    text: &str,
    sender: &mut Sender,
    queue: &mut VecDeque<Bytes>,
    loss: &mut f32,
) {
    if client.heard() {
        hub.wake();
    }
    let (cmd, rest) = text.split_once(',').unwrap_or((text, ""));
    let mut numbers = rest.split(',').map_while(|n| n.parse::<u32>().ok());
    match cmd {
        // a,<frame>,<ms its decoder took>,<ms it waited for repairs>, as on the WebSocket.
        "a" => {
            if let Some(id) = numbers.next() {
                let decode_ms = numbers.next().map(f64::from);
                client.on_ack(id, decode_ms, numbers.next().unwrap_or(0).into());
                hub.wake();
            }
        }
        // n,<route>,<sequence>...
        "n" if numbers.next() == Some(sender.route() as u32) => {
            let rtt = client.min_rtt_ms.load(Ordering::Relaxed) as u64;
            let wait = Duration::from_millis(rtt * 3 / 4);
            // More than a whole memory of packets waiting: asking again only adds to it.
            let room = KEPT.saturating_sub(queue.len()).min(1000);
            let again: Vec<_> = numbers
                .take(room)
                .filter_map(|n| sender.again(n, wait))
                .collect();
            for packet in again.into_iter().rev() {
                queue.push_front(packet);
            }
        }
        "kf" => {
            client.started.store(false, Ordering::Relaxed);
            client.needs_keyframe.store(true, Ordering::Relaxed);
            hub.wake();
        }
        // l,<lost>,<sent>
        "l" => {
            if let (Some(lost), Some(total @ 1..)) = (numbers.next(), numbers.next()) {
                let now = (lost as f32 / total as f32).min(1.0);
                // Up at once, down over some seconds.
                *loss = now.max(*loss * 0.8 + now * 0.2);
                client
                    .loss_permille
                    .store((now * 1000.0) as u32, Ordering::Relaxed);
            }
        }
        _ => {}
    }
}

type Socket = (Arc<UdpSocket>, SocketAddr);

/// One UDP socket on each of this computer's addresses, all read into one queue.
async fn open_sockets() -> (
    Vec<Socket>,
    mpsc::Receiver<Arrived>,
    tokio::task::JoinSet<()>,
) {
    let (tx, rx) = mpsc::channel(4096);
    let mut readers = tokio::task::JoinSet::new();
    let mut sockets = Vec::new();
    for ip in own_addresses() {
        let Ok(socket) = UdpSocket::bind((ip, 0)).await else {
            continue;
        };
        let Ok(at) = socket.local_addr() else {
            continue;
        };
        let socket = Arc::new(socket);
        sockets.push((socket.clone(), at));
        let tx = tx.clone();
        readers.spawn(async move {
            let mut buf = vec![0u8; 2048];
            loop {
                match socket.recv_from(&mut buf).await {
                    Ok((n, from)) => {
                        let data = buf[..n].to_vec();
                        if tx.send(Arrived { at, from, data }).await.is_err() {
                            break;
                        }
                    }
                    // Windows reports a refused earlier packet here.
                    Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                }
            }
        });
    }
    (sockets, rx, readers)
}

/// Whether another computer can have this address: calls go out to no other, so a viewer can't
/// point this computer at its own services or at everyone on its network.
fn reachable(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    let local = match ip {
        IpAddr::V4(v4) => v4.is_link_local() || v4.is_broadcast() || v4.octets()[0] == 0,
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    };
    !(local || ip.is_loopback() || ip.is_unspecified() || ip.is_multicast())
}

/// This computer's addresses a viewer could reach. The networks of containers and virtual machines
/// on this computer are left out.
#[cfg(unix)]
fn own_addresses() -> Vec<IpAddr> {
    const INSIDE: [&str; 7] = ["docker", "br-", "veth", "virbr", "podman", "cni", "lxc"];
    let mut all: Vec<IpAddr> = Vec::new();
    for i in nix::ifaddrs::getifaddrs().into_iter().flatten() {
        if INSIDE.iter().any(|name| i.interface_name.starts_with(name)) {
            continue;
        }
        let Some(address) = i.address else { continue };
        let ip = match (address.as_sockaddr_in(), address.as_sockaddr_in6()) {
            (Some(v4), _) => IpAddr::V4(v4.ip()),
            (_, Some(v6)) => IpAddr::V6(v6.ip()),
            _ => continue,
        };
        if reachable(ip) && !all.contains(&ip) {
            all.push(ip);
        }
    }
    all.truncate(8);
    all
}

/// The address the default route uses; connecting a UDP socket sends nothing.
#[cfg(not(unix))]
fn own_addresses() -> Vec<IpAddr> {
    let own = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.connect("192.0.2.1:9")?;
        s.local_addr()
    });
    own.ok().map(|a| a.ip()).into_iter().collect()
}

const STUN_COOKIE: u32 = 0x2112_a442;

/// Asks the STUN servers which address this computer's packets come from: (outside, own).
async fn seen_from_outside(
    servers: &[String],
    sockets: &[Socket],
    net: &mut mpsc::Receiver<Arrived>,
) -> Vec<(SocketAddr, SocketAddr)> {
    let mut id = [0u8; 12];
    if servers.is_empty() || getrandom::fill(&mut id).is_err() {
        return Vec::new();
    }
    let mut ask = vec![0, 1, 0, 0];
    ask.extend(STUN_COOKIE.to_be_bytes());
    ask.extend(id);
    let give_up = tokio::time::Instant::now() + Duration::from_millis(1500);
    for server in servers {
        let found = tokio::time::timeout_at(give_up, tokio::net::lookup_host(server.as_str()));
        let Ok(Ok(addresses)) = found.await else {
            continue;
        };
        for to in addresses {
            for (socket, at) in sockets {
                if at.is_ipv4() == to.is_ipv4() {
                    let _ = socket.try_send_to(&ask, to);
                }
            }
        }
    }
    let mut seen = Vec::new();
    let mut until = give_up;
    while let Ok(Some(p)) = tokio::time::timeout_at(until, net.recv()).await {
        if let Some(outside) = stun_answer(&p.data, &id) {
            // An address of its own needs no second mention; the first answer is usually the one.
            if outside != p.at && !seen.contains(&(outside, p.at)) {
                seen.push((outside, p.at));
            }
            until = give_up.min(tokio::time::Instant::now() + Duration::from_millis(150));
        }
    }
    seen
}

/// XOR-MAPPED-ADDRESS of a STUN answer to `id`.
fn stun_answer(d: &[u8], id: &[u8; 12]) -> Option<SocketAddr> {
    if d.len() < 20 || d[..2] != [1, 1] || d[8..20] != *id {
        return None;
    }
    let mut rest = &d[20..];
    while rest.len() >= 4 {
        let kind = u16::from_be_bytes([rest[0], rest[1]]);
        let len = u16::from_be_bytes([rest[2], rest[3]]) as usize;
        let value = rest.get(4..4 + len)?;
        if kind == 0x20 && len >= 8 {
            let port = u16::from_be_bytes([value[2], value[3]]) ^ (STUN_COOKIE >> 16) as u16;
            let mask: Vec<u8> = d[4..20].to_vec();
            let plain: Vec<u8> = value[4..].iter().zip(&mask).map(|(a, b)| a ^ b).collect();
            let ip = match plain.len() {
                4 => IpAddr::from(<[u8; 4]>::try_from(plain).ok()?),
                16 => IpAddr::from(<[u8; 16]>::try_from(plain).ok()?),
                _ => return None,
            };
            return Some(SocketAddr::new(ip, port));
        }
        rest = rest.get(4 + len.next_multiple_of(4)..)?;
    }
    None
}
