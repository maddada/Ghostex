//! What each agent's own MCP settings hold, read-only, for the map's "Found in your agents": a
//! Claude login's `.claude.json` (its account folder, or `~/.claude.json` for the default login),
//! Codex's `config.toml`, OpenCode's `opencode.json`, Antigravity's `mcp_config.json` and Grok
//! Build's `config.toml` (the agents Ghostex runs; it no longer launches Gemini CLI). Only names, addresses and whether a secret is
//! written in the file leave this module: never a header, a variable's value or a query string.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::services::server_service;

/// One MCP server an agent's own settings name.
#[derive(Clone, Debug)]
pub(crate) struct OwnServer {
    /// Its name in the agent's settings.
    pub(crate) name: String,
    pub(crate) service: String,
    /// `remote` (an address) or `local` (a command this computer runs).
    pub(crate) transport: &'static str,
    /// `https://host/path` for a remote server (no query), the program for a local one.
    pub(crate) address: String,
    /// A key or token is written in the file itself rather than read from a variable, so it stays
    /// there if the server moves to the hub.
    pub(crate) secrets_inline: bool,
}

/// One agent's settings file and the servers in it.
#[derive(Clone, Debug)]
pub(crate) struct AgentSettings {
    /// `claude`, `codex`, `opencode`, `antigravity`, `grok`.
    pub(crate) agent: &'static str,
    pub(crate) path: PathBuf,
    pub(crate) servers: Vec<OwnServer>,
}

/// A value read from a variable (`${TOKEN}`, `$TOKEN`, `{env:TOKEN}`) rather than written out.
fn from_variable(text: &str) -> bool {
    let text = text.trim();
    text.is_empty()
        || text.starts_with('$')
        || text.contains("${")
        || text.contains("{env:")
        || text.starts_with("Bearer ${")
}

/// Whether any of `fields` (an object of env variables or headers) is written out.
fn inline_values(fields: Option<&Value>) -> bool {
    fields.and_then(Value::as_object).is_some_and(|fields| {
        fields
            .values()
            .any(|value| value.as_str().is_some_and(|text| !from_variable(text)))
    })
}

fn address_of(url: &str) -> String {
    match url::Url::parse(url.trim()) {
        Ok(url) => format!(
            "{}://{}{}",
            url.scheme(),
            url.host_str().unwrap_or_default(),
            url.path().trim_end_matches('/')
        ),
        Err(_) => String::new(),
    }
}

fn query_has_secret(url: &str) -> bool {
    url::Url::parse(url.trim()).is_ok_and(|url| {
        url.query_pairs().any(|(key, _)| {
            let key = key.to_ascii_lowercase();
            key.contains("key") || key.contains("token") || key.contains("secret")
        })
    })
}

fn program_of(command: &[String]) -> String {
    let first = command.first().map(String::as_str).unwrap_or_default();
    let program = Path::new(first)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    // `npx -y @notionhq/notion-mcp-server` reads better with its package.
    if matches!(program.as_str(), "npx" | "bunx" | "uvx" | "pnpx" | "pipx") {
        if let Some(package) = command
            .iter()
            .skip(1)
            .find(|arg| !arg.starts_with('-') && *arg != "run")
        {
            return format!("{program} {package}");
        }
    }
    program
}

/// A server from a JSON entry in the shape most agents share: `url`, `httpUrl` or `serverUrl` for
/// a remote one, `command` (a string with `args`, or a list) for a local one, `env` and `headers`.
fn json_server(name: &str, entry: &Value) -> Option<OwnServer> {
    if entry.get("enabled").and_then(Value::as_bool) == Some(false)
        || entry.get("disabled").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let url = ["url", "httpUrl", "serverUrl"]
        .iter()
        .find_map(|key| entry.get(*key).and_then(Value::as_str))
        .filter(|url| !url.trim().is_empty());
    let mut command: Vec<String> = match entry.get("command") {
        Some(Value::String(program)) => vec![program.clone()],
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    if let Some(args) = entry.get("args").and_then(Value::as_array) {
        command.extend(args.iter().filter_map(Value::as_str).map(str::to_string));
    }
    if url.is_none() && command.is_empty() {
        return None;
    }
    let secrets_inline = inline_values(entry.get("env"))
        || inline_values(entry.get("environment"))
        || inline_values(entry.get("headers"))
        || url.is_some_and(query_has_secret);
    Some(OwnServer {
        name: name.to_string(),
        service: server_service(name, url, &command),
        transport: if url.is_some() { "remote" } else { "local" },
        address: match url {
            Some(url) => address_of(url),
            None => program_of(&command),
        },
        secrets_inline,
    })
}

fn json_servers(object: Option<&Value>) -> Vec<OwnServer> {
    object
        .and_then(Value::as_object)
        .map(|servers| {
            servers
                .iter()
                .filter_map(|(name, entry)| json_server(name, entry))
                .collect()
        })
        .unwrap_or_default()
}

/// `text` without `//` and `/* */` comments outside strings, for JSONC files.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for skipped in chars.by_ref() {
                    if last == '*' && skipped == '/' {
                        break;
                    }
                    last = skipped;
                }
            }
            _ => out.push(c),
        }
    }
    out
}

fn read_json(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text)
        .ok()
        .or_else(|| serde_json::from_str(&without_comments(&text)).ok())
}

/// A TOML `[mcp_servers.<name>]` table as the JSON shape above.
fn toml_servers(path: &Path) -> Vec<OwnServer> {
    let Some(document) = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| text.parse::<toml_edit::DocumentMut>().ok())
    else {
        return Vec::new();
    };
    let Some(table) = document
        .get("mcp_servers")
        .and_then(|item| item.as_table_like())
    else {
        return Vec::new();
    };
    let text_of = |item: &toml_edit::Item| item.as_str().map(str::to_string);
    let fields_of = |item: Option<&toml_edit::Item>| -> Option<Value> {
        let table = item?.as_table_like()?;
        Some(Value::Object(
            table
                .iter()
                .map(|(key, value)| {
                    (
                        key.to_string(),
                        Value::String(value.as_str().unwrap_or_default().to_string()),
                    )
                })
                .collect(),
        ))
    };
    table
        .iter()
        .filter_map(|(name, item)| {
            let server = item.as_table_like()?;
            let mut entry = serde_json::Map::new();
            if let Some(url) = server.get("url").and_then(text_of) {
                entry.insert("url".into(), Value::String(url));
            }
            if let Some(command) = server.get("command").and_then(text_of) {
                entry.insert("command".into(), Value::String(command));
            }
            if let Some(args) = server.get("args").and_then(|item| item.as_array()) {
                entry.insert(
                    "args".into(),
                    Value::Array(
                        args.iter()
                            .filter_map(|arg| arg.as_str())
                            .map(|arg| Value::String(arg.to_string()))
                            .collect(),
                    ),
                );
            }
            if let Some(enabled) = server.get("enabled").and_then(|item| item.as_bool()) {
                entry.insert("enabled".into(), Value::Bool(enabled));
            }
            if let Some(env) = fields_of(server.get("env")) {
                entry.insert("env".into(), env);
            }
            if let Some(headers) = fields_of(server.get("http_headers")) {
                entry.insert("headers".into(), headers);
            }
            // A bearer token written in the file (Codex's `bearer_token`); `bearer_token_env_var`
            // reads one from a variable.
            if server.get("bearer_token").is_some() {
                entry.insert("headers".into(), serde_json::json!({ "bearer": "inline" }));
            }
            json_server(name, &Value::Object(entry))
        })
        .collect()
}

fn settings(agent: &'static str, path: PathBuf, servers: Vec<OwnServer>) -> AgentSettings {
    AgentSettings {
        agent,
        path,
        servers,
    }
}

/// A Claude config's user-scope servers (`mcpServers` in its `.claude.json`); `None` when the file
/// isn't there.
pub(crate) fn claude_settings(claude_json: &Path) -> Option<AgentSettings> {
    let data = read_json(claude_json)?;
    Some(settings(
        "claude",
        claude_json.to_path_buf(),
        json_servers(data.get("mcpServers")),
    ))
}

/// Every other agent whose settings file exists on this computer, in the map's order.
pub(crate) fn other_agents(home: &Path) -> Vec<AgentSettings> {
    let mut found = Vec::new();
    let codex = ghostex_paths::agent_homes::codex_home(home, true).join("config.toml");
    if codex.is_file() {
        found.push(settings("codex", codex.clone(), toml_servers(&codex)));
    }
    let opencode_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join("opencode");
    for name in ["opencode.json", "opencode.jsonc"] {
        let path = opencode_dir.join(name);
        if let Some(data) = read_json(&path) {
            found.push(settings("opencode", path, json_servers(data.get("mcp"))));
            break;
        }
    }
    for path in [
        home.join(".gemini").join("config").join("mcp_config.json"),
        home.join(".gemini")
            .join("antigravity")
            .join("mcp_config.json"),
    ] {
        if let Some(data) = read_json(&path) {
            found.push(settings(
                "antigravity",
                path,
                json_servers(data.get("mcpServers")),
            ));
            break;
        }
    }
    let grok = home.join(".grok").join("config.toml");
    if grok.is_file() {
        found.push(settings("grok", grok.clone(), toml_servers(&grok)));
    }
    found
}

/// How a person removes `server` from this agent's own settings once the hub has it. Ghostex
/// never edits an agent's files itself.
pub(crate) fn remove_hint(
    settings: &AgentSettings,
    server: &str,
    config_dir: Option<&Path>,
) -> String {
    let word = |text: &str| {
        let plain = !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'));
        if plain {
            text.to_string()
        } else {
            crate::agents::quote_shell_arg(text)
        }
    };
    let quoted = word(server);
    match settings.agent {
        "claude" => match config_dir {
            Some(dir) => format!(
                "CLAUDE_CONFIG_DIR={} claude mcp remove {quoted} -s user",
                word(&dir.to_string_lossy())
            ),
            None => format!("claude mcp remove {quoted} -s user"),
        },
        "codex" => format!("codex mcp remove {quoted}"),
        _ => format!(
            "Remove \"{server}\" from {}",
            settings.path.to_string_lossy()
        ),
    }
}
