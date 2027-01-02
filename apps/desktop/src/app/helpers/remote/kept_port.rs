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

use tokio::{net::TcpStream, sync::Notify, task::JoinSet};

use crate::app::helpers::remote::tunnel_and_auth::gpui_try_reserve_remote_tunnel_port;

/// The replaced tunnel's ssh has just been ended, and lets go of its port in a moment.
const FREE_WITHIN: Duration = Duration::from_secs(3);
/// How often a port is asked for that something else has by then.
const ASKED_FOR_EVERY: Duration = Duration::from_secs(1);
const CONNECTIONS_AT_ONCE: usize = 64;

/// The ports of a computer's earlier tunnels, which lead to the one it has now. They end, with
/// everything that goes through them, when this is dropped.
pub(crate) struct GpuiRemoteKeptPorts {
    ended: Arc<Notify>,
}

impl GpuiRemoteKeptPorts {
    /// `None` when there was no earlier tunnel.
    pub(crate) fn lead(from: Vec<u16>, to: u16) -> Option<Self> {
        if from.is_empty() {
            return None;
        }
        let ended = Arc::new(Notify::new());
        let end = ended.clone();
        let _ = std::thread::Builder::new()
            .name("ghostex-remote-kept-ports".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                runtime.block_on(async move {
                    let mut ports = JoinSet::new();
                    for port in from {
                        ports.spawn(serve(port, to));
                    }
                    tokio::select! {
                        () = end.notified() => {}
                        () = async { while ports.join_next().await.is_some() {} } => {}
                    }
                });
            });
        Some(Self { ended })
    }
}

impl Drop for GpuiRemoteKeptPorts {
    fn drop(&mut self) {
        self.ended.notify_one();
    }
}

async fn serve(from: u16, to: u16) {
    let started = Instant::now();
    let (listener, _reserved) = loop {
        // A port that another window's tunnel has, or is about to open, is left to that one.
        let reserved = gpui_try_reserve_remote_tunnel_port(from);
        let listener = reserved.and_then(|reserved| {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, from)).ok()?;
            listener.set_nonblocking(true).ok()?;
            let listener = tokio::net::TcpListener::from_std(listener).ok()?;
            Some((listener, reserved))
        });
        match listener {
            Some(listener) => break listener,
            None if started.elapsed() < FREE_WITHIN => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // Another window's port of the same computer may have it, which lets go of it when
            // that window is closed.
            None => tokio::time::sleep(ASKED_FOR_EVERY).await,
        }
    };
    let mut going = JoinSet::new();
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

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};

    use super::*;

    fn free_port() -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port");
        listener.local_addr().expect("its address").port()
    }

    /// What `port` says to "hi", asked until it says something or two seconds are over.
    fn says(port: u16) -> Option<String> {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if let Ok(mut stream) = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)) {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                let mut answer = String::new();
                if stream.write_all(b"hi").is_ok()
                    && stream.shutdown(std::net::Shutdown::Write).is_ok()
                    && stream.read_to_string(&mut answer).is_ok()
                    && !answer.is_empty()
                {
                    return Some(answer);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    fn answers(name: &'static str) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port");
        let port = listener.local_addr().expect("its address").port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut said = String::new();
                let _ = stream.read_to_string(&mut said);
                let _ = stream.write_all(format!("{name} {said}").as_bytes());
            }
        });
        port
    }

    #[test]
    fn earlier_ports_lead_to_the_tunnel_there_is_now() {
        let (tunnel, another_windows) = (answers("tunnel"), answers("another window"));
        let earlier = [free_port(), free_port(), free_port()];
        // One that another window's tunnel is about to open.
        let about_to_open = free_port();
        let reserved = gpui_try_reserve_remote_tunnel_port(about_to_open).expect("a free port");
        let mut from = earlier.to_vec();
        from.extend([another_windows, about_to_open]);
        let kept = GpuiRemoteKeptPorts::lead(from, tunnel).expect("there are earlier ones");
        for port in earlier {
            assert_eq!(says(port).as_deref(), Some("tunnel hi"));
        }
        assert_eq!(says(another_windows).as_deref(), Some("another window hi"));
        assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, about_to_open)).is_ok());
        // One that comes free later leads to the tunnel then.
        std::thread::sleep(FREE_WITHIN);
        drop(reserved);
        assert_eq!(says(about_to_open).as_deref(), Some("tunnel hi"));
        drop(kept);
        let started = Instant::now();
        while TcpListener::bind((Ipv4Addr::LOCALHOST, earlier[0])).is_err() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "its port stays taken"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(GpuiRemoteKeptPorts::lead(Vec::new(), tunnel).is_none());
    }
}
