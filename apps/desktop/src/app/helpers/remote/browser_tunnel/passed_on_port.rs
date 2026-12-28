//! A port of this computer's own localhost that leads to the same port of another computer's, for
//! the default browser (`../outside_address.rs`).
//!
//! CDXC:Browser 2026-12-28 DECISION:
//! User, asked how a localhost page of another computer opens in the external browser: "Through Ghostex's connection, and the notice when nothing answers", and how long such a port may stay open: "While Ghostex is open and connected to that computer, so the tab keeps working". So the port belongs to the computer's Browser tunnel, stops with it, and comes back at the same number after a reconnect (`keep_passed_on_ports`).
//!
//! CDXC:Browser 2026-12-28 WHY:
//! It listens on loopback only, like most dev servers that run here, and what reaches those reaches it: every program and account of this computer, and a computer of the user's that is connected to this one. So one is opened only for a port the user asked to see outside, and kept only when a server answers there. A Share Link never shows what is behind it (CDXC:Sharing 2026-12-28 in server/src/sharing/port_program.rs). The other computer's gxserver still asks for its token behind such a port.

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener},
    time::Duration,
};

use anyhow::{Result, bail};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;

use super::tcp_proxy::{CONNECT_TIMEOUT, CONNECTION_LIMIT, REPLY_SUCCEEDED, connect_loopback};

/// How long a server of this computer may take to accept, when a port is tried for being free.
const ACCEPTS_WITHIN: Duration = Duration::from_millis(200);

pub(super) struct PassedOnPort {
    pub(super) port: u16,
    shutdown: watch::Sender<bool>,
}

impl PassedOnPort {
    /// Leads this computer's `here` to the other computer's `there`, through the SOCKS proxy on
    /// `proxy_port`. Blocks for a moment.
    pub(super) fn open(here: u16, there: u16, proxy_port: u16) -> io::Result<Self> {
        let listeners = listen(here)?;
        let port = listeners[0].local_addr()?.port();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (shutdown, canceled) = watch::channel(false);
        std::thread::Builder::new()
            .name("remote-passed-on-port".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let mut all = tokio::task::JoinSet::new();
                    for listener in listeners {
                        all.spawn(serve(listener, there, proxy_port, canceled.clone()));
                    }
                    while all.join_next().await.is_some() {}
                });
            })?;
        Ok(Self { port, shutdown })
    }
}

impl Drop for PassedOnPort {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
    }
}

/// Both loopback addresses at `port`, or at a free one for 0. A browser tries either for
/// `localhost`, so a port with a server of this computer on one of them is not free.
fn listen(port: u16) -> io::Result<Vec<TcpListener>> {
    // Binding alone does not tell: macOS and Windows let 127.0.0.1 be taken beside a server that
    // listens on every address, which would then lose its visitors to this one.
    if port != 0
        && (accepts(Ipv4Addr::LOCALHOST.into(), port) || accepts(Ipv6Addr::LOCALHOST.into(), port))
    {
        return Err(io::ErrorKind::AddrInUse.into());
    }
    let first = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let port = first.local_addr()?.port();
    let mut listeners = vec![first];
    match TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
        Ok(second) => listeners.push(second),
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => return Err(error),
        // A computer without IPv6.
        Err(_) => {}
    }
    for listener in &listeners {
        listener.set_nonblocking(true)?;
    }
    Ok(listeners)
}

fn accepts(address: IpAddr, port: u16) -> bool {
    ghostex_paths::loopback_connect::connect_timeout(&(address, port).into(), ACCEPTS_WITHIN)
        .is_ok()
}

async fn serve(
    listener: TcpListener,
    there: u16,
    proxy_port: u16,
    mut canceled: watch::Receiver<bool>,
) {
    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
        return;
    };
    // Dropped with this task, which ends every connection.
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _ = canceled.changed() => break,
            _ = connections.join_next(), if !connections.is_empty() => {},
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) if connections.len() < CONNECTION_LIMIT => {
                    connections.spawn(async move {
                        let _ = pass_on(stream, there, proxy_port).await;
                    });
                }
                Ok(_) => {}
                // One visitor that left early, or no file handles for a moment.
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
        }
    }
}

async fn pass_on(mut browser: TcpStream, there: u16, proxy_port: u16) -> Result<()> {
    browser.set_nodelay(true)?;
    let mut proxy = connect_there(there, proxy_port).await?;
    tokio::io::copy_bidirectional(&mut browser, &mut proxy).await?;
    Ok(())
}

/// `false` when the other computer says no server listens on `there`. A Windows one may take
/// seconds to say so. SSH says yes before it knows. Blocks.
pub(super) fn takes_connection(there: u16, proxy_port: u16) -> bool {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .is_ok_and(|runtime| runtime.block_on(connect_there(there, proxy_port)).is_ok())
}

async fn connect_there(there: u16, proxy_port: u16) -> Result<TcpStream> {
    let connect = async {
        let mut proxy = connect_loopback(proxy_port).await?;
        proxy.set_nodelay(true)?;
        proxy.write_all(&[5, 1, 0]).await?;
        let mut choice = [0; 2];
        proxy.read_exact(&mut choice).await?;
        // By name: the other computer tries both of its loopback addresses, as a browser there does.
        let mut request = vec![5, 1, 0, 3, 9];
        request.extend(b"localhost");
        request.extend(there.to_be_bytes());
        proxy.write_all(&request).await?;
        let mut answer = [0; 10];
        proxy.read_exact(&mut answer).await?;
        if answer[1] != REPLY_SUCCEEDED {
            bail!("Nothing answers there.");
        }
        Ok(proxy)
    };
    tokio::time::timeout(CONNECT_TIMEOUT, connect).await?
}
