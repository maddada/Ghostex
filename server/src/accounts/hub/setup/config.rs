//! A CLIProxyAPI hub's `config.yaml`: written whole for a new hub, and changed line by line when
//! Ghostex takes over a hub someone set up by hand.
//!
//! CDXC:AgentProviders 2026-12-13 WHY: taking over changes only the lines it must (a new client key
//! added to the api-keys list, a new management key, session affinity on, and the address when the
//! user asks for another one), so the rest of a hand-written config and its comments stay as they
//! were; the old file is kept beside it first. CLIProxyAPI stores the management key hashed and
//! hashes a new one when it starts, so the old one can't be read back and is replaced; old client
//! keys keep working.

use std::path::Path;

/// Where a hub listens.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Listen {
    pub(crate) host: String,
    pub(crate) port: u16,
}

pub(crate) const DEFAULT_PORT: u16 = 8317;

/// A new hub's config (CLIProxyAPI config version 8).
pub(crate) fn fresh(
    listen: &Listen,
    client_key: &str,
    management_key: &str,
    auth_dir: &Path,
) -> String {
    let remote = !is_loopback(&listen.host);
    format!(
        "# Written by Ghostex (ghostex accounts hub setup).\n\
config-version: 8\n\
server:\n  host: \"{host}\"\n  port: {port}\n\
management:\n  allow-remote: {remote}\n  secret-key: \"{management_key}\"\n\
access:\n  api-keys:\n    - \"{client_key}\"\n\
routing:\n  strategy: \"round-robin\"\n  # Keep each Claude Code / Codex session on one account so prompt caching stays warm.\n  session-affinity: true\n  session-affinity-ttl: \"1h\"\n\
oauth:\n  auth-dir: \"{auth_dir}\"\n",
        host = listen.host,
        port = listen.port,
        auth_dir = auth_dir.display(),
    )
}

pub(crate) fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Where a config says the hub listens: `server.host`/`server.port` (version 8), or the older
/// top-level `host`/`port`.
pub(crate) fn listen_of(text: &str) -> Listen {
    let doc = Doc::new(text);
    let read = |key: &str| {
        doc.child("server", key)
            .or_else(|| doc.top_level(key))
            .map(|index| unquote(value_of(&doc.lines[index])))
    };
    Listen {
        host: read("host").unwrap_or_default(),
        port: read("port")
            .and_then(|port| port.parse().ok())
            .unwrap_or(DEFAULT_PORT),
    }
}

/// `text` with `client_key` added to the api-keys, `management_key` as the management key,
/// session affinity on, remote management on when the hub is reached from other computers, and
/// `listen` when given.
pub(crate) fn adopt(
    text: &str,
    client_key: &str,
    management_key: &str,
    listen: Option<&Listen>,
) -> Result<String, String> {
    let mut doc = Doc::new(text);
    if !doc.lines.iter().any(|line| is_content(line)) {
        return Err("The hub's config file is empty.".into());
    }
    if let Some(listen) = listen {
        let server = if doc.top_level("host").is_some() && doc.top_level("server").is_none() {
            None
        } else {
            Some("server")
        };
        doc.set(server, "host", &format!("\"{}\"", listen.host));
        doc.set(server, "port", &listen.port.to_string());
    }
    let management =
        if doc.top_level("management").is_none() && doc.top_level("remote-management").is_some() {
            "remote-management"
        } else {
            "management"
        };
    doc.set(
        Some(management),
        "secret-key",
        &format!("\"{management_key}\""),
    );
    let host = listen_of(&doc.text()).host;
    if !is_loopback(&host) {
        doc.set(Some(management), "allow-remote", "true");
    }
    doc.add_api_key(client_key)?;
    doc.set(Some("routing"), "session-affinity", "true");
    Ok(doc.text())
}

/// A YAML file as lines, with just enough structure to change one key in a top-level block.
struct Doc {
    lines: Vec<String>,
    trailing_newline: bool,
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_content(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && !trimmed.starts_with('#')
}

/// The key a `key: value` line sets, without quotes.
fn key_of(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.starts_with('-') || trimmed.starts_with('#') {
        return None;
    }
    let (key, _) = trimmed.split_once(':')?;
    Some(key.trim().trim_matches(|c| c == '"' || c == '\''))
}

/// What follows the colon, without a trailing comment.
fn value_of(line: &str) -> &str {
    let value = line.split_once(':').map_or("", |(_, value)| value).trim();
    if value.starts_with('"') || value.starts_with('\'') {
        return value;
    }
    value.split(" #").next().unwrap_or(value).trim()
}

fn unquote(value: &str) -> String {
    value
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string()
}

impl Doc {
    fn new(text: &str) -> Self {
        Self {
            lines: text.lines().map(str::to_string).collect(),
            trailing_newline: text.ends_with('\n'),
        }
    }

    fn text(&self) -> String {
        let mut text = self.lines.join("\n");
        if self.trailing_newline || self.lines.is_empty() {
            text.push('\n');
        }
        text
    }

    fn top_level(&self, key: &str) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| indent(line) == 0 && key_of(line) == Some(key))
    }

    /// The line after the last line of the block that starts at `start`.
    fn block_end(&self, start: usize) -> usize {
        self.lines[start + 1..]
            .iter()
            .position(|line| is_content(line) && indent(line) == 0)
            .map_or(self.lines.len(), |offset| start + 1 + offset)
    }

    fn child_indent(&self, parent: usize) -> usize {
        self.lines[parent + 1..self.block_end(parent)]
            .iter()
            .find(|line| is_content(line))
            .map_or(2, |line| indent(line))
    }

    fn child(&self, parent: &str, key: &str) -> Option<usize> {
        let start = self.top_level(parent)?;
        let child = self.child_indent(start);
        (start + 1..self.block_end(start)).find(|&index| {
            indent(&self.lines[index]) == child && key_of(&self.lines[index]) == Some(key)
        })
    }

    /// Sets `key` to `value` in block `parent` (top level when `None`), adding the key or the block
    /// when missing.
    fn set(&mut self, parent: Option<&str>, key: &str, value: &str) {
        let Some(parent) = parent else {
            let line = format!("{key}: {value}");
            match self.top_level(key) {
                Some(index) => self.lines[index] = line,
                None => self.lines.push(line),
            }
            return;
        };
        match self.top_level(parent) {
            None => {
                self.lines.push(format!("{parent}:"));
                self.lines.push(format!("  {key}: {value}"));
            }
            Some(start) => {
                let child = self.child_indent(start);
                let line = format!("{}{key}: {value}", " ".repeat(child));
                match self.child(parent, key) {
                    Some(index) => self.lines[index] = line,
                    None => self.lines.insert(start + 1, line),
                }
            }
        }
    }

    /// Adds `key` to the api-keys list: `access.api-keys` (version 8) or the older top-level one.
    fn add_api_key(&mut self, key: &str) -> Result<(), String> {
        let entry = format!("\"{key}\"");
        let at = self
            .top_level("api-keys")
            .or_else(|| self.child("access", "api-keys"));
        let Some(at) = at else {
            self.set(Some("access"), "api-keys", &format!("[{entry}]"));
            return Ok(());
        };
        let line = self.lines[at].clone();
        let value = value_of(&line);
        if value.is_empty() {
            let item_indent = self.lines[at + 1..]
                .iter()
                .find(|line| is_content(line))
                .filter(|line| line.trim_start().starts_with('-'))
                .map_or(indent(&line) + 2, |line| indent(line));
            self.lines
                .insert(at + 1, format!("{}- {entry}", " ".repeat(item_indent)));
            return Ok(());
        }
        if let Some(inside) = value.strip_prefix('[') {
            let (head, _) = line.split_once(':').unwrap_or((&line, ""));
            let list = if inside.trim_start().starts_with(']') {
                format!("[{entry}]")
            } else {
                format!("[{entry}, {inside}")
            };
            self.lines[at] = format!("{head}: {list}");
            return Ok(());
        }
        Err("The hub's config has an api-keys entry Ghostex can't read, so it was left alone. Add a client key under api-keys by hand, or move the file aside and run setup again.".into())
    }
}
