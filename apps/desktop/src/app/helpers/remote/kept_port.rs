//! Keeps the local address of a tunnel that was replaced leading to the computer.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! A silent tunnel is replaced by one that was opened beside it, which can't listen on the same
//! port, while pages of the other computer keep posting to the address they were loaded from
//! (CDXC:RemoteMachines 2026-11-14 in tunnel_and_auth.rs). So the old port leads on to the new one.
//! It listens on 127.0.0.1 only, as the tunnel did, and passes everything on as it is.

use std::{
    net::{Ipv4Addr, TcpListener},
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::{net::TcpStream, sync::Notify};

/// The replaced tunnel's ssh has just been ended, and lets go of its port in a moment.
const FREE_WITHIN: Duration = Duration::from_secs(3);
const CONNECTIONS_AT_ONCE: usize = 64;

/// Ends, with everything that goes through it, when it is dropped.
pub(crate) struct GpuiRemoteKeptPort {
    ended: Arc<Notify>,
}

impl GpuiRemoteKeptPort {
    pub(crate) fn lead(from: u16, to: u16) -> Self {
        let ended = Arc::new(Notify::new());
        let end = ended.clone();
        let _ = std::thread::Builder::new()
            .name("ghostex-remote-kept-port".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async move {
                    tokio::select! {
                        () = end.notified() => {}
                        () = serve(from, to) => {}
                    }
                });
            });
        Self { ended }
    }
}

impl Drop for GpuiRemoteKeptPort {
    fn drop(&mut self) {
        self.ended.notify_one();
    }
}

async fn serve(from: u16, to: u16) {
    let started = Instant::now();
    let listener = loop {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, from))
            .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
            .and_then(tokio::net::TcpListener::from_std);
        match listener {
            Ok(listener) => break listener,
            Err(_) if started.elapsed() < FREE_WITHIN => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(_) => return,
        }
    };
    let mut going = tokio::task::JoinSet::new();
    loop {
        let Ok((mut here, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        while going.try_join_next().is_some() {}
        if going.len() >= CONNECTIONS_AT_ONCE {
            continue;
        }
        going.spawn(async move {
            // What comes through carries a token, which goes only to a listener of this account
            // (ghostex_paths::loopback_owner).
            if ghostex_paths::loopback_owner::check_host_port("127.0.0.1", to).is_err() {
                return;
            }
            if let Ok(mut there) = TcpStream::connect((Ipv4Addr::LOCALHOST, to)).await {
                let _ = tokio::io::copy_bidirectional(&mut here, &mut there).await;
            }
        });
    }
}
