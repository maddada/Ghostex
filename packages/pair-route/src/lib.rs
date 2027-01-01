//! One approved pair. The backup copies a TLS stream to a fixed endpoint. It
//! has neither endpoint's private key and cannot name an HTTP method or URL.
use anyhow::{bail, ensure, Context, Result};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
};
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    server::WebPkiClientVerifier,
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    io::{ErrorKind, Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

pub mod computer_key;
pub mod easy;
pub mod mesh;
pub mod notes;
pub mod phones;
mod ways;

use ways::{open_tls, pass_on};
pub use ways::{Recorded, To, Ways};

const DNS: &str = "pair.ghostex.invalid";
const LIMIT: usize = 16 * 1024 * 1024;
/// The most one request or one reply may hold.
pub const MESSAGE_LIMIT: usize = LIMIT;
const HELLO: &[u8; 6] = b"GXPR1\0";
const HUB_REVOKE_DOMAIN: &[u8] = b"GXPR1-HUB-REVOKE\0";
const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 65 });
/// How long a computer may take to accept a connection.
const CONNECT: Duration = Duration::from_secs(3);
const PREAUTH_DEADLINE: Duration = Duration::from_secs(2);
/// Through a relay each word of the handshake takes longer.
const DOOR_PREAUTH_DEADLINE: Duration = Duration::from_secs(10);
/// All of a mesh message, and all of its answer. A trickle doesn't extend either.
const MESH_DEADLINE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 12 });
const HUB_POLL: Duration = Duration::from_millis(50);

const HOP_DIRECT: u8 = 0;
const HOP_TO_HUB: u8 = 1;
const HOP_FROM_HUB: u8 = 2;
const HOP_HUB_REVOKE: u8 = 3;

const MODE_CALL: u8 = 1;
const MODE_REVOKE_PAIR: u8 = 2;
const MODE_REVOKE_BACKUP: u8 = 3;
const MODE_MESH: u8 = 4;

const MAX_ACTIVE_TOTAL: usize = 24;
const MAX_ACTIVE_PER_PAIR: usize = 8;
// Reserve half a pair's capacity for the opposite address. This cap also
// applies across all pairs, so one endpoint cannot fill the entire relay.
const MAX_RELAYS_PER_SOURCE: usize = MAX_ACTIVE_PER_PAIR / 2;
/// Direct connections of one computer. Its half of the slots stays free for the others.
const MAX_ACTIVE_PER_SOURCE: usize = MAX_ACTIVE_TOTAL / 2;
/// Calls still worked on after their caller gave up, per pair and in all (`ActiveCounts::give_back`).
const MAX_GIVEN_UP_PER_PAIR: usize = 24;
const MAX_GIVEN_UP_TOTAL: usize = 72;
const MAX_PREAUTH_PER_IP: usize = 8;
const MAX_PREAUTH_TOTAL: usize = 64;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct End {
    pub server_id: String,
    pub name: String,
    pub address: SocketAddr,
    pub certificate: Vec<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Identity {
    pub public: End,
    key: Vec<u8>,
}

impl Identity {
    pub fn new(server_id: String, name: String, address: SocketAddr) -> Result<Self> {
        // Signed revocations require P-256 even when rcgen defaults to P-384.
        let signing_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
        let cert =
            rcgen::CertificateParams::new(vec![DNS.to_owned()])?.self_signed(&signing_key)?;
        Ok(Self {
            public: End {
                server_id,
                name,
                address,
                certificate: cert.der().to_vec(),
            },
            key: signing_key.serialize_der(),
        })
    }
    fn certs(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.public.certificate.clone())]
    }
    fn key(&self) -> rustls::pki_types::PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key.clone()).into()
    }
    fn sign_hub_revoke(&self, id: &[u8; 32], from: usize, kind: RevokeKind) -> Result<Vec<u8>> {
        self.sign(&hub_revoke_payload(id, from, kind))
    }
    fn sign(&self, payload: &[u8]) -> Result<Vec<u8>> {
        let rng = SystemRandom::new();
        let key_pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &self.key, &rng)
            .map_err(|_| anyhow::anyhow!("Invalid pair signing key."))?;
        let sig = key_pair
            .sign(&rng, payload)
            .map_err(|_| anyhow::anyhow!("Could not sign for this computer."))?;
        Ok(sig.as_ref().to_vec())
    }
}

fn hub_revoke_payload(id: &[u8; 32], from: usize, kind: RevokeKind) -> Vec<u8> {
    let mut payload = Vec::with_capacity(HUB_REVOKE_DOMAIN.len() + 34);
    payload.extend_from_slice(HUB_REVOKE_DOMAIN);
    payload.extend_from_slice(id);
    payload.push(from as u8);
    payload.push(kind as u8);
    payload
}

fn verify_hub_revoke(
    cert_der: &[u8],
    id: &[u8; 32],
    from: usize,
    kind: RevokeKind,
    signature: &[u8],
) -> Result<()> {
    let cert = CertificateDer::from(cert_der);
    let end_entity = webpki::EndEntityCert::try_from(&cert)
        .map_err(|_| anyhow::anyhow!("Invalid peer certificate."))?;
    let payload = hub_revoke_payload(id, from, kind);
    end_entity
        .verify_signature(webpki::ring::ECDSA_P256_SHA256, &payload, signature)
        .map_err(|_| anyhow::anyhow!("Invalid revocation signature."))?;
    Ok(())
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Pair {
    pub id: [u8; 32],
    pub ends: [End; 2],
    pub hub: SocketAddr,
}

impl Pair {
    pub fn validate(&self) -> Result<()> {
        let [a, b] = &self.ends;
        ensure!(
            a.server_id != b.server_id && a.certificate != b.certificate,
            "Choose two different computers."
        );
        ensure!(
            a.address != b.address && a.address != self.hub && b.address != self.hub,
            "Choose three different endpoints."
        );
        for end in &self.ends {
            ensure!(
                end.certificate.len() < 2048 && !end.name.is_empty() && end.name.len() <= 256,
                "Invalid computer details."
            );
            roots(end)?;
        }
        Ok(())
    }
    pub fn side(&self, me: &Identity) -> Result<usize> {
        self.ends
            .iter()
            .position(|e| e == &me.public)
            .context("This approval belongs to a different computer.")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    Direct,
    /// Through the other computer's Easy Connect door.
    Easy,
    Backup,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RevokeKind {
    Pair = 1,
    Backup = 2,
}

impl RevokeKind {
    fn from_byte(b: u8) -> Option<Self> {
        match b {
            1 => Some(Self::Pair),
            2 => Some(Self::Backup),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct AccessOff;
impl std::fmt::Display for AccessOff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Agent access is off on the other computer.")
    }
}
impl std::error::Error for AccessOff {}

/// The other computer was reached, but no answer came back. An [`exchange`] that fails without it
/// never reached that computer, or was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    /// It did not take the call in time. Nothing was sent.
    Busy,
    /// It took the call and did not finish in time.
    Slow,
    /// It took the call, and the connection ended before the answer.
    CutOff,
}
impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Busy => "The other computer is too busy to take the call.",
            Self::Slow => "The other computer did not finish in time.",
            Self::CutOff => "The connection ended before the answer.",
        })
    }
}
impl std::error::Error for NoAnswer {}

fn timed_out(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
}

/// Whether the connection ended without a word, as when the other side gives up on it.
fn hung_up(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
    )
}

/// Tracks live sockets by pair ID so removal or turning Agent access off tears
/// down every in-flight direct or backup connection immediately.
#[derive(Default)]
pub struct Connections {
    by_pair: Mutex<HashMap<[u8; 32], Vec<(u64, TcpStream)>>>,
    next_id: AtomicU64,
}

impl Connections {
    fn register(self: &Arc<Self>, id: [u8; 32], stream: &TcpStream) -> Option<ConnGuard> {
        let cloned = stream.try_clone().ok()?;
        let token = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut map = self.by_pair.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(id).or_default().push((token, cloned));
        Some(ConnGuard {
            connections: Arc::clone(self),
            id,
            token,
        })
    }

    pub fn close_pair(&self, id: &[u8; 32]) {
        let streams = {
            let mut map = self.by_pair.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(id).unwrap_or_default()
        };
        for (_, stream) in streams {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn close_all(&self) {
        let all: Vec<Vec<(u64, TcpStream)>> = {
            let mut map = self.by_pair.lock().unwrap_or_else(|e| e.into_inner());
            map.drain().map(|(_, v)| v).collect()
        };
        for streams in all {
            for (_, stream) in streams {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

struct ConnGuard {
    connections: Arc<Connections>,
    id: [u8; 32],
    token: u64,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        let mut map = self
            .connections
            .by_pair
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(list) = map.get_mut(&self.id) {
            list.retain(|(t, _)| *t != self.token);
            if list.is_empty() {
                map.remove(&self.id);
            }
        }
    }
}

fn roots(end: &End) -> Result<RootCertStore> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(end.certificate.clone()))?;
    Ok(roots)
}

fn pin(chain: Option<&[CertificateDer<'_>]>, end: &End) -> Result<()> {
    ensure!(
        chain.and_then(|c| c.first()).map(|c| c.as_ref()) == Some(&end.certificate[..]),
        "The paired computer changed."
    );
    Ok(())
}

fn frame(out: &mut impl Write, data: &[u8]) -> Result<()> {
    ensure!(data.len() <= LIMIT, "Pair message too large");
    out.write_all(&(data.len() as u32).to_be_bytes())?;
    out.write_all(data)?;
    out.flush()?;
    Ok(())
}

fn read_frame(input: &mut impl Read) -> Result<Vec<u8>> {
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    ensure!(len <= LIMIT, "Pair message too large");
    let mut buf = vec![0; len];
    input.read_exact(&mut buf)?;
    Ok(buf)
}

// complete_io can perform many reads and writes before returning. Recalculate
// the remaining budget for each syscall so a trickle cannot renew the timeout.
struct Handshake<'a> {
    socket: &'a mut TcpStream,
    deadline: Instant,
}

impl Handshake<'_> {
    fn remaining(&self) -> std::io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| ErrorKind::TimedOut.into())
    }
}

impl Read for Handshake<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.socket.set_read_timeout(Some(self.remaining()?))?;
        self.socket.read(buf)
    }
}

impl Write for Handshake<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.socket.set_write_timeout(Some(self.remaining()?))?;
        self.socket.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.socket.flush()
    }
}

fn connect(addr: SocketAddr, pair: &Pair, from: usize, hop: u8) -> Result<TcpStream> {
    let mut socket = TcpStream::connect_timeout(&addr, CONNECT)?;
    greet(&mut socket, pair, from, hop)?;
    Ok(socket)
}

/// Says which pair this is about, before TLS.
fn greet(socket: &mut TcpStream, pair: &Pair, from: usize, hop: u8) -> Result<()> {
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.set_nodelay(true)?;
    let mut hello = Vec::with_capacity(HELLO.len() + 34);
    hello.extend_from_slice(HELLO);
    hello.extend_from_slice(&pair.id);
    hello.extend_from_slice(&[from as u8, hop]);
    socket.write_all(&hello)?;
    Ok(())
}

/// Only a transport failure before sending any request can select the backup.
/// Never replay a start or message if the answer gets lost.
pub fn exchange(
    pair: &Pair,
    me: &Identity,
    message: &[u8],
    backup: bool,
    ways: &dyn Ways,
) -> Result<(Route, Vec<u8>)> {
    let (route, mut tls) = open_tls(pair, me, backup, ways)?;
    tls.write_all(&[MODE_CALL])?;
    tls.flush()?;
    // Server authenticates the client and checks current approval before it sends ready.
    let mut ready = [0; 1];
    if let Err(e) = tls.read_exact(&mut ready) {
        let busy = timed_out(&e) || hung_up(&e);
        let error = anyhow::Error::from(e);
        return Err(if busy {
            error.context(NoAnswer::Busy)
        } else {
            error
        });
    }
    if ready != [1] {
        return Err(AccessOff.into());
    }
    tls.sock.set_read_timeout(Some(TIMEOUT))?;
    ensure!(message.len() <= LIMIT, "Pair message too large");
    let answer = frame(&mut tls, message).and_then(|()| read_frame(&mut tls));
    let answer = answer.map_err(|e| {
        let slow = e.downcast_ref::<std::io::Error>().is_some_and(timed_out);
        e.context(if slow {
            NoAnswer::Slow
        } else {
            NoAnswer::CutOff
        })
    })?;
    Ok((route, answer))
}

/// Trades mesh lists over the link of two computers. It works while Agent access is off, so a
/// removal or an off switch always gets through, and it never starts or messages an agent.
pub fn exchange_mesh(
    pair: &Pair,
    me: &Identity,
    message: &[u8],
    backup: bool,
    ways: &dyn Ways,
) -> Result<(Route, Vec<u8>)> {
    let (route, mut tls) = open_tls(pair, me, backup, ways)?;
    let StreamOwned { conn, sock } = &mut tls;
    let mut socket = Handshake {
        socket: sock,
        deadline: Instant::now() + MESH_DEADLINE,
    };
    let mut tls = rustls::Stream::new(conn, &mut socket);
    tls.write_all(&[MODE_MESH])?;
    frame(&mut tls, message)?;
    // The other side has its own deadlines for reading, checking and answering.
    tls.sock.deadline = Instant::now() + 2 * MESH_DEADLINE;
    Ok((route, read_frame(&mut tls)?))
}

/// Sends an authenticated pair or backup revocation to the paired endpoint
/// (direct first, then backup if allowed). Works even while Agent access is off.
pub fn revoke(pair: &Pair, me: &Identity, kind: RevokeKind, backup: bool) -> Result<Route> {
    let (route, mut tls) = open_tls(pair, me, backup, &Recorded)?;
    let mode = match kind {
        RevokeKind::Pair => MODE_REVOKE_PAIR,
        RevokeKind::Backup => MODE_REVOKE_BACKUP,
    };
    tls.write_all(&[mode])?;
    tls.flush()?;
    let mut ack = [0; 1];
    tls.read_exact(&mut ack)?;
    ensure!(ack == [1], "Peer did not confirm revocation.");
    Ok(route)
}

/// Sends a signed revocation directly to the backup hub using this endpoint's
/// pinned pair key, so the hub removes and retires its relay entry immediately.
pub fn revoke_hub(pair: &Pair, me: &Identity, kind: RevokeKind) -> Result<()> {
    let from = pair.side(me)?;
    let sig = me.sign_hub_revoke(&pair.id, from, kind)?;
    ensure!(sig.len() <= 128, "Invalid revocation signature size.");
    let mut socket = connect(pair.hub, pair, from, HOP_HUB_REVOKE)?;
    socket.write_all(&[kind as u8])?;
    socket.write_all(&(sig.len() as u16).to_be_bytes())?;
    socket.write_all(&sig)?;
    socket.flush()?;
    let mut ack = [0; 1];
    socket.read_exact(&mut ack)?;
    ensure!(ack == [1], "Hub did not confirm revocation.");
    Ok(())
}

#[derive(Clone)]
pub enum Permit {
    Endpoint {
        me: Identity,
        enabled: bool,
        backup: bool,
    },
    Hub,
}

pub trait Handler: Send + Sync + 'static {
    fn lookup(&self, id: &[u8; 32]) -> Option<(Pair, Permit)>;
    fn handle(&self, id: &[u8; 32], sender: &str, request: Vec<u8>) -> Result<Vec<u8>>;
    fn revoke(&self, _id: &[u8; 32], _sender: &str, _kind: RevokeKind) -> Result<()> {
        Ok(())
    }
    fn mesh(&self, _id: &[u8; 32], _sender: &str, _message: Vec<u8>) -> Result<Vec<u8>> {
        bail!("This link isn't between your computers.")
    }
    fn accepts_source(&self, _source: IpAddr) -> bool {
        true
    }
    /// Whether a connection from `source` can be the computer recorded at `address`.
    fn is_at(&self, _id: &[u8; 32], address: SocketAddr, source: IpAddr) -> bool {
        address.ip() == source
    }
    /// The ways to the pair's end `to`, for the hub that passes its bytes on.
    fn ways_to(&self, _id: &[u8; 32], _to: usize) -> Box<dyn Ways> {
        Box::new(Recorded)
    }
}

/// Where a connection came in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entrance {
    /// The Tailscale address, which says who is calling.
    Tailscale(IpAddr),
    /// This computer's Easy Connect door. It lets in the computers on its list, without saying
    /// which one it is; the certificates do.
    Door,
}

impl Entrance {
    fn ip(self) -> IpAddr {
        match self {
            Self::Tailscale(ip) => ip,
            Self::Door => IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
        }
    }
}

#[derive(Default)]
struct Limiter {
    preauth: Mutex<PreauthState>,
    active: Mutex<ActiveCounts>,
}

#[derive(Default)]
struct ActiveCounts {
    total: usize,
    by_pair: HashMap<[u8; 32], usize>,
    relays: HashMap<IpAddr, usize>,
    direct: HashMap<IpAddr, usize>,
    next_call: u64,
    calls: HashMap<u64, OpenCall>,
}

/// A call whose request arrived and whose answer is still being made.
struct OpenCall {
    id: [u8; 32],
    source: Source,
    /// When its caller stops waiting.
    until: Instant,
    /// Its slot went back before its work ended.
    given_up: bool,
}

/// Where an active connection came from: another endpoint that wants it relayed, or the peer
/// (or its hub) itself.
#[derive(Clone, Copy)]
enum Source {
    Relay(IpAddr),
    Endpoint(IpAddr),
}

impl ActiveCounts {
    fn of(&mut self, source: Source) -> (&mut HashMap<IpAddr, usize>, IpAddr, usize) {
        match source {
            Source::Relay(ip) => (&mut self.relays, ip, MAX_RELAYS_PER_SOURCE),
            Source::Endpoint(ip) => (&mut self.direct, ip, MAX_ACTIVE_PER_SOURCE),
        }
    }

    fn release(&mut self, id: &[u8; 32], source: Source) {
        self.total -= 1;
        if let Some(n) = self.by_pair.get_mut(id) {
            *n -= 1;
            if *n == 0 {
                self.by_pair.remove(id);
            }
        }
        let (taken, ip, _) = self.of(source);
        if let Some(n) = taken.get_mut(&ip) {
            *n -= 1;
            if *n == 0 {
                taken.remove(&ip);
            }
        }
    }

    /**
    CDXC:ServerLinks 2026-12-24 WHY:
    The caller stops waiting after `TIMEOUT`, but the work it asked for may go on for a quarter of an hour (a message to a busy agent, a long wait for a chat). Such a call kept its slot until then, so eight of them made the other computer refuse everything else over that link, long after anyone waited for them. Its slot now goes back when its caller gives up. The work is not stopped: a message that is halfway into an agent must still arrive. How many of these may pile up has its own limit; past it a call keeps its slot, as before.
    */
    fn give_back(&mut self, now: Instant) {
        let overdue: Vec<u64> = self
            .calls
            .iter()
            .filter(|(_, call)| !call.given_up && call.until <= now)
            .map(|(token, _)| *token)
            .collect();
        for token in overdue {
            let (id, source) = (self.calls[&token].id, self.calls[&token].source);
            let given_up = || self.calls.values().filter(|call| call.given_up);
            if given_up().count() >= MAX_GIVEN_UP_TOTAL
                || given_up().filter(|call| call.id == id).count() >= MAX_GIVEN_UP_PER_PAIR
            {
                continue;
            }
            self.release(&id, source);
            if let Some(call) = self.calls.get_mut(&token) {
                call.given_up = true;
            }
        }
    }
}

#[derive(Default)]
struct PreauthState {
    next_id: u64,
    total: usize,
    by_ip: HashMap<IpAddr, VecDeque<(u64, TcpStream)>>,
}

impl Limiter {
    fn acquire_preauth(
        self: &Arc<Self>,
        source: IpAddr,
        most: usize,
        stream: &TcpStream,
    ) -> Option<PreauthGuard> {
        let cloned = stream.try_clone().ok()?;
        let mut evicted = Vec::new();
        let token = {
            let mut guard = self.preauth.lock().unwrap_or_else(|e| e.into_inner());
            let state = &mut *guard;
            let queue = state.by_ip.entry(source).or_default();
            while queue.len() >= most {
                if let Some((_, old)) = queue.pop_front() {
                    state.total = state.total.saturating_sub(1);
                    evicted.push(old);
                }
            }
            if state.total >= MAX_PREAUTH_TOTAL {
                // Evict the oldest unauthenticated socket globally so idle peers cannot starve new handshakes.
                let oldest_ip = state
                    .by_ip
                    .iter()
                    .filter_map(|(ip, q)| q.front().map(|(seq, _)| (*seq, *ip)))
                    .min_by_key(|(seq, _)| *seq)
                    .map(|(_, ip)| ip);
                if let Some(ip) = oldest_ip {
                    let empty = if let Some(q) = state.by_ip.get_mut(&ip) {
                        if let Some((_, old)) = q.pop_front() {
                            state.total = state.total.saturating_sub(1);
                            evicted.push(old);
                        }
                        q.is_empty()
                    } else {
                        false
                    };
                    if empty {
                        state.by_ip.remove(&ip);
                    }
                }
            }
            state.next_id += 1;
            let token = state.next_id;
            state
                .by_ip
                .entry(source)
                .or_default()
                .push_back((token, cloned));
            state.total += 1;
            token
        };
        for old in evicted {
            let _ = old.shutdown(Shutdown::Both);
        }
        Some(PreauthGuard {
            limiter: Arc::clone(self),
            source,
            token,
            released: false,
        })
    }

    fn release_preauth(&self, source: IpAddr, token: u64) {
        let mut guard = self.preauth.lock().unwrap_or_else(|e| e.into_inner());
        let state = &mut *guard;
        let empty = if let Some(queue) = state.by_ip.get_mut(&source) {
            let before = queue.len();
            queue.retain(|(t, _)| *t != token);
            state.total = state.total.saturating_sub(before - queue.len());
            queue.is_empty()
        } else {
            false
        };
        if empty {
            state.by_ip.remove(&source);
        }
    }

    fn acquire_active(self: &Arc<Self>, id: [u8; 32], source: Source) -> Option<ActiveGuard> {
        let mut counts = self.active.lock().unwrap_or_else(|e| e.into_inner());
        counts.give_back(Instant::now());
        if counts.total >= MAX_ACTIVE_TOTAL
            || counts.by_pair.get(&id).copied().unwrap_or(0) >= MAX_ACTIVE_PER_PAIR
        {
            return None;
        }
        let (taken, ip, most) = counts.of(source);
        let slots = taken.entry(ip).or_default();
        if *slots >= most {
            return None;
        }
        *slots += 1;
        counts.total += 1;
        *counts.by_pair.entry(id).or_default() += 1;
        Some(ActiveGuard {
            limiter: self.clone(),
            id,
            source,
            call: None,
        })
    }
}

struct PreauthGuard {
    limiter: Arc<Limiter>,
    source: IpAddr,
    token: u64,
    released: bool,
}

impl PreauthGuard {
    fn release(&mut self) {
        if !self.released {
            self.released = true;
            self.limiter.release_preauth(self.source, self.token);
        }
    }
}

impl Drop for PreauthGuard {
    fn drop(&mut self) {
        self.release();
    }
}

struct ActiveGuard {
    limiter: Arc<Limiter>,
    id: [u8; 32],
    source: Source,
    call: Option<u64>,
}

impl ActiveGuard {
    /// The whole request is here: its caller waits `TIMEOUT` for the answer from now on.
    fn request_arrived(&mut self) {
        let mut counts = self
            .limiter
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        counts.next_call += 1;
        let token = counts.next_call;
        counts.calls.insert(
            token,
            OpenCall {
                id: self.id,
                source: self.source,
                until: Instant::now() + TIMEOUT,
                given_up: false,
            },
        );
        self.call = Some(token);
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        let mut counts = self
            .limiter
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let call = self.call.and_then(|token| counts.calls.remove(&token));
        if call.is_none_or(|call| !call.given_up) {
            counts.release(&self.id, self.source);
        }
    }
}

fn hub_is_live(handler: &dyn Handler, id: &[u8; 32], expected: &Pair) -> bool {
    matches!(
        handler.lookup(id),
        Some((ref current, Permit::Hub)) if current == expected
    )
}

#[allow(clippy::too_many_arguments)]
fn hub_pump(
    reader: &mut TcpStream,
    writer: &mut TcpStream,
    handler: &dyn Handler,
    id: &[u8; 32],
    expected: &Pair,
    max_bytes: u64,
    aborted: &AtomicBool,
    any: &AtomicBool,
) {
    let mut buf = [0u8; 16 * 1024];
    let mut copied = 0u64;
    let mut last_activity = Instant::now();
    let _ = reader.set_read_timeout(Some(HUB_POLL));
    let _ = writer.set_write_timeout(Some(Duration::from_secs(5)));
    while copied < max_bytes {
        if aborted.load(Ordering::Acquire) || !hub_is_live(handler, id, expected) {
            aborted.store(true, Ordering::Release);
            let _ = reader.shutdown(Shutdown::Both);
            let _ = writer.shutdown(Shutdown::Both);
            return;
        }
        let to_read = (max_bytes - copied).min(buf.len() as u64) as usize;
        match reader.read(&mut buf[..to_read]) {
            Ok(0) => {
                let _ = writer.shutdown(Shutdown::Write);
                return;
            }
            Ok(n) => {
                any.store(true, Ordering::Release);
                if aborted.load(Ordering::Acquire) || !hub_is_live(handler, id, expected) {
                    aborted.store(true, Ordering::Release);
                    let _ = reader.shutdown(Shutdown::Both);
                    let _ = writer.shutdown(Shutdown::Both);
                    return;
                }
                if writer.write_all(&buf[..n]).is_err() {
                    aborted.store(true, Ordering::Release);
                    return;
                }
                copied += n as u64;
                last_activity = Instant::now();
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                if last_activity.elapsed() >= TIMEOUT {
                    aborted.store(true, Ordering::Release);
                    let _ = reader.shutdown(Shutdown::Both);
                    let _ = writer.shutdown(Shutdown::Both);
                    return;
                }
            }
            Err(_) => {
                aborted.store(true, Ordering::Release);
                return;
            }
        }
    }
    let _ = writer.shutdown(Shutdown::Write);
}

fn serve(
    mut socket: TcpStream,
    entrance: Entrance,
    handler: &dyn Handler,
    connections: &Arc<Connections>,
    limiter: &Arc<Limiter>,
    mut preauth: PreauthGuard,
) -> Result<()> {
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    let deadline = Instant::now()
        + match entrance {
            Entrance::Tailscale(_) => PREAUTH_DEADLINE,
            Entrance::Door => DOOR_PREAUTH_DEADLINE,
        };
    let mut header = [0; 40];
    Handshake {
        socket: &mut socket,
        deadline,
    }
    .read_exact(&mut header)?;
    ensure!(
        &header[..6] == HELLO,
        "Update Ghostex on all three computers."
    );
    let id: [u8; 32] = header[6..38].try_into()?;
    let from = header[38] as usize;
    ensure!(from < 2, "Invalid direction");
    let (pair, permit) = handler
        .lookup(&id)
        .context("Pair removed or not approved")?;
    let peer = &pair.ends[from];

    // Check source IP and hop BEFORE promoting out of pre-auth into active slots.
    let hop = header[39];
    let comes_from = |address: SocketAddr| match entrance {
        Entrance::Tailscale(source) => handler.is_at(&id, address, source),
        Entrance::Door => true,
    };
    // Whose share of the slots it takes. At the door that is the end it says to be.
    let source = match entrance {
        Entrance::Tailscale(source) => source,
        Entrance::Door => peer.address.ip(),
    };
    match &permit {
        Permit::Hub => {
            ensure!(
                (hop == HOP_TO_HUB || hop == HOP_HUB_REVOKE) && comes_from(peer.address),
                "Invalid backup source"
            );
        }
        Permit::Endpoint { me, backup, .. } => {
            let direct = hop == HOP_DIRECT && comes_from(peer.address);
            let forwarded = hop == HOP_FROM_HUB && *backup && comes_from(pair.hub);
            ensure!(
                pair.side(me)? != from && (direct || forwarded),
                "Invalid endpoint"
            );
        }
    }

    // Handle signed Hub revocation right away (bounded 2s deadline, no forwarding).
    if matches!(permit, Permit::Hub) && hop == HOP_HUB_REVOKE {
        let mut meta = [0u8; 3];
        Handshake {
            socket: &mut socket,
            deadline,
        }
        .read_exact(&mut meta)?;
        let kind = RevokeKind::from_byte(meta[0]).context("Invalid revocation kind")?;
        let sig_len = u16::from_be_bytes([meta[1], meta[2]]) as usize;
        ensure!(
            sig_len > 0 && sig_len <= 128,
            "Invalid revocation signature"
        );
        let mut sig = vec![0u8; sig_len];
        Handshake {
            socket: &mut socket,
            deadline,
        }
        .read_exact(&mut sig)?;
        verify_hub_revoke(&peer.certificate, &id, from, kind, &sig)?;
        preauth.release();
        handler.revoke(&id, &peer.server_id, kind)?;
        connections.close_pair(&id);
        socket.write_all(&[1])?;
        socket.flush()?;
        return Ok(());
    }

    let promote = |mut preauth: PreauthGuard, source| -> Result<ActiveGuard> {
        let active = limiter
            .acquire_active(id, source)
            .context("Too many concurrent pair connections.")?;
        preauth.release();
        Ok(active)
    };
    match permit {
        Permit::Hub => {
            // The relay cannot see the end-to-end TLS handshake. Bound its
            // forwarding work separately from each endpoint's authenticated calls.
            let _active = promote(preauth, Source::Relay(source))?;
            let _sock_guard = connections.register(id, &socket);
            let ways = handler.ways_to(&id, 1 - from);
            let (through_door, mut target) = pass_on(&pair, from, &*ways)?;
            let _target_guard = connections.register(id, &target);
            if !hub_is_live(handler, &id, &pair) {
                let _ = target.shutdown(Shutdown::Both);
                let _ = socket.shutdown(Shutdown::Both);
                bail!("Pair removed");
            }
            let mut rx = socket.try_clone()?;
            let mut tx = target.try_clone()?;
            // Neither side can ask the relay to dial another port. Only copy a bounded stream,
            // polling lookup so removal aborts both halves immediately.
            let max = (LIMIT + 256 * 1024) as u64;
            let aborted = AtomicBool::new(false);
            let answered = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let aborted_ref = &aborted;
                let pair_ref = &pair;
                scope.spawn(move || {
                    hub_pump(
                        &mut rx,
                        &mut tx,
                        handler,
                        &id,
                        pair_ref,
                        max,
                        aborted_ref,
                        &AtomicBool::new(false),
                    );
                });
                hub_pump(
                    &mut target,
                    &mut socket,
                    handler,
                    &id,
                    pair_ref,
                    max,
                    aborted_ref,
                    &answered,
                );
                let _ = socket.shutdown(Shutdown::Both);
            });
            if through_door {
                ways.door_answered(To::Peer, answered.load(Ordering::Acquire));
            }
        }
        Permit::Endpoint { me, enabled, .. } => {
            let direct = hop == HOP_DIRECT;
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let verify = WebPkiClientVerifier::builder_with_provider(
                Arc::new(roots(peer)?),
                provider.clone(),
            )
            .build()?;
            let config = ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .with_client_cert_verifier(verify)
                .with_single_cert(me.certs(), me.key())?;
            let mut tls = StreamOwned::new(ServerConnection::new(Arc::new(config))?, socket);
            while tls.conn.is_handshaking() {
                tls.conn.complete_io(&mut Handshake {
                    socket: &mut tls.sock,
                    deadline,
                })?;
            }
            pin(tls.conn.peer_certificates(), peer)?;
            ensure!(Instant::now() < deadline, "Pair handshake timed out.");
            let mut active = promote(preauth, Source::Endpoint(peer.address.ip()))?;
            tls.sock.set_read_timeout(Some(Duration::from_secs(5)))?;
            tls.sock.set_write_timeout(Some(Duration::from_secs(5)))?;
            let mut mode = [0u8; 1];
            tls.read_exact(&mut mode)?;
            match mode[0] {
                MODE_REVOKE_PAIR => {
                    handler.revoke(&id, &peer.server_id, RevokeKind::Pair)?;
                    tls.write_all(&[1])?;
                    tls.flush()?;
                    connections.close_pair(&id);
                    return Ok(());
                }
                MODE_REVOKE_BACKUP => {
                    handler.revoke(&id, &peer.server_id, RevokeKind::Backup)?;
                    tls.write_all(&[1])?;
                    tls.flush()?;
                    return Ok(());
                }
                MODE_MESH => {
                    let StreamOwned { conn, sock } = &mut tls;
                    let mut socket = Handshake {
                        socket: sock,
                        deadline: Instant::now() + MESH_DEADLINE,
                    };
                    let mut tls = rustls::Stream::new(conn, &mut socket);
                    let message = read_frame(&mut tls)?;
                    let reply = handler.mesh(&id, &peer.server_id, message)?;
                    tls.sock.deadline = Instant::now() + MESH_DEADLINE;
                    frame(&mut tls, &reply)?;
                    return Ok(());
                }
                MODE_CALL => {}
                _ => bail!("Unknown pair command."),
            }
            // Only calls belong to the shutdown set. A revoke commits and
            // closes all calls in the handler before this socket sends its ack.
            let _sock_guard = connections
                .register(id, &tls.sock)
                .context("Could not track pair call.")?;
            let enabled = enabled
                && matches!(
                    handler.lookup(&id),
                    Some((ref current, Permit::Endpoint { enabled: true, backup, .. }))
                        if current == &pair && (direct || backup)
                );
            tls.write_all(&[enabled as u8])?;
            tls.flush()?;
            if !enabled {
                return Ok(());
            }
            let request = read_frame(&mut tls)?;
            active.request_arrived();
            if !matches!(
                handler.lookup(&id),
                Some((ref current, Permit::Endpoint { enabled: true, backup, .. }))
                    if current == &pair && (direct || backup)
            ) {
                bail!("Pair disabled or removed");
            }
            let reply = handler.handle(&id, &peer.server_id, request)?;
            if !matches!(
                handler.lookup(&id),
                Some((ref current, Permit::Endpoint { enabled: true, backup, .. }))
                    if current == &pair && (direct || backup)
            ) {
                bail!("Pair disabled or removed");
            }
            frame(&mut tls, &reply)?;
        }
    }
    Ok(())
}

/// Run only on the local Tailscale address selected by gxserver.
pub fn listen(listener: TcpListener, handler: Arc<dyn Handler>) -> Result<()> {
    listen_with_connections(listener, handler, Arc::new(Connections::default()))
}

pub fn listen_with_connections(
    listener: TcpListener,
    handler: Arc<dyn Handler>,
    connections: Arc<Connections>,
) -> Result<()> {
    accept_all(listener, handler, connections, false)
}

/// Run only on this computer's own loopback address, behind its Easy Connect door.
pub fn listen_at_door(
    listener: TcpListener,
    handler: Arc<dyn Handler>,
    connections: Arc<Connections>,
) -> Result<()> {
    accept_all(listener, handler, connections, true)
}

fn accept_all(
    listener: TcpListener,
    handler: Arc<dyn Handler>,
    connections: Arc<Connections>,
    door: bool,
) -> Result<()> {
    let limiter = Arc::new(Limiter::default());
    for accepted in listener.incoming() {
        let socket = match accepted {
            Ok(socket) => socket,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock
                        | ErrorKind::Interrupted
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::ConnectionReset
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let Ok(peer_addr) = socket.peer_addr() else {
            continue;
        };
        let entrance = if door {
            Entrance::Door
        } else {
            Entrance::Tailscale(peer_addr.ip())
        };
        let source = entrance.ip();
        // All computers share the door's one address.
        let most = if door {
            MAX_PREAUTH_TOTAL
        } else {
            MAX_PREAUTH_PER_IP
        };
        if !handler.accepts_source(source) {
            continue;
        }
        let Some(preauth) = limiter.acquire_preauth(source, most, &socket) else {
            continue;
        };
        let (handler, connections, limiter) =
            (handler.clone(), connections.clone(), limiter.clone());
        let _ = std::thread::Builder::new()
            .name("gx-pair".into())
            .spawn(move || {
                let _ = serve(socket, entrance, &*handler, &connections, &limiter, preauth);
            });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    };

    struct TestHandler {
        pair: Mutex<Option<(Pair, Permit)>>,
        delay: Duration,
        revoked: Mutex<Vec<(String, RevokeKind)>>,
    }
    impl TestHandler {
        fn new(pair: Pair, permit: Permit, delay: Duration) -> Self {
            Self {
                pair: Mutex::new(Some((pair, permit))),
                delay,
                revoked: Mutex::new(Vec::new()),
            }
        }
    }
    impl Handler for TestHandler {
        fn lookup(&self, id: &[u8; 32]) -> Option<(Pair, Permit)> {
            let guard = self.pair.lock().unwrap();
            let (pair, permit) = guard.as_ref()?;
            (pair.id == *id).then(|| (pair.clone(), permit.clone()))
        }
        fn handle(&self, _id: &[u8; 32], _sender: &str, request: Vec<u8>) -> Result<Vec<u8>> {
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
            Ok(request)
        }
        fn revoke(&self, id: &[u8; 32], sender: &str, kind: RevokeKind) -> Result<()> {
            self.revoked.lock().unwrap().push((sender.to_owned(), kind));
            let mut guard = self.pair.lock().unwrap();
            if let Some((pair, permit)) = guard.as_mut() {
                if pair.id == *id {
                    match (kind, permit) {
                        (RevokeKind::Pair, _) | (RevokeKind::Backup, Permit::Hub) => {
                            *guard = None;
                        }
                        (RevokeKind::Backup, Permit::Endpoint { backup, .. }) => {
                            *backup = false;
                        }
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn m2a_open_hub_connection_closes_immediately_on_pair_removal() {
        let ep_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ep_addr = ep_listener.local_addr().unwrap();
        let hub_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let hub_addr = hub_listener.local_addr().unwrap();

        let id = [7u8; 32];
        let a = Identity::new("Sa".into(), "A".into(), "127.0.0.1:1".parse().unwrap()).unwrap();
        let b = Identity::new("Sb".into(), "B".into(), ep_addr).unwrap();
        let pair = Pair {
            id,
            ends: [a.public.clone(), b.public.clone()],
            hub: hub_addr,
        };
        let ep_handler = Arc::new(TestHandler::new(
            pair.clone(),
            Permit::Endpoint {
                me: b,
                enabled: true,
                backup: true,
            },
            Duration::from_millis(500),
        ));
        let hub_handler = Arc::new(TestHandler::new(pair.clone(), Permit::Hub, Duration::ZERO));
        let hub_conns = Arc::new(Connections::default());
        let ep_h = ep_handler.clone();
        std::thread::spawn(move || {
            let _ = listen(ep_listener, ep_h);
        });
        let hub_h = hub_handler.clone();
        let hub_c = hub_conns.clone();
        std::thread::spawn(move || {
            let _ = listen_with_connections(hub_listener, hub_h, hub_c);
        });

        let pair_client = Pair {
            id,
            ends: [
                a.public.clone(),
                End {
                    address: "127.0.0.1:0".parse().unwrap(),
                    ..pair.ends[1].clone()
                },
            ],
            hub: hub_addr,
        };
        let removed = Arc::new(AtomicBool::new(false));
        let hub_rm = hub_handler.clone();
        let hub_c_rm = hub_conns.clone();
        let rm_flag = removed.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            *hub_rm.pair.lock().unwrap() = None;
            // Set before the close: the exchange can return as soon as it happens.
            rm_flag.store(true, Ordering::SeqCst);
            hub_c_rm.close_pair(&id);
        });
        let result = exchange(&pair_client, &a, b"hello-after-remove", true, &Recorded);
        assert!(removed.load(Ordering::SeqCst));
        assert!(
            result.is_err(),
            "in-flight hub relay must abort when pair is removed, got {result:?}"
        );
    }

    #[test]
    fn m2b_unauthenticated_idle_sockets_do_not_block_legitimate_pair() {
        let ep_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ep_addr = ep_listener.local_addr().unwrap();

        let id = [8u8; 32];
        let a = Identity::new("Sa".into(), "A".into(), "127.0.0.1:1".parse().unwrap()).unwrap();
        let b = Identity::new("Sb".into(), "B".into(), ep_addr).unwrap();
        let pair = Pair {
            id,
            ends: [a.public.clone(), b.public.clone()],
            hub: "127.0.0.1:2".parse().unwrap(),
        };
        let ep_handler = Arc::new(TestHandler::new(
            pair.clone(),
            Permit::Endpoint {
                me: b,
                enabled: true,
                backup: false,
            },
            Duration::ZERO,
        ));
        let ep_h = ep_handler.clone();
        std::thread::spawn(move || {
            let _ = listen(ep_listener, ep_h);
        });

        let mut held = Vec::new();
        for _ in 0..24 {
            held.push(TcpStream::connect(ep_addr).unwrap());
        }
        std::thread::sleep(Duration::from_millis(80));
        let result = exchange(&pair, &a, b"legit", false, &Recorded);
        drop(held);
        assert!(
            result.is_ok(),
            "24 unauthenticated idle sockets must not block legitimate peer: {result:?}"
        );
    }

    #[test]
    fn p3_relay_cap_spans_pairs_and_releases_on_drop() {
        let limiter = Arc::new(Limiter::default());
        let a = Source::Relay("100.70.0.1".parse().unwrap());
        let b = Source::Relay("100.70.0.2".parse().unwrap());
        let mut held: Vec<_> = (0..MAX_RELAYS_PER_SOURCE)
            .map(|_| limiter.acquire_active([1; 32], a).unwrap())
            .collect();
        assert!(limiter.acquire_active([1; 32], a).is_none());
        assert!(limiter.acquire_active([2; 32], a).is_none());
        assert!(limiter.acquire_active([1; 32], b).is_some());
        assert!(limiter
            .acquire_active([1; 32], Source::Endpoint([9, 9, 9, 9].into()))
            .is_some());
        held.pop();
        assert!(limiter.acquire_active([2; 32], a).is_some());
        drop(held);
        let counts = limiter.active.lock().unwrap();
        assert_eq!(counts.total, 0);
        assert!(counts.relays.is_empty() && counts.by_pair.is_empty());
    }

    #[test]
    fn one_computer_cannot_take_every_slot_over_many_links() {
        let limiter = Arc::new(Limiter::default());
        let from = |n: u8| Source::Endpoint([100, 70, 0, n].into());
        let held: Vec<_> = (0..MAX_ACTIVE_TOTAL as u8)
            .filter_map(|n| limiter.acquire_active([n; 32], from(1)))
            .collect();
        assert_eq!(held.len(), MAX_ACTIVE_PER_SOURCE);
        assert!(limiter.acquire_active([99; 32], from(2)).is_some());
        drop(held);
        assert!(limiter.active.lock().unwrap().direct.is_empty());
    }

    #[test]
    fn n4_valid_headers_cannot_take_authenticated_slots_or_extend_handshake() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let a = Identity::new("Sa".into(), "A".into(), "127.0.0.1:1".parse().unwrap()).unwrap();
        let b = Identity::new("Sb".into(), "B".into(), addr).unwrap();
        let pair = Pair {
            id: [17; 32],
            ends: [a.public.clone(), b.public.clone()],
            hub: "127.0.0.1:2".parse().unwrap(),
        };
        let handler = Arc::new(TestHandler::new(
            pair.clone(),
            Permit::Endpoint {
                me: b,
                enabled: true,
                backup: true,
            },
            Duration::ZERO,
        ));
        std::thread::spawn(move || {
            let _ = listen(listener, handler);
        });
        let held: Vec<_> = (0..MAX_ACTIVE_PER_PAIR)
            .map(|_| connect(addr, &pair, 0, HOP_DIRECT).unwrap())
            .collect();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            exchange(&pair, &a, b"ok", false, &Recorded).unwrap().1,
            b"ok"
        );
        drop(held);

        let mut slow = connect(addr, &pair, 0, HOP_DIRECT).unwrap();
        std::thread::sleep(PREAUTH_DEADLINE / 2);
        slow.write_all(&[0x16]).unwrap();
        slow.set_read_timeout(Some(PREAUTH_DEADLINE * 3 / 4))
            .unwrap();
        assert_eq!(slow.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn signed_revocation_works_even_with_access_off_and_rejects_forged_hub_revoke() {
        let ep_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ep_addr = ep_listener.local_addr().unwrap();
        let hub_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let hub_addr = hub_listener.local_addr().unwrap();

        let id = [9u8; 32];
        let a = Identity::new("Sa".into(), "A".into(), "127.0.0.1:1".parse().unwrap()).unwrap();
        let b = Identity::new("Sb".into(), "B".into(), ep_addr).unwrap();
        let attacker =
            Identity::new("Sa".into(), "A".into(), "127.0.0.1:1".parse().unwrap()).unwrap();
        let pair = Pair {
            id,
            ends: [a.public.clone(), b.public.clone()],
            hub: hub_addr,
        };
        let ep_handler = Arc::new(TestHandler::new(
            pair.clone(),
            Permit::Endpoint {
                me: b,
                enabled: false,
                backup: true,
            },
            Duration::ZERO,
        ));
        let hub_handler = Arc::new(TestHandler::new(pair.clone(), Permit::Hub, Duration::ZERO));
        let ep_h = ep_handler.clone();
        std::thread::spawn(move || {
            let _ = listen(ep_listener, ep_h);
        });
        let hub_h = hub_handler.clone();
        std::thread::spawn(move || {
            let _ = listen(hub_listener, hub_h);
        });

        // Forged hub revocation signed with a different key must fail and leave Hub untouched.
        let mut fake_pair = pair.clone();
        fake_pair.ends[0] = attacker.public.clone();
        assert!(revoke_hub(&fake_pair, &attacker, RevokeKind::Pair).is_err());
        assert!(hub_handler.lookup(&id).is_some());

        // Real endpoint revocation works even while enabled == false.
        revoke(&pair, &a, RevokeKind::Backup, false).unwrap();
        assert!(matches!(
            ep_handler.lookup(&id),
            Some((_, Permit::Endpoint { backup: false, .. }))
        ));
        revoke(&pair, &a, RevokeKind::Pair, false).unwrap();
        assert!(ep_handler.lookup(&id).is_none());

        // Real signed hub revocation removes the Hub entry.
        revoke_hub(&pair, &a, RevokeKind::Pair).unwrap();
        assert!(hub_handler.lookup(&id).is_none());
    }

    #[test]
    fn m2a_endpoint_close_aborts_inflight_direct_call() {
        let ep_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let ep_addr = ep_listener.local_addr().unwrap();
        let id = [10u8; 32];
        let a = Identity::new("Sa".into(), "A".into(), "127.0.0.1:1".parse().unwrap()).unwrap();
        let b = Identity::new("Sb".into(), "B".into(), ep_addr).unwrap();
        let pair = Pair {
            id,
            ends: [a.public.clone(), b.public.clone()],
            hub: "127.0.0.1:2".parse().unwrap(),
        };
        let ep_handler = Arc::new(TestHandler::new(
            pair.clone(),
            Permit::Endpoint {
                me: b,
                enabled: true,
                backup: false,
            },
            Duration::from_millis(500),
        ));
        let ep_conns = Arc::new(Connections::default());
        let ep_h = ep_handler.clone();
        let ep_c = ep_conns.clone();
        std::thread::spawn(move || {
            let _ = listen_with_connections(ep_listener, ep_h, ep_c);
        });
        let ep_rm = ep_handler.clone();
        let ep_c_rm = ep_conns.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            *ep_rm.pair.lock().unwrap() = None;
            ep_c_rm.close_pair(&id);
        });
        let result = exchange(&pair, &a, b"direct-inflight", false, &Recorded);
        assert!(
            result.is_err(),
            "in-flight direct connection must abort on close_pair: {result:?}"
        );
    }

    fn why(result: Result<(Route, Vec<u8>)>) -> Option<NoAnswer> {
        result.unwrap_err().downcast_ref().copied()
    }

    #[test]
    fn only_a_computer_that_was_never_reached_reads_as_off() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let id = [11u8; 32];
        let a = Identity::new("Sa".into(), "A".into(), "127.0.0.1:1".parse().unwrap()).unwrap();
        let b = Identity::new("Sb".into(), "B".into(), listener.local_addr().unwrap()).unwrap();
        let pair = Pair {
            id,
            ends: [a.public.clone(), b.public.clone()],
            hub: "127.0.0.1:2".parse().unwrap(),
        };
        // Its port takes the connection, and its Ghostex never gets to it.
        assert_eq!(
            why(exchange(&pair, &a, b"x", false, &Recorded)),
            Some(NoAnswer::Busy)
        );
        let permit = Permit::Endpoint {
            me: b,
            enabled: true,
            backup: false,
        };
        let slow = TestHandler::new(pair.clone(), permit, TIMEOUT + Duration::from_secs(1));
        std::thread::spawn(move || {
            let _ = listen(listener, Arc::new(slow));
        });
        assert_eq!(
            why(exchange(&pair, &a, b"x", false, &Recorded)),
            Some(NoAnswer::Slow)
        );

        // Its answer is over the limit, so it hangs up.
        struct TooBig(Pair, Permit);
        impl Handler for TooBig {
            fn lookup(&self, _: &[u8; 32]) -> Option<(Pair, Permit)> {
                Some((self.0.clone(), self.1.clone()))
            }
            fn handle(&self, _: &[u8; 32], _: &str, _: Vec<u8>) -> Result<Vec<u8>> {
                Ok(vec![0; MESSAGE_LIMIT + 1])
            }
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let b = Identity::new("Sb".into(), "B".into(), listener.local_addr().unwrap()).unwrap();
        let mut big = pair.clone();
        big.ends[1] = b.public.clone();
        let permit = Permit::Endpoint {
            me: b,
            enabled: true,
            backup: false,
        };
        let too_big = TooBig(big.clone(), permit);
        std::thread::spawn(move || {
            let _ = listen(listener, Arc::new(too_big));
        });
        assert_eq!(
            why(exchange(&big, &a, b"x", false, &Recorded)),
            Some(NoAnswer::CutOff)
        );

        let mut off = pair;
        off.ends[1].address = "127.0.0.1:1".parse().unwrap();
        assert_eq!(why(exchange(&off, &a, b"x", false, &Recorded)), None);
    }

    /// Its door leads to `door`; Tailscale leads nowhere.
    struct ByDoor(SocketAddr, Mutex<Vec<bool>>);
    impl Ways for ByDoor {
        fn tailscale(&self, _to: To, _recorded: SocketAddr) -> Option<SocketAddr> {
            None
        }
        fn door(&self, to: To) -> Option<(TcpStream, Duration)> {
            let socket = TcpStream::connect(self.0).ok()?;
            (to == To::Peer).then_some((socket, Duration::from_secs(1)))
        }
        fn door_answered(&self, _to: To, answered: bool) -> bool {
            self.1.lock().unwrap().push(answered);
            false
        }
    }

    #[test]
    fn a_door_carries_a_call_only_when_the_right_computer_answers() {
        let me = |name: &str, port| {
            let address = format!("100.70.0.9:{port}").parse().unwrap();
            Identity::new(name.into(), name.into(), address).unwrap()
        };
        let (a, b) = (me("a", 5001), me("b", 5002));
        let pair = Pair {
            id: [5; 32],
            ends: [a.public.clone(), b.public.clone()],
            hub: "100.70.0.8:5003".parse().unwrap(),
        };
        let serve = |me: &Identity| {
            let permit = Permit::Endpoint {
                me: me.clone(),
                enabled: true,
                backup: false,
            };
            let handler = Arc::new(TestHandler::new(pair.clone(), permit, Duration::ZERO));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let at = listener.local_addr().unwrap();
            std::thread::spawn(move || listen_at_door(listener, handler, Default::default()));
            at
        };
        let ways = ByDoor(serve(&b), Default::default());
        let (route, answer) = exchange(&pair, &a, b"hello", false, &ways).unwrap();
        assert_eq!((route, answer.as_slice()), (Route::Easy, &b"hello"[..]));
        // Somebody else behind the same address gets nothing.
        let other = Identity::new("b".into(), "b".into(), b.public.address).unwrap();
        let ways = ByDoor(serve(&other), Default::default());
        assert!(exchange(&pair, &a, b"hello", false, &ways).is_err());
        assert_eq!(*ways.1.lock().unwrap(), [false]);
    }
}
