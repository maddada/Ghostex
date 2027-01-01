//! Asks whether a computer that is being waited for is there again, without signing in to it.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! A computer that was off was looked for with a whole ssh every 15 s and later every minute or
//! five, so it was found that much later than it came back, and two computers that were off for a
//! week cost over 10,000 failed logins. One packet says the same: nobody there answers it. Only a
//! server that greets as SSH counts, because an Easy Connect helper on this computer accepts
//! whether or not the other one is there. The greeting is followed by a real sign-in at once, so a
//! computer that is there is knocked on once and not again and again.
//! SEE-ALSO: apps/desktop/src/app/remote_conn/reconnect_schedule.rs (when), reconnect_ladder.rs.

use std::{
    io::Read as _,
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

use crate::app::helpers::remote::easy_connect_forward::*;
use crate::app::helpers::remote::types::*;

/// Short, because the system sends a first packet that got lost again only after 1, 3 and 7 seconds:
/// asking anew finds a computer that is back sooner than waiting on. Long enough for that first
/// one and for a slow link.
const OPENS_WITHIN: Duration = Duration::from_secs(2);
/// Longer, because an Easy Connect helper opens at once and only then reaches the other computer.
const GREETS_WITHIN: Duration = Duration::from_secs(3);

/// Where to knock for a computer; `None` when only ssh itself knows the way (a connection of the
/// user's own) or its Easy Connect helper isn't running.
pub(crate) fn gpui_remote_door(config: &GpuiRemoteMachineConfig) -> Option<(String, u16)> {
    if config.reuse_ssh_connection {
        return None;
    }
    if config.uses_easy_connect() {
        return gpui_easy_connect_forward_port(&config.remote_machine_id)
            .map(|port| ("127.0.0.1".to_string(), port));
    }
    let host = config.ssh_host.trim();
    (!host.is_empty()).then(|| (host.to_string(), config.ssh_port.unwrap_or(22)))
}

/// Whether an SSH server greets there. Blocks for a few seconds at most. A name that only the
/// user's ssh config knows is simply never answered.
pub(crate) fn gpui_remote_knock((host, port): &(String, u16)) -> bool {
    let Ok(addresses) = (host.as_str(), *port).to_socket_addrs() else {
        return false;
    };
    addresses.take(3).any(|address| {
        let Ok(mut door) = TcpStream::connect_timeout(&address, OPENS_WITHIN) else {
            return false;
        };
        let mut greeting = [0; 4];
        door.set_read_timeout(Some(GREETS_WITHIN)).is_ok()
            && door.read_exact(&mut greeting).is_ok()
            && &greeting == b"SSH-"
    })
}
