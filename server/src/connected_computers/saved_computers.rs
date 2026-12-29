//! Which computer an entry in Saved computers is, when no server id is recorded for it: told from
//! what is saved about it and about the others, without a connection or a name lookup.
use crate::remote_access::server_links::LinksFile;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ghostex_pair_route::End;
use serde_json::Value;
use std::{collections::BTreeSet, net::IpAddr};

/// A computer agents ask about, with what its pair or its place among the user's computers says.
pub(super) struct Peer<'a> {
    pub(super) end: &'a End,
    /// More addresses it is known by: its Tailscale address now, its Easy Connect doors.
    pub(super) also_at: Vec<String>,
}

impl<'a> From<&'a End> for Peer<'a> {
    fn from(end: &'a End) -> Self {
        Self {
            end,
            also_at: vec![],
        }
    }
}

/// What tells one computer from another. Two that share any of it are taken for the same one.
#[derive(Default)]
pub(super) struct Marks {
    names: BTreeSet<String>,
    hosts: BTreeSet<String>,
    keys: BTreeSet<Vec<u8>>,
}

impl Marks {
    /// Of one entry in Saved computers. `ssh_config` says what a short name in `sshHost` stands for.
    pub(super) fn of_entry(entry: &Value, ssh_config: &str) -> Self {
        let text = |key: &str| entry[key].as_str().unwrap_or_default().trim();
        let mut marks = Self::default();
        marks.name(text("name"));
        marks.easy(text("easyConnectAddress"));
        let host = clean_host(text("sshHost"));
        // Another system on the same computer: a WSL distribution, or a port of this computer's
        // own that leads elsewhere. The host alone doesn't say which one it is.
        let distribution = text("wslDistribution").to_lowercase();
        let port = entry["sshPort"].as_u64().unwrap_or(22);
        for host in [ssh_config_host(ssh_config, &host), Some(host.clone())]
            .into_iter()
            .flatten()
        {
            if !distribution.is_empty() {
                marks.hosts.insert(format!("{host} wsl {distribution}"));
            } else if is_loopback(&host) {
                marks.hosts.insert(format!("{host} port {port}"));
            } else {
                marks.host(&host);
            }
        }
        marks
    }

    /// Of `peer`: its record, its server links here and the entries already known to be it.
    pub(super) fn of_peer<'v>(
        peer: &Peer,
        links: &LinksFile,
        entries: impl Iterator<Item = &'v Value>,
        ssh_config: &str,
    ) -> Self {
        let mut marks = Self::default();
        marks.name(&peer.end.name);
        marks.host(&peer.end.address.ip().to_string());
        for address in &peer.also_at {
            match address.parse::<IpAddr>() {
                Ok(ip) => marks.host(&ip.to_string()),
                Err(_) => marks.easy(address),
            }
        }
        let server_id = peer.end.server_id.as_str();
        let outgoing = links.outgoing.iter();
        for link in outgoing.filter(|link| link.server_id.as_deref() == Some(server_id)) {
            marks.name(&link.name);
            marks.easy(&link.address);
        }
        for entry in entries {
            let other = Self::of_entry(entry, ssh_config);
            marks.names.extend(other.names);
            marks.hosts.extend(other.hosts);
            marks.keys.extend(other.keys);
        }
        marks
    }

    pub(super) fn share(&self, other: &Self) -> bool {
        !self.names.is_disjoint(&other.names)
            || !self.hosts.is_disjoint(&other.hosts)
            || !self.keys.is_disjoint(&other.keys)
    }

    /// Written alike whatever its case, spaces and dashes: "M7 Desktop" is `m7-desktop`.
    fn name(&mut self, name: &str) {
        let name: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
        if !name.is_empty() {
            self.names.insert(name.to_lowercase());
        }
    }

    fn host(&mut self, host: &str) {
        if host.is_empty() {
            return;
        }
        if host.parse::<IpAddr>().is_err() {
            // `m7-desktop.local` and `m7-desktop.tail1234.ts.net` carry the computer's own name.
            self.name(host.split('.').next().unwrap_or_default());
        }
        self.hosts.insert(host.to_owned());
    }

    fn easy(&mut self, address: &str) {
        let address = address.trim();
        if !address.is_empty() {
            self.keys.insert(easy_connect_key(address));
        }
    }
}

/// The host of an SSH target: without a user, brackets or the dot that ends a full name.
fn clean_host(target: &str) -> String {
    let host = target.rsplit('@').next().unwrap_or_default();
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = host.trim_end_matches('.').to_lowercase();
    host.parse::<IpAddr>()
        .map(|ip| ip.to_canonical().to_string())
        .unwrap_or(host)
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The key an Easy Connect address names: the same one in every address of a computer, whichever
/// relay the rest names. The address itself when it isn't written the way tailcat does.
fn easy_connect_key(address: &str) -> Vec<u8> {
    const KEY: std::ops::Range<usize> = 5..37;
    address
        .strip_prefix("tc")
        .and_then(|rest| URL_SAFE_NO_PAD.decode(rest.trim_end_matches('=')).ok())
        .and_then(|bytes| Some(bytes.get(KEY)?.to_vec()))
        .unwrap_or_else(|| address.as_bytes().to_vec())
}

/// The `HostName` the user's SSH config gives `host`, when a `Host` line names it exactly.
fn ssh_config_host(config: &str, host: &str) -> Option<String> {
    let mut applies = false;
    for line in config.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        let value = value.trim_matches(|c: char| c.is_whitespace() || matches!(c, '=' | '"'));
        match key.to_ascii_lowercase().as_str() {
            "host" => {
                applies = value
                    .split_whitespace()
                    .any(|name| name.eq_ignore_ascii_case(host));
            }
            "match" => applies = false,
            "hostname" if applies => return Some(clean_host(value)),
            _ => {}
        }
    }
    None
}

/// The user's SSH config, or nothing when there is none to read.
pub(super) fn ssh_config() -> String {
    std::fs::read_to_string(crate::resume_lookup::home_dir().join(".ssh/config"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_name_in_ssh_config_is_the_address_it_stands_for() {
        let config = "Host other\n  HostName 10.0.0.1\nHost vm desk\n  User me\n  HostName=100.70.0.2\nHost *\n  HostName 10.0.0.9\n";
        assert_eq!(
            ssh_config_host(config, "desk").as_deref(),
            Some("100.70.0.2")
        );
        assert_eq!(ssh_config_host(config, "nobody"), None);
    }
}
