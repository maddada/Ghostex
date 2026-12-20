//! The chat socket on a native target: one tungstenite thread per machine.
//!
//! The thread owns its machine's followers and endpoint; the host only ever sends it commands, so
//! nothing is shared and nothing is locked. It opens the socket only while it has both a follower
//! and a usable endpoint, subscribes every follower on each open (a reconnect's snapshot replaces
//! whatever a dropped socket lost, because gxserver has no replay contract), and walks the
//! [`RECONNECT_DELAYS_MS`](crate::RECONNECT_DELAYS_MS) ladder while the daemon is away.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use flate2::{Decompress, FlushDecompress, Status};
use ghostex_gx_protocol::{GXSERVER_PROTOCOL_VERSION, GXSERVER_PROTOCOL_VERSION_HEADER};
#[cfg(unix)]
use ghostex_paths::socket_waker::{write_with_timeout, SocketWaker};
use tungstenite::client::client_with_config;
use tungstenite::http::Uri;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{ClientRequestBuilder, Error as SocketError, Message, Utf8Bytes, WebSocket};

#[cfg(unix)]
use crate::backlog::BacklogWakerGuard;
use crate::backlog::{InboundBacklog, Place};
use crate::wire::{self, Endpoint, FollowerState, Followers, Inbound, StreamKey};

/// Where the thread hands what it read. Called on the socket thread, under the backlog's lock: it
/// must only queue the value for the host's own thread and return.
pub type InboundSink = Arc<dyn Fn(Inbound) + Send + Sync>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// A remote machine's handshake crosses its SSH tunnel and waits behind whatever the link is still
/// carrying. Through a 1 Mbps, 300 ms link most 5 s handshakes timed out after a busy moment
/// (GitHub #361, measured on the sidebar's socket, which had the same 5 s), so the chat socket
/// reconnected over and over and asked for every followed conversation's snapshot each time. This
/// computer's daemon keeps 5 s.
const REMOTE_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// The machine id the desktop gives this computer's daemon (`gx_chat::LOCAL_MACHINE_ID`).
const LOCAL_MACHINE_ID: &str = "local";
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Per-read/write buffer chunk for tungstenite. Small frames stay well below 16 KiB, and
/// tungstenite reserves full capacity once from the frame header for large snapshots; keeping the
/// read chunk small avoids zero-filling 128 KiB on every `read_in`.
const SOCKET_BUFFER_BYTES: usize = 16 * 1024;
/// How long one read may block when `SocketWaker` is unavailable, which bounds how late the
/// thread notices a command.
const READ_TIMEOUT: Duration = Duration::from_millis(10);
/// Retry delay while gxserver answers HTTP 503 (`serverStarting`): the daemon is already up and
/// finishing startup, so avoid escalating to the 2 s unreachable interval.
const SERVER_STARTING_RETRY_DELAY: Duration = Duration::from_millis(100);
/// How much wire text the thread keeps reading ahead, unparsed, while the host's backlog is full.
///
/// CDXC:SessionChat 2026-11-10 WHY:
/// gxserver keeps a 256-event queue per socket and disconnects a client that lets it fill
/// (`server/src/events.rs` `client_channel`), which costs a reconnect and a snapshot of every
/// followed chat. A thread that stopped reading whenever the host's backlog was full
/// (`backlog.rs`) could fill it during a burst: a coordinator state frame is about 490 KB of wire
/// text, so 256 of them behind the backlog and the 128 KB to 4 MB loopback socket buffers is only
/// a second or two of host work at the measured 5.4 ms per event. The thread therefore keeps
/// reading into this ordered queue of raw text, about a seventh of the frames' parsed size, and
/// parses a frame only when the host has room for it. Only when this is full too does it stop
/// reading, which is then a host behind by about 40 MB of frames, where gxserver's rule (drop the
/// slow socket rather than hold or reorder its events) is the intended answer.
const READ_AHEAD_BYTES: usize = 32 * 1024 * 1024;
/// How long one read may block when `SocketWaker` is unavailable while frames are held for the
/// host, so a held frame goes over soon after the host makes room even when the socket is quiet.
const HELD_READ_TIMEOUT: Duration = Duration::from_millis(5);
/// A snapshot of a long conversation is several megabytes; tungstenite's 16 MiB default would turn
/// a larger one into a reconnect loop.
const MAX_MESSAGE_BYTES: usize = 256 * 1024 * 1024;
/// How often the socket to another computer sends a ping.
const PING_EVERY: Duration = Duration::from_secs(15);
/// How long the socket to another computer may receive no byte at all before it counts as lost.
///
/// CDXC:RemoteMachines 2026-12-06 DECISION:
/// User: the desktop chat client pings every 15 s and a silent link counts as lost after about
/// 45 s, then reconnects. A chat on another computer read "Idle" while it worked and its model pill
/// read "Model" for minutes: the SSH forward's local end stayed open while nothing crossed it,
/// gxserver pings only phone sockets, and the chat's stall watchdog re-reads only while it believes
/// the agent works. gxserver's WebSocket answers a ping with a pong on every version, so older
/// computers need nothing new. Silence is counted in bytes, not messages: a snapshot of several
/// megabytes through a slow link takes longer than this to finish and is not a dead link. This
/// computer's own daemon is on loopback, which cannot go quiet while open, so it is not pinged.
const SILENT_AFTER: Duration = Duration::from_secs(45);

enum Command {
    Endpoint(Endpoint),
    Follow(StreamKey, u32),
    Refresh(StreamKey),
    Unfollow(StreamKey),
    Shutdown,
}

struct MachineHandle {
    commands: Sender<Command>,
    #[cfg(unix)]
    waker: Option<SocketWaker>,
}

impl MachineHandle {
    fn send(&self, command: Command) -> Result<(), Command> {
        self.commands.send(command).map_err(|err| err.0)?;
        #[cfg(unix)]
        if let Some(waker) = &self.waker {
            waker.wake();
        }
        Ok(())
    }
}

/// Authoritative host-side endpoint and follower set for one machine, kept so a failed worker
/// spawn or unexpected thread exit can respawn with full state instead of dropping endpoints or
/// active subscriptions.
#[derive(Default)]
struct MachineState {
    endpoint: Endpoint,
    followers: BTreeMap<StreamKey, u32>,
}

#[derive(Default)]
struct MachineEntry {
    state: MachineState,
    handle: Option<MachineHandle>,
    connected: Arc<AtomicBool>,
}

/// Every machine's chat socket. Dropping it stops every thread.
pub struct ChatStreams {
    sink: InboundSink,
    backlog: Arc<InboundBacklog>,
    machines: BTreeMap<String, MachineEntry>,
}

impl ChatStreams {
    /// Every frame waits at `backlog` until the host has room for it, and the host calls
    /// [`InboundBacklog::handled`] once for each one it takes.
    pub fn new(sink: InboundSink, backlog: Arc<InboundBacklog>) -> Self {
        Self {
            sink,
            backlog,
            machines: BTreeMap::new(),
        }
    }

    /// Where `machine_id`'s gxserver is. A change reconnects that machine's socket; the same value
    /// again does nothing.
    pub fn set_endpoint(&mut self, machine_id: &str, endpoint: Endpoint) {
        self.machines
            .entry(machine_id.to_string())
            .or_default()
            .state
            .endpoint = endpoint.clone();
        self.send(machine_id, Command::Endpoint(endpoint));
    }

    /// Follows a conversation with at least `limit` messages. The first follow of a conversation
    /// subscribes it on the wire; a repeat only records the window for the next reconnect, which is
    /// `store.ts`'s rule: a conversation already streaming is not asked for its snapshot again.
    pub fn follow(&mut self, machine_id: &str, project_id: &str, session_id: &str, limit: u32) {
        let key = (project_id.to_string(), session_id.to_string());
        self.machines
            .entry(machine_id.to_string())
            .or_default()
            .state
            .followers
            .insert(key.clone(), limit);
        self.send(machine_id, Command::Follow(key, limit));
    }

    /// Subscribes a followed conversation again on the live socket, which makes gxserver send a
    /// fresh authoritative snapshot. Nothing happens while the socket is down: its reconnect
    /// subscribes every follower anyway.
    pub fn refresh(&mut self, machine_id: &str, project_id: &str, session_id: &str) {
        let key = (project_id.to_string(), session_id.to_string());
        self.send(machine_id, Command::Refresh(key));
    }

    /// Whether `machine_id`'s chat WebSocket is currently open and serving subscriptions.
    pub fn is_connected(&self, machine_id: &str) -> bool {
        self.machines
            .get(machine_id)
            .is_some_and(|entry| entry.connected.load(Ordering::Acquire))
    }

    /// Stops following a conversation. The machine's socket closes with its last follower.
    pub fn unfollow(&mut self, machine_id: &str, project_id: &str, session_id: &str) {
        if let Some(entry) = self.machines.get_mut(machine_id) {
            let key = (project_id.to_string(), session_id.to_string());
            entry.state.followers.remove(&key);
            if let Some(handle) = entry.handle.as_ref() {
                if handle.send(Command::Unfollow(key)).is_err() {
                    entry.handle = None;
                }
            }
        }
    }

    fn send(&mut self, machine_id: &str, command: Command) {
        let entry = self.machines.entry(machine_id.to_string()).or_default();
        if let Some(handle) = entry.handle.as_ref() {
            if handle.send(command).is_ok() {
                return;
            }
            entry.handle = None;
        }
        // Fresh spawn (first use or recovery after an earlier spawn failure / worker exit):
        // seed the worker directly with the complete remembered endpoint and follower set so
        // no prior `set_endpoint` or `follow` is ever lost.
        if let Some(handle) = spawn(
            machine_id.to_string(),
            self.sink.clone(),
            self.backlog.clone(),
            &entry.state,
            entry.connected.clone(),
        ) {
            entry.handle = Some(handle);
        }
    }
}

impl Drop for ChatStreams {
    fn drop(&mut self) {
        for entry in self.machines.values() {
            if let Some(handle) = entry.handle.as_ref() {
                let _ = handle.send(Command::Shutdown);
            }
        }
    }
}

fn spawn(
    machine_id: String,
    sink: InboundSink,
    backlog: Arc<InboundBacklog>,
    state: &MachineState,
    connected: Arc<AtomicBool>,
) -> Option<MachineHandle> {
    let (commands, receiver) = mpsc::channel();
    #[cfg(unix)]
    let (waker, backlog_waker) = match SocketWaker::new() {
        Ok(waker) => {
            let guard = backlog.register_waker(waker.clone());
            (Some(waker), Some(guard))
        }
        Err(error) => {
            eprintln!(
                "ghostex-gx-chat-socket: wake pipe unavailable ({error}); falling back to timed reads"
            );
            (None, None)
        }
    };
    #[cfg(unix)]
    let handle_waker = waker.clone();
    let followers: Followers = state
        .followers
        .iter()
        .map(|(key, &limit)| (key.clone(), FollowerState::new(limit)))
        .collect();
    let link = Link {
        machine_id,
        commands: receiver,
        #[cfg(unix)]
        waker,
        #[cfg(unix)]
        _backlog_waker: backlog_waker,
        sink,
        ahead: ReadAhead::new(backlog.clone()),
        backlog,
        followers,
        endpoint: state.endpoint.clone(),
        catalog_revision: None,
        connected,
        attempts: 0,
    };
    if let Err(error) = thread::Builder::new()
        .name("ghostex-gx-chat-socket".into())
        .spawn(move || link.run())
    {
        eprintln!("ghostex-gx-chat-socket: failed to start socket thread ({error})");
        return None;
    }
    Some(MachineHandle {
        commands,
        #[cfg(unix)]
        waker: handle_waker,
    })
}

/// How a served socket ended.
enum End {
    /// The host is gone or asked the thread to stop.
    Stop,
    /// The last follower left: close and wait for the next one, no backoff.
    Idle,
    /// The endpoint changed: reconnect at once, no backoff.
    Moved,
    /// The daemon closed or the socket failed: walk the ladder.
    Lost,
    /// The daemon answered HTTP 503 (`serverStarting`): retry briefly without escalating.
    Starting,
}

/// The frames read from the socket and not yet handed to the host, oldest first.
struct ReadAhead {
    /// This thread's place in the backlog's line, held from the first refusal of `routed` until it
    /// goes over, and given up when the read-ahead is dropped with the socket.
    place: Place,
    /// Raw wire text, unparsed.
    frames: VecDeque<Utf8Bytes>,
    /// The wire bytes in `frames`.
    bytes: usize,
    /// The oldest frame, already routed, that the backlog had no room for yet, its wire size,
    /// and any `catalogRevision` it carried.
    routed: Option<(usize, Inbound, Option<String>)>,
    /// Whether the socket's read timeout is the short one (`HELD_READ_TIMEOUT`).
    short_reads: bool,
}

impl ReadAhead {
    fn new(backlog: Arc<InboundBacklog>) -> Self {
        Self {
            place: Place::new(backlog),
            frames: VecDeque::new(),
            bytes: 0,
            routed: None,
            short_reads: false,
        }
    }

    fn holding(&self) -> bool {
        self.routed.is_some() || !self.frames.is_empty()
    }
}

struct Link {
    machine_id: String,
    commands: Receiver<Command>,
    #[cfg(unix)]
    waker: Option<SocketWaker>,
    #[cfg(unix)]
    _backlog_waker: Option<BacklogWakerGuard>,
    sink: InboundSink,
    backlog: Arc<InboundBacklog>,
    /// What was read and not yet handed to the host.
    ahead: ReadAhead,
    followers: Followers,
    endpoint: Endpoint,
    /// Last `catalogRevision` admitted to the host for this machine, sent on reconnect so
    /// `gxserver` skips resending an unchanged model catalog.
    catalog_revision: Option<String>,
    /// True while a WebSocket connection for this machine is open and serving frames.
    connected: Arc<AtomicBool>,
    /// Failed or dropped connections in a row, reset on every successful open.
    attempts: usize,
}

impl Link {
    fn uses_waker(&self) -> bool {
        #[cfg(unix)]
        {
            self.waker.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    fn run(mut self) {
        loop {
            // Idle until there is someone to follow and somewhere to connect.
            while self.followers.is_empty() || !self.endpoint.usable() {
                match self.commands.recv() {
                    Ok(Command::Shutdown) | Err(_) => return,
                    Ok(command) => {
                        self.apply_offline(command);
                    }
                }
            }
            let remote = self.machine_id != LOCAL_MACHINE_ID;
            let end = match connect(
                &self.endpoint,
                handshake_timeout(&self.machine_id),
                self.uses_waker(),
                remote,
                self.catalog_revision.as_deref(),
            ) {
                Ok(mut socket) => {
                    self.attempts = 0;
                    self.connected.store(true, Ordering::Release);
                    let end = self.serve(&mut socket, remote);
                    self.connected.store(false, Ordering::Release);
                    // Best effort: gxserver drops a vanished client's followers either way.
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    end
                }
                Err(ConnectFailure::Starting) => End::Starting,
                Err(ConnectFailure::Other) => End::Lost,
            };
            match end {
                End::Stop => return,
                End::Idle | End::Moved => {}
                End::Starting => {
                    if self.wait_delay(SERVER_STARTING_RETRY_DELAY) {
                        return;
                    }
                }
                End::Lost => {
                    if self.back_off() {
                        return;
                    }
                }
            }
        }
    }

    /// A command while no socket is open. Answers whether it changed the endpoint.
    fn apply_offline(&mut self, command: Command) -> bool {
        match command {
            Command::Endpoint(endpoint) => {
                let moved = endpoint != self.endpoint;
                self.endpoint = endpoint;
                if moved {
                    self.attempts = 0;
                    for follower in self.followers.values_mut() {
                        follower.position = None;
                    }
                }
                moved
            }
            Command::Follow(key, limit) => {
                match self.followers.get_mut(&key) {
                    Some(follower) => follower.limit = limit,
                    None => {
                        self.followers.insert(key, FollowerState::new(limit));
                    }
                }
                false
            }
            Command::Unfollow(key) => {
                self.followers.remove(&key);
                false
            }
            Command::Refresh(key) => {
                if let Some(follower) = self.followers.get_mut(&key) {
                    follower.position = None;
                }
                false
            }
            Command::Shutdown => false,
        }
    }

    /// Waits out the ladder step while staying responsive. Returns `true` to stop.
    fn back_off(&mut self) -> bool {
        let delay = Duration::from_millis(wire::reconnect_delay_ms(self.attempts));
        self.attempts = self.attempts.saturating_add(1);
        self.wait_delay(delay)
    }

    fn wait_delay(&mut self, delay: Duration) -> bool {
        let deadline = Instant::now() + delay;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            match self.commands.recv_timeout(remaining) {
                Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => return true,
                // A new endpoint is worth trying at once rather than at the end of the step.
                Ok(command) => {
                    if self.apply_offline(command) {
                        return false;
                    }
                }
                Err(RecvTimeoutError::Timeout) => return false,
            }
        }
    }

    fn serve(&mut self, socket: &mut WebSocket<Counted>, remote: bool) -> End {
        let end = self.serve_reading(socket, remote);
        // What was read before the socket ended still reaches the host in order, as it did when
        // every frame went straight over; a stopping host gets nothing more.
        if !matches!(end, End::Stop) {
            self.hand_over(true);
        }
        self.ahead = ReadAhead::new(self.backlog.clone());
        end
    }

    /// Hands what was read ahead to the host, oldest first, for as long as its backlog has room.
    /// With no room it keeps the oldest frame and returns, unless the read-ahead is full or
    /// `flush` asks for everything, in which case it waits for room. Frames no follower wants are
    /// dropped here, against the followers as they are now.
    fn hand_over(&mut self, flush: bool) {
        loop {
            let (bytes, inbound, catalog_revision) = match self.ahead.routed.take() {
                Some(routed) => routed,
                None => {
                    let Some(text) = self.ahead.frames.pop_front() else {
                        return;
                    };
                    self.ahead.bytes -= text.len();
                    match wire::route_with_revision(
                        &self.machine_id,
                        text.as_str(),
                        &self.followers,
                    ) {
                        Some(routed) => (text.len(), routed.inbound, routed.catalog_revision),
                        None => continue,
                    }
                }
            };
            let position_update = wire::position_update(&inbound);
            let sink = &self.sink;
            // A refusal keeps this thread's place in line, so the frame goes over before anything
            // another machine's thread offers after it (`backlog.rs`).
            let Err(inbound) = self
                .ahead
                .place
                .try_admit(bytes, inbound, |inbound| sink(inbound))
            else {
                if let Some(revision) = catalog_revision {
                    self.catalog_revision = Some(revision);
                }
                if let Some(update) = position_update {
                    wire::apply_position_update(&mut self.followers, update);
                }
                continue;
            };
            if !flush && self.ahead.bytes < READ_AHEAD_BYTES {
                self.ahead.routed = Some((bytes, inbound, catalog_revision));
                return;
            }
            self.ahead.place.admit(bytes, || sink(inbound));
            if let Some(revision) = catalog_revision {
                self.catalog_revision = Some(revision);
            }
            if let Some(update) = position_update {
                wire::apply_position_update(&mut self.followers, update);
            }
        }
    }

    fn serve_reading(&mut self, socket: &mut WebSocket<Counted>, remote: bool) -> End {
        #[cfg(unix)]
        if let Some(waker) = &self.waker {
            waker.drain();
        }
        for (key, follower) in &self.followers {
            if send(
                socket,
                wire::subscribe_message(key, follower.limit, follower.position.clone(), remote),
            )
            .is_err()
            {
                return End::Lost;
            }
        }
        let mut liveness = remote.then(|| Liveness::new(socket));
        let mut inflater = remote.then(FrameInflater::new);
        loop {
            if let Some(liveness) = liveness.as_mut() {
                if liveness.check(socket).is_err() {
                    return End::Lost;
                }
            }
            loop {
                let command = match self.commands.try_recv() {
                    Ok(command) => command,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return End::Stop,
                };
                let sent = match command {
                    Command::Shutdown => return End::Stop,
                    Command::Endpoint(endpoint) => {
                        if endpoint == self.endpoint {
                            continue;
                        }
                        self.endpoint = endpoint;
                        for follower in self.followers.values_mut() {
                            follower.position = None;
                        }
                        return End::Moved;
                    }
                    Command::Follow(key, limit) => match self.followers.get_mut(&key) {
                        Some(follower) => {
                            follower.limit = limit;
                            continue;
                        }
                        None => {
                            self.followers
                                .insert(key.clone(), FollowerState::new(limit));
                            send(socket, wire::subscribe_message(&key, limit, None, remote))
                        }
                    },
                    Command::Refresh(key) => match self.followers.get_mut(&key) {
                        Some(follower) => {
                            follower.position = None;
                            let limit = follower.limit;
                            send(socket, wire::subscribe_message(&key, limit, None, remote))
                        }
                        None => continue,
                    },
                    Command::Unfollow(key) => {
                        if self.followers.remove(&key).is_none() {
                            continue;
                        }
                        let sent = send(socket, wire::unsubscribe_message(&key));
                        if self.followers.is_empty() {
                            return End::Idle;
                        }
                        sent
                    }
                };
                if sent.is_err() {
                    return End::Lost;
                }
            }
            // Every pass, including one after a read that timed out, offers the host what is held;
            // this waits only when the read-ahead is full (`READ_AHEAD_BYTES`).
            let handing = Instant::now();
            self.hand_over(false);
            // Time spent waiting for the host to take frames is this side's silence, not the link's.
            if let Some(liveness) = liveness.as_mut() {
                liveness.heard_at += handing.elapsed();
            }
            // While frames are held the reads come back quickly when `SocketWaker` is unavailable,
            // so a held frame goes over soon after the host makes room even if the socket is quiet.
            if !self.uses_waker() {
                let holding = self.ahead.holding();
                if holding != self.ahead.short_reads {
                    let timeout = if holding {
                        HELD_READ_TIMEOUT
                    } else {
                        READ_TIMEOUT
                    };
                    if socket
                        .get_ref()
                        .stream
                        .set_read_timeout(Some(timeout))
                        .is_err()
                    {
                        return End::Lost;
                    }
                    self.ahead.short_reads = holding;
                }
            }
            let text = match socket.read() {
                Ok(Message::Text(text)) => text,
                Ok(Message::Binary(bytes)) => match inflater.as_mut() {
                    Some(state) => {
                        let first_binary = state.bytes_in() == 0;
                        match state.inflate(&bytes) {
                            Ok(text) => text.into(),
                            Err(()) => {
                                let plain = first_binary
                                    .then(|| String::from_utf8(bytes.to_vec()).ok())
                                    .flatten()
                                    .filter(|text| text.trim_start().starts_with('{'));
                                if let Some(plain) = plain {
                                    inflater = None;
                                    plain.into()
                                } else {
                                    return End::Lost;
                                }
                            }
                        }
                    }
                    None => match String::from_utf8(bytes.to_vec()) {
                        Ok(text) => text.into(),
                        Err(_) => continue,
                    },
                },
                Ok(Message::Ping(_)) => {
                    // The pong is queued by the read; push it now, since this socket rarely writes.
                    let _ = socket.flush();
                    continue;
                }
                Ok(Message::Close(_)) => return End::Lost,
                Ok(_) => continue,
                Err(SocketError::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    #[cfg(unix)]
                    if let Some(waker) = &self.waker {
                        let timeout = liveness.as_mut().map(|liveness| {
                            liveness.note_bytes(socket);
                            liveness.next_wait(Instant::now())
                        });
                        if waker
                            .wait_readable(&socket.get_ref().stream, timeout)
                            .is_err()
                        {
                            return End::Lost;
                        }
                    }
                    continue;
                }
                Err(_) => return End::Lost,
            };
            // Handed over at the top of the next pass, after the commands that came with it.
            self.ahead.bytes += text.len();
            self.ahead.frames.push_back(text);
        }
    }
}

/// Whether the socket to another computer still hears its daemon (see [`SILENT_AFTER`]).
struct Liveness {
    /// Bytes read when the link was last heard.
    heard_bytes: u64,
    heard_at: Instant,
    pinged_at: Instant,
}

impl Liveness {
    fn new(socket: &WebSocket<Counted>) -> Self {
        let now = Instant::now();
        Self {
            heard_bytes: socket.get_ref().read_bytes,
            heard_at: now,
            pinged_at: now,
        }
    }

    /// Pings when one is due; `Err` when the link has been silent too long or the ping failed.
    fn check(&mut self, socket: &mut WebSocket<Counted>) -> Result<(), ()> {
        let now = Instant::now();
        let read_bytes = socket.get_ref().read_bytes;
        if read_bytes != self.heard_bytes {
            self.heard_bytes = read_bytes;
            self.heard_at = now;
        } else if now.saturating_duration_since(self.heard_at) >= SILENT_AFTER {
            return Err(());
        }
        if now.saturating_duration_since(self.pinged_at) >= PING_EVERY {
            self.pinged_at = now;
            socket
                .send(Message::Ping(Default::default()))
                .map_err(|_| ())?;
        }
        Ok(())
    }

    #[cfg(unix)]
    fn note_bytes(&mut self, socket: &WebSocket<Counted>) {
        let read_bytes = socket.get_ref().read_bytes;
        if read_bytes != self.heard_bytes {
            self.heard_bytes = read_bytes;
            self.heard_at = Instant::now();
        }
    }

    #[cfg(unix)]
    fn next_wait(&self, now: Instant) -> Duration {
        let silence_due = self.heard_at + SILENT_AFTER;
        let ping_due = self.pinged_at + PING_EVERY;
        silence_due.min(ping_due).saturating_duration_since(now)
    }
}

/// The socket's stream, counting the bytes it reads: part of a large frame proves the link is
/// alive even though no whole message has arrived yet.
struct Counted {
    stream: TcpStream,
    read_bytes: u64,
}

impl Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.stream.read(buffer)?;
        self.read_bytes += read as u64;
        Ok(read)
    }
}

impl Write for Counted {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        #[cfg(unix)]
        {
            write_with_timeout(&self.stream, buffer, WRITE_TIMEOUT)
        }
        #[cfg(not(unix))]
        {
            self.stream.write(buffer)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn send(socket: &mut WebSocket<Counted>, text: String) -> Result<(), ()> {
    socket.send(Message::Text(text.into())).map_err(|_| ())
}

enum ConnectFailure {
    Starting,
    Other,
}

/// One socket's raw deflate decoder matching `server/src/server/link_compression.rs`'s
/// `FrameDeflater` (raw deflate stream sync-flushed after every frame).
struct FrameInflater {
    decompressor: Decompress,
}

impl FrameInflater {
    fn new() -> Self {
        Self {
            decompressor: Decompress::new(false),
        }
    }

    fn bytes_in(&self) -> u64 {
        self.decompressor.total_in()
    }

    fn inflate(&mut self, input: &[u8]) -> Result<String, ()> {
        let mut out = Vec::with_capacity(input.len().saturating_mul(4).max(1024));
        let mut consumed = 0usize;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let before_in = self.decompressor.total_in();
            let before_out = self.decompressor.total_out();
            let status = self
                .decompressor
                .decompress(&input[consumed..], &mut chunk, FlushDecompress::Sync)
                .map_err(|_| ())?;
            let read_in = (self.decompressor.total_in() - before_in) as usize;
            let wrote_out = (self.decompressor.total_out() - before_out) as usize;
            consumed += read_in;
            if wrote_out > 0 {
                if out.len().saturating_add(wrote_out) > MAX_MESSAGE_BYTES {
                    return Err(());
                }
                out.extend_from_slice(&chunk[..wrote_out]);
            }
            match status {
                Status::StreamEnd => break,
                Status::Ok | Status::BufError => {
                    if (consumed >= input.len() && wrote_out == 0)
                        || (read_in == 0 && wrote_out == 0)
                    {
                        break;
                    }
                }
            }
        }
        String::from_utf8(out).map_err(|_| ())
    }
}

/// Opens the chat-only event stream. The token travels in the `Authorization` header, never in the
/// URL. Only `http://` endpoints are served: every native endpoint is a loopback daemon or the
/// loopback end of a remote machine's SSH forward.
fn connect(
    endpoint: &Endpoint,
    handshake_timeout: Duration,
    use_nonblocking: bool,
    remote: bool,
    catalog_revision: Option<&str>,
) -> Result<WebSocket<Counted>, ConnectFailure> {
    // Only remote links ask for `encoding=deflate` and `toolOutputs=cut`; local loopback traffic
    // keeps full outputs so gxserver does not populate `session_chat_tool_outputs::KEPT` on local
    // desktop reads.
    let url = wire::events_url_with_options(&endpoint.base_url, remote, catalog_revision, remote)
        .ok_or(ConnectFailure::Other)?;
    let authority = endpoint
        .base_url
        .trim()
        .strip_prefix("http://")
        .ok_or(ConnectFailure::Other)?
        .trim_end_matches('/');
    let address = authority
        .to_socket_addrs()
        .map_err(|_| ConnectFailure::Other)?
        .next()
        .ok_or(ConnectFailure::Other)?;
    // The token goes only to a listener of this account (ghostex_paths::loopback_owner). The event
    // socket has no words of its own on screen, so the refusal is logged; the chat's next call
    // through the host shows it.
    if let Err(error) = ghostex_paths::loopback_owner::check_url(&url) {
        eprintln!("ghostex-gx-chat-socket: {error}");
        return Err(ConnectFailure::Other);
    }
    let stream = ghostex_paths::loopback_connect::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|_| ConnectFailure::Other)?;
    stream
        .set_nodelay(true)
        .map_err(|_| ConnectFailure::Other)?;
    stream
        .set_read_timeout(Some(handshake_timeout))
        .map_err(|_| ConnectFailure::Other)?;
    stream
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .map_err(|_| ConnectFailure::Other)?;
    let uri: Uri = url.parse().map_err(|_| ConnectFailure::Other)?;
    let request = ClientRequestBuilder::new(uri)
        .with_header("Authorization", format!("Bearer {}", endpoint.auth_token))
        .with_header(
            GXSERVER_PROTOCOL_VERSION_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        );
    let config = WebSocketConfig::default()
        .read_buffer_size(SOCKET_BUFFER_BYTES)
        .write_buffer_size(SOCKET_BUFFER_BYTES)
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let stream = Counted {
        stream,
        read_bytes: 0,
    };
    let (socket, _response) =
        client_with_config(request, stream, Some(config)).map_err(|error| match error {
            tungstenite::HandshakeError::Failure(SocketError::Http(response))
                if response.status().as_u16() == 503 =>
            {
                ConnectFailure::Starting
            }
            _ => ConnectFailure::Other,
        })?;
    if use_nonblocking {
        socket
            .get_ref()
            .stream
            .set_nonblocking(true)
            .map_err(|_| ConnectFailure::Other)?;
    } else {
        socket
            .get_ref()
            .stream
            .set_read_timeout(Some(READ_TIMEOUT))
            .map_err(|_| ConnectFailure::Other)?;
    }
    Ok(socket)
}

/// How long the handshake may wait for `machine_id`'s daemon.
fn handshake_timeout(machine_id: &str) -> Duration {
    if machine_id == LOCAL_MACHINE_ID {
        HANDSHAKE_TIMEOUT
    } else {
        REMOTE_HANDSHAKE_TIMEOUT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_remote_handshake_gets_the_slow_link_patience() {
        assert_eq!(handshake_timeout("local"), HANDSHAKE_TIMEOUT);
        assert_eq!(handshake_timeout("remote-ab12"), REMOTE_HANDSHAKE_TIMEOUT);
    }
}
