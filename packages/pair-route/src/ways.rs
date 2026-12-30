//! How a computer gets to another one: its Tailscale address, then its Easy Connect door, then
//! the main computer, which has the same two ways to it. Whatever the way, the two ends check each
//! other's certificate over it before anything is said.
use super::*;
use std::sync::mpsc::{channel, Receiver, RecvError};

/// Whom a way leads to: the other computer itself, or the main one that passes bytes on to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    Peer,
    Hub,
}

/// The ways one computer has to another besides the addresses in their [`Pair`].
pub trait Ways {
    /// Where it is on Tailscale. `None` when it has no Tailscale.
    fn tailscale(&self, _to: To, recorded: SocketAddr) -> Option<SocketAddr> {
        Some(recorded)
    }
    /// A connection to its Easy Connect door, and how long its first answer may take. It opens
    /// before anybody was reached, so only that answer says whether the way works.
    fn door(&self, _to: To) -> Option<(TcpStream, Duration)> {
        None
    }
    /// Its door worked a moment ago and Tailscale didn't.
    fn door_first(&self, _to: To) -> bool {
        false
    }
    /// How long Tailscale is tried alone before the door is tried beside it.
    fn head_start(&self) -> Duration {
        CONNECT
    }
    /// Whether that connection got its answer. Returns whether [`Self::door`] has another one to
    /// try right away.
    fn door_answered(&self, _to: To, _answered: bool) -> bool {
        false
    }
    /// The way that got an answer in the end.
    fn went(&self, _route: Route) {}
    /// How long the main computer may take to get through to the other one.
    fn hub_patience(&self) -> Duration {
        HANDSHAKE
    }
}

/// Only the addresses in the pair.
pub struct Recorded;
impl Ways for Recorded {}

const HANDSHAKE: Duration = Duration::from_secs(5);

fn nobody() -> anyhow::Error {
    std::io::Error::from(ErrorKind::NotConnected).into()
}

fn both(ways: &dyn Ways, to: To) -> [bool; 2] {
    let first = ways.door_first(to);
    [first, !first]
}

pub(super) type Tls = StreamOwned<ClientConnection, TcpStream>;

/// Connects on a thread of its own. A connection nobody waits for any more is closed.
fn connect_aside(address: SocketAddr) -> Receiver<std::io::Result<TcpStream>> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("pair-route-connect".into())
        .spawn(move || {
            let _ = tx.send(TcpStream::connect_timeout(&address, CONNECT));
        });
    rx
}

/// Opens the first way that works. Nothing but the greeting and the TLS handshake is sent, so
/// trying the next one, or two at once, repeats nothing.
///
/// CDXC:RemotePairing 2026-12-30 WHY:
/// A Tailscale that lost its way drops the packets without a word, so the first call to a computer
/// waited out the whole three seconds before its door was tried. Now the door is tried beside it
/// after a head start. The main computer still waits for both to fail: it is the backup of a
/// connection that never opened (ai/computer-mesh.md).
pub(super) fn open_tls(
    pair: &Pair,
    me: &Identity,
    backup: bool,
    ways: &dyn Ways,
) -> Result<(Route, Tls)> {
    let from = pair.side(me)?;
    let peer = &pair.ends[1 - from];
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots(peer)?)
            .with_client_auth_cert(me.certs(), me.key())?;
    let config = Arc::new(config);
    let targets = [
        (To::Peer, peer.address, HOP_DIRECT),
        (To::Hub, pair.hub, HOP_TO_HUB),
    ];
    let mut failed: Option<anyhow::Error> = None;
    for (to, address, hop) in targets.into_iter().take(1 + usize::from(backup)) {
        let route = |through_door| match (to, through_door) {
            (To::Hub, _) => Route::Backup,
            (To::Peer, true) => Route::Easy,
            (To::Peer, false) => Route::Direct,
        };
        let hub_patience = || match to {
            To::Hub => ways.hub_patience(),
            To::Peer => HANDSHAKE,
        };
        // Somebody is there once it connects, so what goes wrong after that is the answer.
        let by_tailscale = |connected: Result<std::io::Result<TcpStream>, RecvError>| {
            let mut socket = connected.map_err(|_| nobody())??;
            greet(&mut socket, pair, from, hop)?;
            anyhow::Ok(handshake(
                &config,
                socket,
                peer,
                route(false),
                hub_patience(),
            ))
        };
        let mut connecting = None;
        for through_door in both(ways, to) {
            if !through_door {
                let Some(address) = ways.tailscale(to, address) else {
                    continue;
                };
                let coming = connect_aside(address);
                match coming.recv_timeout(ways.head_start()) {
                    Ok(connected) => match by_tailscale(Ok(connected)) {
                        Ok(opened) => return opened.map(|tls| (route(false), tls)),
                        Err(error) => failed = failed.or(Some(error)),
                    },
                    // Also when it couldn't even be tried, which waiting for it then says.
                    Err(_) => connecting = Some(coming),
                }
                continue;
            }
            // A door has two addresses at most.
            for _ in 0..2 {
                let Some((mut socket, patience)) = ways.door(to) else {
                    break;
                };
                let opened = greet(&mut socket, pair, from, hop).and_then(|()| {
                    handshake(
                        &config,
                        socket,
                        peer,
                        route(true),
                        patience.max(hub_patience()),
                    )
                });
                let another = ways.door_answered(to, opened.is_ok());
                if let Ok(tls) = opened {
                    return Ok((route(true), tls));
                }
                if !another {
                    break;
                }
            }
        }
        if let Some(coming) = connecting {
            match by_tailscale(coming.recv()) {
                Ok(opened) => return opened.map(|tls| (route(false), tls)),
                Err(error) => failed = failed.or(Some(error)),
            }
        }
    }
    let failed = failed.unwrap_or_else(nobody);
    Err(if backup {
        failed.context("Neither the direct link nor its backup answered.")
    } else {
        failed
    })
}

fn handshake(
    config: &Arc<ClientConfig>,
    socket: TcpStream,
    peer: &End,
    route: Route,
    patience: Duration,
) -> Result<Tls> {
    let mut tls = StreamOwned::new(
        ClientConnection::new(config.clone(), DNS.try_into()?)?,
        socket,
    );
    let started = Instant::now();
    let deadline = started + patience;
    while tls.conn.is_handshaking() {
        if let Err(e) = tls.conn.complete_io(&mut Handshake {
            socket: &mut tls.sock,
            deadline,
        }) {
            // The other side hangs up once its own deadline passes; a refusal comes at once.
            // Through the hub, both can also mean that the computer behind it is off.
            let late = timed_out(&e) || hung_up(&e) && started.elapsed() >= PREAUTH_DEADLINE;
            let error = anyhow::Error::from(e);
            return Err(if late && route == Route::Direct {
                error.context(NoAnswer::Busy)
            } else {
                error
            });
        }
    }
    tls.sock.set_read_timeout(Some(Duration::from_secs(5)))?;
    tls.sock.set_write_timeout(Some(Duration::from_secs(5)))?;
    pin(tls.conn.peer_certificates(), peer)?;
    Ok(tls)
}

/// The main computer's way to the one it passes bytes on to, and whether it is that one's door.
pub(super) fn pass_on(pair: &Pair, from: usize, ways: &dyn Ways) -> Result<(bool, TcpStream)> {
    let mut failed = None;
    for through_door in both(ways, To::Peer) {
        let opened = if through_door {
            ways.door(To::Peer).map(|(mut socket, _)| {
                greet(&mut socket, pair, from, HOP_FROM_HUB).map(|()| socket)
            })
        } else {
            ways.tailscale(To::Peer, pair.ends[1 - from].address)
                .map(|address| connect(address, pair, from, HOP_FROM_HUB))
        };
        match opened {
            Some(Ok(socket)) => return Ok((through_door, socket)),
            Some(Err(error)) => failed = failed.or(Some(error)),
            None => {}
        }
    }
    Err(failed.unwrap_or_else(nobody))
}
