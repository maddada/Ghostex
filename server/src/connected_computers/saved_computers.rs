//! Which computer an entry in Saved computers is, when no server id is recorded for it: told from
//! what is saved about it and about the others, without a connection or a name lookup.
use super::registry::is_server_id;
use crate::{remote_access::server_links::LinksFile, resume_lookup::expand_home};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ghostex_pair_route::End;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::ErrorKind,
    net::IpAddr,
    path::{Path, PathBuf},
};

/// A computer agents ask about, with every name and address its approved pair and its place among
/// the user's computers give it. Both kinds of link have to ask with the same ones, or one lets
/// through what the other refuses.
#[derive(Clone, Debug, Default)]
pub(super) struct Peer {
    pub(super) server_id: String,
    names: Vec<String>,
    addresses: Vec<IpAddr>,
}

/// What the user's computers say of each other, by server id.
pub(super) type Known = BTreeMap<String, Peer>;

impl Peer {
    pub(super) fn called(server_id: &str) -> Self {
        Self {
            server_id: server_id.to_owned(),
            ..Self::default()
        }
    }

    pub(super) fn new(end: &End) -> Self {
        let mut peer = Self::called(&end.server_id);
        peer.also(end);
        peer
    }

    /// The computer of an approved pair, with what `known` adds.
    pub(super) fn of(end: &End, known: &Known) -> Self {
        let mut peer = Self::new(end);
        if let Some(more) = known.get(&end.server_id) {
            peer.names.extend(more.names.iter().cloned());
            peer.addresses.extend(&more.addresses);
        }
        peer
    }

    pub(super) fn also(&mut self, end: &End) {
        self.names.push(end.name.clone());
        self.also_at(end.address.ip());
    }

    pub(super) fn also_at(&mut self, address: IpAddr) {
        self.addresses.push(address);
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
    /// Of one entry in Saved computers.
    pub(super) fn of_entry(entry: &Value, ssh_config: &SshConfig) -> Self {
        let text = |key: &str| entry[key].as_str().unwrap_or_default().trim();
        let mut marks = Self::default();
        marks.name(text("name"));
        marks.easy(text("easyConnectAddress"));
        let host = clean_host(text("sshHost"));
        if host.is_empty() {
            return marks;
        }
        // Another system on the same computer: a WSL distribution, or a port of this computer's
        // own that leads elsewhere. The host alone doesn't say which one it is.
        let distribution = text("wslDistribution").to_lowercase();
        let port = entry["sshPort"].as_u64().unwrap_or(22);
        for host in ssh_config.hosts(&host).into_iter().chain([host.clone()]) {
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

    /// Of `peer`: what it is known by, its server links here and the entries already known to be
    /// it. Only those two know its Easy Connect key: the door between the user's computers has a
    /// key of its own (tailcat/group.rs), which no saved entry holds.
    pub(super) fn of_peer<'v>(
        peer: &Peer,
        links: &LinksFile,
        entries: impl Iterator<Item = &'v Value>,
        ssh_config: &SshConfig,
    ) -> Self {
        let mut marks = Self::default();
        for name in &peer.names {
            marks.name(name);
        }
        for address in &peer.addresses {
            marks.host(&address.to_canonical().to_string());
        }
        let server_id = peer.server_id.as_str();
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

/// Whether an entry says enough about its computer, undamaged, to tell it from others. One that
/// doesn't may be any of them.
pub(super) fn is_telling(entry: &Value) -> bool {
    let text = |key: &str| match entry.get(key) {
        None => Some(""),
        Some(value) => value.as_str().map(str::trim),
    };
    let texts = [
        "name",
        "sshHost",
        "sshUser",
        "easyConnectAddress",
        "wslDistribution",
    ];
    texts.iter().all(|key| text(key).is_some())
        && text("computerServerId").is_some_and(|id| id.is_empty() || is_server_id(id))
        && entry.get("sshPort").is_none_or(Value::is_u64)
        && ["sshHost", "easyConnectAddress"]
            .iter()
            .any(|key| text(key).is_some_and(|value| !value.is_empty()))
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

/// The lines of the user's and the system's SSH config, each with how many files deep it was
/// included. `None` is where a file starts.
#[derive(Default)]
pub(super) struct SshConfig(Vec<(usize, Option<String>)>);

impl SshConfig {
    /// `Err` when a file is there and can't be read: what it says of a host isn't known then.
    pub(super) fn read() -> std::io::Result<Self> {
        let system = if cfg!(windows) {
            std::env::var_os("ProgramData").map(|dir| PathBuf::from(dir).join("ssh"))
        } else {
            Some(PathBuf::from("/etc/ssh"))
        };
        let mut config = Self::default();
        config.add(&expand_home("~/.ssh/config"), &expand_home("~/.ssh"), 0)?;
        if let Some(system) = system {
            config.add(&system.join("ssh_config"), &system, 0)?;
        }
        Ok(config)
    }

    fn add(&mut self, file: &Path, folder: &Path, depth: usize) -> std::io::Result<()> {
        // As ssh: files that include each other end somewhere.
        const DEEPEST: usize = 16;
        if depth > DEEPEST {
            return Err(ErrorKind::InvalidData.into());
        }
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        self.0.push((depth, None));
        for line in String::from_utf8_lossy(&bytes).lines() {
            self.0.push((depth, Some(line.to_owned())));
            let Some((key, values)) = ssh_config_line(line) else {
                continue;
            };
            if key != "include" {
                continue;
            }
            for value in values {
                // What ssh would work out and this can't may name any file.
                if value.contains(['[', '$', '%'])
                    || value.starts_with('~') && !value.starts_with("~/")
                {
                    return Err(ErrorKind::InvalidInput.into());
                }
                for file in files_named(&folder.join(expand_home(&value)))? {
                    self.add(&file, folder, depth + 1)?;
                }
            }
        }
        Ok(())
    }

    /// Every `HostName` a block that may apply to `host` gives it. ssh takes the first; the rest
    /// only make more entries count as the same computer.
    fn hosts(&self, host: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        // Whether the lines at each depth apply. A file starts as the line that includes it, not
        // as the file before it ended.
        let mut applies: Vec<bool> = vec![];
        for (depth, line) in &self.0 {
            let Some(line) = line else {
                applies.truncate(*depth);
                applies.push(applies.last().copied().unwrap_or(true));
                continue;
            };
            applies.truncate(depth + 1);
            let Some((key, values)) = ssh_config_line(line) else {
                continue;
            };
            match key.as_str() {
                "host" => applies[*depth] = fits(&values, host),
                "match" => applies[*depth] = may_match(&values, host, &found),
                "hostname" if applies[*depth] => {
                    let name = values.first().map(|name| name.replace("%h", host));
                    found.extend(name.map(|name| clean_host(&name)));
                }
                _ => {}
            }
        }
        found
    }
}

/// Whether a list of patterns names `host`: one does, and none with a `!`.
fn fits<S: AsRef<str>>(patterns: &[S], host: &str) -> bool {
    let named = |pattern: &S| like(pattern.as_ref(), host);
    let not = |pattern: &S| {
        pattern
            .as_ref()
            .strip_prefix('!')
            .is_some_and(|p| like(p, host))
    };
    patterns.iter().any(named) && !patterns.iter().any(not)
}

/// Whether a `Match` line may apply to `host`, or to a name `found` for it so far. Only its plain
/// `host` and `originalhost` can be told here; what else it asks (a user, a command) may be so.
fn may_match(criteria: &[String], host: &str, found: &BTreeSet<String>) -> bool {
    let mut words = criteria.iter().flat_map(|word| word.splitn(2, '='));
    let mut plain = vec![];
    while let Some(word) = words.next() {
        if ["host", "originalhost"]
            .iter()
            .any(|key| word.eq_ignore_ascii_case(key))
        {
            plain.push(words.next().unwrap_or_default());
        }
    }
    let named = |list: &&str| {
        let patterns: Vec<_> = list.split(',').collect();
        fits(&patterns, host) || found.iter().any(|name| fits(&patterns, name))
    };
    plain.is_empty() || plain.iter().any(named)
}

/// The keyword in lower case and its values, without quotes. Nothing for a comment.
fn ssh_config_line(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let (key, rest) = line.split_at(end);
    if key.starts_with('#') {
        return None;
    }
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    let (mut values, mut quoted) = (vec![String::new()], false);
    for c in rest.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => values.push(String::new()),
            c => values.last_mut()?.push(c),
        }
    }
    values.retain(|value| !value.is_empty());
    Some((key.to_ascii_lowercase(), values))
}

/// Whether `text` is what `pattern` names, with `*` and `?` as in a shell, whatever the case.
fn like(pattern: &str, text: &str) -> bool {
    let mut chars = pattern.chars();
    match chars.next() {
        None => text.is_empty(),
        Some('*') => {
            let mut ends = text.char_indices().map(|(at, _)| at).chain([text.len()]);
            ends.any(|at| like(chars.as_str(), &text[at..]))
        }
        Some(c) => {
            let mut rest = text.chars();
            rest.next()
                .is_some_and(|t| c == '?' || c.eq_ignore_ascii_case(&t))
                && like(chars.as_str(), rest.as_str())
        }
    }
}

/// The files at `path`, whose parts may hold `*` and `?`.
fn files_named(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut found = vec![PathBuf::new()];
    for part in path.components() {
        let name = part.as_os_str().to_string_lossy();
        if !name.contains(['*', '?']) {
            found.iter_mut().for_each(|path| path.push(part));
            continue;
        }
        let mut next = vec![];
        for folder in found {
            let entries = match std::fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                    continue;
                }
                Err(e) => return Err(e),
            };
            for entry in entries {
                let entry = entry?;
                if like(&name, &entry.file_name().to_string_lossy()) {
                    next.push(entry.path());
                }
            }
        }
        found = next;
    }
    found.retain(|path| !path.is_dir());
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_name_in_ssh_config_is_the_address_it_stands_for() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("more")).unwrap();
        std::fs::write(at("more/a.conf"), "Host desk\n  HostName 100.70.0.2\n").unwrap();
        std::fs::write(at("more/b.txt"), "Host desk\n  HostName 100.70.0.5\n").unwrap();
        let main = b"# caf\xe9\nInclude more/*.conf\nHost other\n  HostName 10.0.0.1\nHost vm-? !vm-2\n  HostName=\"%h.lan\"\n";
        std::fs::write(at("config"), main).unwrap();
        let mut config = SshConfig::default();
        config.add(&at("config"), dir.path(), 0).unwrap();
        let hosts = |host: &str| Vec::from_iter(config.hosts(host));
        assert_eq!(hosts("desk"), ["100.70.0.2"]);
        assert_eq!(hosts("vm-1"), ["vm-1.lan"]);
        assert!(hosts("vm-2").is_empty() && hosts("nobody").is_empty());
        // A file starts anew, wherever the one before it ended.
        std::fs::write(at("top"), "\nHostName 100.70.0.7\n").unwrap();
        std::fs::write(at("two"), "Include more/a.conf top\nHost other\n").unwrap();
        let mut config = SshConfig::default();
        config.add(&at("two"), dir.path(), 0).unwrap();
        assert_eq!(Vec::from_iter(config.hosts("vm")), ["100.70.0.7"]);
        std::fs::write(at("own"), "Host other\n").unwrap();
        let mut config = SshConfig::default();
        config.add(&at("own"), dir.path(), 0).unwrap();
        config.add(&at("top"), dir.path(), 0).unwrap();
        assert_eq!(Vec::from_iter(config.hosts("vm")), ["100.70.0.7"]);
        // A `Match` counts unless its host is another one.
        for (line, counts) in [
            ("all", true),
            ("user me", true),
            ("exec \"true host\"", true),
            ("!host other", true),
            ("host vm,desk user me", true),
            ("host other", false),
            ("originalhost other user me", false),
        ] {
            let config = SshConfig(vec![
                (0, None),
                (0, Some(format!("Match {line}"))),
                (0, Some("HostName 100.70.0.8".into())),
            ]);
            assert_eq!(!config.hosts("vm").is_empty(), counts, "{line}");
        }
        for path in ["[ab]*.conf", "${HOME}/x", "%d/x", "~me/x"] {
            std::fs::write(at("odd"), format!("Include {path}\n")).unwrap();
            let mut config = SshConfig::default();
            assert!(config.add(&at("odd"), dir.path(), 0).is_err(), "{path}");
        }
        // One that isn't there says nothing; one that can't be read may say anything.
        let mut config = SshConfig::default();
        assert!(config.add(&at("none"), dir.path(), 0).is_ok());
        assert!(config.add(&at("more"), dir.path(), 0).is_err());
        std::fs::write(at("round"), "Include round\n").unwrap();
        assert!(config.add(&at("round"), dir.path(), 0).is_err());
    }
}
