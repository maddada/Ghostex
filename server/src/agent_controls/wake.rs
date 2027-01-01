//! Waking a computer that sleeps: this gxserver remembers the network card addresses its connected
//! computers report with their readings, and sends the standard wake packet to them. The other
//! computer must allow waking over the network and be on the same local network.

use std::net::{Ipv4Addr, UdpSocket};

use rusqlite::params;
use serde_json::Value;

use super::Result;
use crate::domain::{sql_error, DomainStateError};
use crate::server::AppState;
use crate::storage::open_gxserver_database;

/// "aa:bb:cc:dd:ee:ff" or with dashes, never all zeros or a group address.
fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let parts: Vec<u8> = text
        .trim()
        .split([':', '-'])
        .map(|part| u8::from_str_radix(part, 16).ok())
        .collect::<Option<_>>()?;
    let mac: [u8; 6] = parts.try_into().ok()?;
    (mac != [0; 6] && mac[0] & 1 == 0).then_some(mac)
}

/// This computer's own network cards, read once.
pub(crate) fn own_addresses() -> &'static [String] {
    static OWN: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    OWN.get_or_init(|| {
        let mut found: Vec<String> = card_addresses()
            .into_iter()
            .filter(|text| parse_mac(text).is_some())
            .map(|text| text.trim().replace('-', ":").to_lowercase())
            .collect();
        found.sort();
        found.dedup();
        found
    })
}

/// Real cards only: a virtual one has no `device` link.
#[cfg(target_os = "linux")]
fn card_addresses() -> Vec<String> {
    let Ok(cards) = std::fs::read_dir("/sys/class/net") else {
        return Vec::new();
    };
    cards
        .flatten()
        .filter(|card| card.path().join("device").exists())
        .filter_map(|card| std::fs::read_to_string(card.path().join("address")).ok())
        .collect()
}

#[cfg(target_os = "macos")]
fn card_addresses() -> Vec<String> {
    let Ok(output) = std::process::Command::new("/usr/sbin/networksetup")
        .arg("-listallhardwareports")
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("Ethernet Address:"))
        .map(str::to_string)
        .collect()
}

#[cfg(windows)]
fn card_addresses() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("getmac");
    // CREATE_NO_WINDOW
    command
        .args(["/fo", "csv", "/nh"])
        .creation_flags(0x0800_0000);
    let Ok(output) = command.output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split(',').next())
        .map(|text| text.trim_matches('"').to_string())
        .collect()
}

/// Keeps what a connected computer said its cards are, for when it sleeps.
pub(crate) fn remember(state: &AppState, server_id: &str, name: &str, reading: &Value) {
    crate::achievements::note(state, "two-places-at-once");
    let cards: Vec<&str> = reading["wakeAddresses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|text| parse_mac(text).is_some())
        .take(8)
        .collect();
    if cards.is_empty() || name.trim().is_empty() {
        return;
    }
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let _ = db.execute(
        "INSERT INTO known_computers (serverId, name, wakeAddresses, updatedAtMs) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(serverId) DO UPDATE SET name = excluded.name, wakeAddresses = excluded.wakeAddresses, updatedAtMs = excluded.updatedAtMs
         WHERE name <> excluded.name OR wakeAddresses <> excluded.wakeAddresses",
        params![server_id, name, cards.join(","), super::changes::now_ms()],
    );
}

#[derive(Clone, Debug)]
pub(super) struct Sleeper {
    pub(super) server_id: String,
    pub(super) name: String,
    cards: Vec<[u8; 6]>,
}

/// The remembered computer called `wanted` (its name or server id).
pub(super) fn find(state: &AppState, wanted: &str) -> Result<Option<Sleeper>> {
    let db = open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::bad_request(error.to_string()))?;
    let mut statement = db
        .prepare(
            "SELECT serverId, name, wakeAddresses FROM known_computers WHERE serverId = ?1 COLLATE NOCASE OR name = ?1 COLLATE NOCASE LIMIT 2",
        )
        .map_err(sql_error)?;
    let mut found = statement
        .query_map([wanted.trim()], |row| {
            Ok(Sleeper {
                server_id: row.get(0)?,
                name: row.get(1)?,
                cards: row
                    .get::<_, String>(2)?
                    .split(',')
                    .filter_map(parse_mac)
                    .collect(),
            })
        })
        .map_err(sql_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sql_error)?;
    if let [one, other] = found.as_slice() {
        return Err(DomainStateError::bad_request(format!(
            "Several computers are called \"{}\". Use an id: {} or {}.",
            wanted.trim(),
            one.server_id,
            other.server_id
        )));
    }
    Ok(found.pop())
}

/// Six 0xff bytes, then the card's address sixteen times.
fn packet(card: &[u8; 6]) -> Vec<u8> {
    let mut packet = vec![0xff; 6];
    for _ in 0..16 {
        packet.extend_from_slice(card);
    }
    packet
}

pub(super) fn send(sleeper: &Sleeper) -> Result<()> {
    let failed = |error: std::io::Error| {
        DomainStateError::bad_request(format!(
            "The wake-up for {} could not be sent: {error}",
            sleeper.name
        ))
    };
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(failed)?;
    socket.set_broadcast(true).map_err(failed)?;
    for card in &sleeper.cards {
        let packet = packet(card);
        for port in [9, 7] {
            socket
                .send_to(&packet, (Ipv4Addr::BROADCAST, port))
                .map_err(failed)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wake_packet_names_the_card_sixteen_times() {
        let card = parse_mac("A8-5E-45-01-02-03").unwrap();
        let packet = packet(&card);
        assert_eq!(packet.len(), 102);
        assert_eq!(&packet[..6], &[0xff; 6]);
        assert!(packet[6..].chunks(6).all(|part| part == card));
        assert!(parse_mac("00:00:00:00:00:00").is_none());
        assert!(parse_mac("ff:ff:ff:ff:ff:ff").is_none());
        assert!(parse_mac("N/A").is_none());
    }
}
