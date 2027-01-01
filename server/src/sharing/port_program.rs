//! What runs on a shared localhost port: the program the user shared, and whether it is still the
//! one there.
//!
//! CDXC:Sharing 2026-12-26 WHY:
//! A port link now outlives restarts, and after one another project's dev server may have taken the port: the old link would show it to strangers. So a link that came back serves its port only while the program there has the name and the folder it had when the user shared it; until then visitors get the "Back in a moment" page and Share Links says why. A link made in this run is not held to its program, as before: the user has just looked at what is on the port.
//!
//! CDXC:Sharing 2026-12-28 WHY:
//! Such a link closes too while a program that can never be shared has its port. Ghostex itself opens a port of this computer that leads to a dev server of another computer, for the default browser (`browser_tunnel/passed_on_port.rs`), at the same number when that is free. A link made here for port 3000 whose server had stopped would have shown the other computer's to strangers. Ghostex never takes a number that has a link in the first place (`outside_address.rs`): a look here may be `LOOK_FRESH` old.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::tcp_listeners::listener_discovery::{read_all_tcp_listeners, TcpListenerDetail};

use super::blocklist::check_port_allowed;

/// How long a look at the port counts, so a page's burst of requests takes one.
const LOOK_FRESH: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PortProgram {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
}

/// How exactly a listener's address takes a connection to `127.0.0.1`; the most exact one gets it.
fn takes_loopback(address: &str) -> Option<u8> {
    match address.split('%').next().unwrap_or(address) {
        "127.0.0.1" | "::ffff:127.0.0.1" => Some(0),
        "0.0.0.0" => Some(1),
        "*" | "::" => Some(2),
        _ => None,
    }
}

/// The programs a connection to `127.0.0.1:<port>` can reach.
fn programs_on(listeners: &[TcpListenerDetail], port: u16) -> Vec<PortProgram> {
    let ranked = || {
        listeners
            .iter()
            .filter(move |listener| listener.port == port)
            .filter_map(|listener| Some((takes_loopback(&listener.address)?, listener)))
    };
    let Some(best) = ranked().map(|(rank, _)| rank).min() else {
        return Vec::new();
    };
    ranked()
        .filter(|(rank, _)| *rank == best)
        .map(|(_, listener)| PortProgram {
            command: listener.command.clone(),
            folder: listener
                .pid
                .and_then(|pid| crate::zmx::process_context(i64::from(pid)))
                .map(|(folder, _)| folder.to_string_lossy().into_owned()),
        })
        .collect()
}

/// BLOCKING. The program on `port`, when the system says which one it is.
pub(super) fn program_on(listeners: &[TcpListenerDetail], port: u16) -> Option<PortProgram> {
    programs_on(listeners, port)
        .into_iter()
        .next()
        .filter(|program| program.command.is_some() || program.folder.is_some())
}

fn nothing_runs(port: u16) -> String {
    format!("Nothing is running on port {port} right now. The link works again once it is.")
}

/// Why nobody can open what is on `port`, for a link made in this run.
pub(super) async fn port_problem(port: u16) -> Option<String> {
    let connect = tokio::net::TcpStream::connect(("127.0.0.1", port));
    match tokio::time::timeout(CONNECT_TIMEOUT, connect).await {
        Ok(Ok(_)) => None,
        _ => Some(nothing_runs(port)),
    }
}

/// Keeps a link off a program that can never be shared, and one that came back on the program it
/// was made for.
pub(super) struct PortGuard {
    port: u16,
    gxserver_port: u16,
    came_back: bool,
    shared: Option<PortProgram>,
    last: Mutex<Option<(Instant, Option<String>)>>,
}

impl PortGuard {
    pub(super) fn new(port: u16, gxserver_port: u16, shared: Option<PortProgram>) -> Self {
        Self {
            port,
            gxserver_port,
            came_back: true,
            shared,
            last: Mutex::new(None),
        }
    }

    /// For a link made in this run.
    pub(super) fn of_new_link(port: u16, gxserver_port: u16) -> Self {
        Self {
            came_back: false,
            ..Self::new(port, gxserver_port, None)
        }
    }

    /// Why the link does not serve its port right now, in words for the user (never a visitor).
    pub(super) async fn problem(&self) -> Option<String> {
        let mut last = self.last.lock().await;
        if let Some((at, problem)) = last.as_ref() {
            if at.elapsed() < LOOK_FRESH {
                return problem.clone();
            }
        }
        let (port, gxserver_port, shared) = (self.port, self.gxserver_port, self.shared.clone());
        let came_back = self.came_back;
        let look = move || {
            let listeners = read_all_tcp_listeners().ok();
            look(
                listeners.as_deref(),
                port,
                gxserver_port,
                came_back,
                shared.as_ref(),
            )
        };
        let problem = tokio::task::spawn_blocking(look)
            .await
            .unwrap_or_else(|_| came_back.then(|| cannot_tell(port)));
        *last = Some((Instant::now(), problem.clone()));
        problem
    }
}

fn cannot_tell(port: u16) -> String {
    format!("Ghostex can't tell what is running on port {port}, so the link stays closed.")
}

/// `listeners` is `None` when the system doesn't say. A link made in this run then stays open.
fn look(
    listeners: Option<&[TcpListenerDetail]>,
    port: u16,
    gxserver_port: u16,
    came_back: bool,
    shared: Option<&PortProgram>,
) -> Option<String> {
    let Some(listeners) = listeners else {
        return came_back.then(|| cannot_tell(port));
    };
    let programs = programs_on(listeners, port);
    if programs.is_empty() {
        return came_back.then(|| nothing_runs(port));
    }
    for program in &programs {
        if check_port_allowed(
            port,
            gxserver_port,
            &Default::default(),
            program.command.as_deref(),
        )
        .is_err()
            || shared.is_some_and(|shared| shared != program)
        {
            return Some(format!(
                "Another program is using port {port} now, so the link stays closed. To share that one, stop this link and create a new one."
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_3000(command: &str) -> Vec<TcpListenerDetail> {
        vec![TcpListenerDetail {
            address: "127.0.0.1".into(),
            command: Some(command.into()),
            pid: None,
            port: 3000,
        }]
    }

    #[test]
    fn a_new_link_closes_when_ghostex_takes_its_port() {
        let new_link =
            |listeners: Option<&[TcpListenerDetail]>| look(listeners, 3000, 1, false, None);
        assert!(new_link(Some(&on_3000("node"))).is_none());
        assert!(new_link(Some(&on_3000("Ghostex"))).is_some());
        assert!(new_link(Some(&on_3000("ghostex-gpui.exe"))).is_some());
        assert!(new_link(Some(&[])).is_none());
        assert!(new_link(None).is_none());
    }

    #[test]
    fn a_link_that_came_back_stays_closed_when_the_system_does_not_say() {
        assert!(look(None, 3000, 1, true, None).is_some());
        assert!(look(Some(&[]), 3000, 1, true, None).is_some());
    }
}
