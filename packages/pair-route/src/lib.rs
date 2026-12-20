//! One approved pair. The backup copies a TLS stream to a fixed endpoint. It
//! has neither endpoint's private key and cannot name an HTTP method or URL.
use anyhow::{bail, ensure, Context, Result};
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    server::WebPkiClientVerifier,
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

const DNS: &str = "pair.ghostex.invalid";
const LIMIT: usize = 16 * 1024 * 1024;
const HELLO: &[u8; 6] = b"GXPR1\0";
const TIMEOUT: Duration = Duration::from_secs(65);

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
        let cert = rcgen::generate_simple_self_signed(vec![DNS.to_owned()])?;
        Ok(Self {
            public: End {
                server_id,
                name,
                address,
                certificate: cert.cert.der().to_vec(),
            },
            key: cert.signing_key.serialize_der(),
        })
    }
    fn certs(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.public.certificate.clone())]
    }
    fn key(&self) -> rustls::pki_types::PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key.clone()).into()
    }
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
    Backup,
}

#[derive(Debug)]
pub struct AccessOff;
impl std::fmt::Display for AccessOff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Agent access is off on the other computer.")
    }
}
impl std::error::Error for AccessOff {}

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

fn connect(addr: SocketAddr, pair: &Pair, from: usize, hop: u8) -> Result<TcpStream> {
    let mut socket = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.set_nodelay(true)?;
    socket.write_all(HELLO)?;
    socket.write_all(&pair.id)?;
    socket.write_all(&[from as u8, hop])?;
    Ok(socket)
}

/// Only a transport failure before sending any request can select the backup.
/// Never replay a start or message if the answer gets lost.
pub fn exchange(
    pair: &Pair,
    me: &Identity,
    message: &[u8],
    backup: bool,
) -> Result<(Route, Vec<u8>)> {
    let from = pair.side(me)?;
    let peer = &pair.ends[1 - from];
    let cfg =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots(peer)?)
            .with_client_auth_cert(me.certs(), me.key())?;
    let (route, socket) = match connect(peer.address, pair, from, 0) {
        Ok(s) => (Route::Direct, s),
        Err(error) if !backup => return Err(error),
        Err(_) => (
            Route::Backup,
            connect(pair.hub, pair, from, 1)
                .context("Neither the direct link nor its backup answered.")?,
        ),
    };
    let mut tls = StreamOwned::new(
        ClientConnection::new(Arc::new(cfg), DNS.try_into()?)?,
        socket,
    );
    // Server authenticates the client and checks current approval before it sends ready.
    let mut ready = [0; 1];
    tls.read_exact(&mut ready)?;
    pin(tls.conn.peer_certificates(), peer)?;
    if ready != [1] {
        return Err(AccessOff.into());
    }
    tls.sock.set_read_timeout(Some(TIMEOUT))?;
    frame(&mut tls, message)?;
    Ok((route, read_frame(&mut tls)?))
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
}

fn serve(mut socket: TcpStream, source: IpAddr, handler: &dyn Handler) -> Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut header = [0; 40];
    socket.read_exact(&mut header)?;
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
    match permit {
        Permit::Hub => {
            ensure!(
                header[39] == 1 && peer.address.ip() == source,
                "Invalid backup source"
            );
            let mut target = connect(pair.ends[1 - from].address, &pair, from, 2)?;
            target.set_read_timeout(Some(TIMEOUT))?;
            socket.set_read_timeout(Some(TIMEOUT))?;
            let mut rx = socket.try_clone()?;
            let mut tx = target.try_clone()?;
            // Neither side can ask the relay to dial another port. Only copy a bounded stream.
            let max = (LIMIT + 256 * 1024) as u64;
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    let _ = std::io::copy(&mut (&mut rx).take(max), &mut tx);
                    let _ = tx.shutdown(Shutdown::Write);
                });
                let _ = std::io::copy(&mut (&mut target).take(max), &mut socket);
                let _ = socket.shutdown(Shutdown::Both);
            });
        }
        Permit::Endpoint {
            me,
            enabled,
            backup,
        } => {
            let direct = header[39] == 0 && source == peer.address.ip();
            let forwarded = header[39] == 2 && backup && source == pair.hub.ip();
            ensure!(
                pair.side(&me)? != from && (direct || forwarded),
                "Invalid endpoint"
            );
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
                tls.conn.complete_io(&mut tls.sock)?;
            }
            pin(tls.conn.peer_certificates(), peer)?;
            tls.write_all(&[enabled as u8])?;
            tls.flush()?;
            if !enabled {
                return Ok(());
            }
            let request = read_frame(&mut tls)?;
            if !matches!(handler.lookup(&id),Some((ref current,Permit::Endpoint {enabled:true,backup,..})) if current==&pair && (direct || backup))
            {
                bail!("Pair disabled or removed");
            }
            frame(&mut tls, &handler.handle(&id, &peer.server_id, request)?)?;
        }
    }
    Ok(())
}

/// Run only on the local Tailscale address selected by gxserver.
pub fn listen(listener: TcpListener, handler: Arc<dyn Handler>) -> Result<()> {
    let active = Arc::new(AtomicUsize::new(0));
    for socket in listener.incoming() {
        let socket = socket?;
        let source = socket.peer_addr()?.ip();
        if active.load(Ordering::Relaxed) >= 24 {
            continue;
        }
        active.fetch_add(1, Ordering::Relaxed);
        let (count, handler) = (active.clone(), handler.clone());
        std::thread::Builder::new()
            .name("gx-pair".into())
            .spawn(move || {
                let _ = serve(socket, source, &*handler);
                count.fetch_sub(1, Ordering::Relaxed);
            })?;
    }
    Ok(())
}
