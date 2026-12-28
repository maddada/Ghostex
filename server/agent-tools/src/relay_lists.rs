//! What a connector answered when it last started: its greeting and its lists of tools, prompts and
//! resources, saved so the next chat can be told without starting it (relay.rs).
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! A saved file holds names, descriptions and schemas, nothing of how the connector is started: its file name is a fingerprint of the command, and a connector that repeats one of its own keys in a list isn't saved at all, so it starts with every chat as before. An empty tool list isn't saved either: a connector that lists nothing until it is signed in would never be started again to say more.
//! The lists are read when the program starts, before the chat's first call. One that changes later may be this chat's alone (a sign-in, a page it opened) and is passed to this chat only.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::Value;

use crate::relay::Options;

const VERSION: u32 = 1;
/// A connector nobody started for this long is forgotten; its next chat starts it once more.
const FORGET_AFTER: Duration = Duration::from_secs(90 * 24 * 60 * 60);
/// Shorter values are words like `true`, not keys.
const SECRET_MIN: usize = 8;

/// A list an agent asks for.
pub struct List {
    pub method: &'static str,
    /// Its field in the answer.
    field: &'static str,
    pub capability: &'static str,
    /// The notice that it changed.
    pub changed: &'static str,
}

pub static LISTS: [List; 4] = [
    List {
        method: "tools/list",
        field: "tools",
        capability: "tools",
        changed: "notifications/tools/list_changed",
    },
    List {
        method: "prompts/list",
        field: "prompts",
        capability: "prompts",
        changed: "notifications/prompts/list_changed",
    },
    List {
        method: "resources/list",
        field: "resources",
        capability: "resources",
        changed: "notifications/resources/list_changed",
    },
    List {
        method: "resources/templates/list",
        field: "resourceTemplates",
        capability: "resources",
        changed: "notifications/resources/list_changed",
    },
];

fn list_of(method: &str) -> Option<&'static List> {
    LISTS.iter().find(|list| list.method == method)
}

pub fn list_method(method: &str) -> Option<&'static str> {
    list_of(method).map(|list| list.method)
}

/// A connector's greeting and lists, each list as `{"result":…}` or the `{"error":…}` it gave, in
/// the connector's own text.
#[derive(Default, Deserialize, Serialize)]
pub struct Lists {
    version: u32,
    initialize: Value,
    lists: BTreeMap<String, Box<RawValue>>,
}

#[derive(Deserialize)]
struct Answer<'a> {
    #[serde(borrow, default)]
    result: Option<BTreeMap<String, &'a RawValue>>,
    #[serde(borrow, default)]
    error: Option<&'a RawValue>,
}

fn raw(text: String) -> Option<Box<RawValue>> {
    RawValue::from_string(text).ok()
}

/// The entries of `field` in an answer, one text for all of them; "" for none.
fn entries<'a>(answer: &Answer<'a>, field: &str) -> Option<&'a str> {
    let list = answer.result.as_ref()?.get(field)?.get().trim();
    Some(list.strip_prefix('[')?.strip_suffix(']')?.trim())
}

impl Lists {
    pub fn initialize(&self) -> Value {
        self.initialize.clone()
    }

    pub fn set_initialize(&mut self, result: &Value) {
        self.version = VERSION;
        self.initialize = result.clone();
    }

    pub fn offers(&self, capability: &str) -> bool {
        self.initialize["capabilities"]
            .get(capability)
            .is_some_and(Value::is_object)
    }

    pub fn answer(&self, method: &str) -> Option<&str> {
        self.lists.get(method).map(|answer| answer.get())
    }

    pub fn forget(&mut self, method: &str) {
        self.lists.remove(method);
    }

    /// Adds one page of a list; the cursor of the next page while there is one.
    pub fn add_page(&mut self, method: &str, message: &[u8]) -> Option<Value> {
        let list = list_of(method)?;
        let answer: Answer = serde_json::from_slice(message).ok()?;
        if let Some(error) = answer.error {
            if let Some(text) = raw(format!("{{\"error\":{}}}", error.get())) {
                self.lists.entry(method.to_string()).or_insert(text);
            }
            return None;
        }
        let page = entries(&answer, list.field)?;
        let before = self
            .lists
            .get(method)
            .and_then(|before| {
                let before: Answer = serde_json::from_str(before.get()).ok()?;
                entries(&before, list.field)
            })
            .unwrap_or_default();
        let comma = if before.is_empty() || page.is_empty() {
            ""
        } else {
            ","
        };
        let text = format!(
            "{{\"result\":{{\"{}\":[{before}{comma}{page}]}}}}",
            list.field
        );
        if let Some(text) = raw(text) {
            self.lists.insert(method.to_string(), text);
        }
        answer
            .result?
            .get("nextCursor")
            .and_then(|cursor| serde_json::from_str::<Value>(cursor.get()).ok())
            .filter(|cursor| cursor.as_str().is_some_and(|cursor| !cursor.is_empty()))
    }

    /// The same number for the same entries, in whatever order a connector writes them down.
    pub fn fingerprint(&self, method: &str) -> Option<u64> {
        Self::fingerprint_of(method, self.lists.get(method)?.get().as_bytes())
    }

    /// The same for an answer on its way to the agent; none for one page of several.
    pub fn fingerprint_of(method: &str, message: &[u8]) -> Option<u64> {
        let list = list_of(method)?;
        let answer: Value = serde_json::from_slice(message).ok()?;
        let result = &answer["result"];
        if result.get("nextCursor").is_some_and(Value::is_string) {
            return None;
        }
        let entries = result.get(list.field)?.as_array()?;
        Some(
            entries
                .iter()
                .fold(1, |all: u64, entry| all.wrapping_add(fingerprint(entry))),
        )
    }

    fn has_tools(&self) -> bool {
        self.offers("tools")
            && self
                .answer("tools/list")
                .and_then(|answer| serde_json::from_str::<Answer>(answer).ok())
                .and_then(|answer| entries(&answer, "tools"))
                .is_some_and(|tools| !tools.is_empty())
    }

    fn same_as(&self, other: &Lists) -> bool {
        self.version == other.version
            && self.initialize == other.initialize
            && self.lists.keys().eq(other.lists.keys())
            && self
                .lists
                .keys()
                .all(|method| self.fingerprint(method) == other.fingerprint(method))
    }
}

/// FNV-1a: the same in every build, unlike the standard library's hasher.
#[derive(Clone, Copy)]
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn add(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
        // Keeps "ab", "c" and "a", "bc" apart.
        self.0 = (self.0 ^ 0xff).wrapping_mul(0x0100_0000_01b3);
    }
}

fn fingerprint(value: &Value) -> u64 {
    let mut print = Fnv::new();
    match value {
        Value::Object(fields) => {
            let all = fields.iter().fold(2, |all: u64, (name, value)| {
                let mut field = Fnv::new();
                field.add(name.as_bytes());
                field.add(&fingerprint(value).to_le_bytes());
                all.wrapping_add(field.0)
            });
            print.add(b"{");
            print.add(&all.to_le_bytes());
        }
        Value::Array(entries) => {
            print.add(b"[");
            for entry in entries {
                print.add(&fingerprint(entry).to_le_bytes());
            }
        }
        plain => print.add(plain.to_string().as_bytes()),
    }
    print.0
}

/// Where one connector's lists are kept for one agent.
pub struct ListsFile {
    path: PathBuf,
}

impl ListsFile {
    /// `initialize` is the agent's own first message, which says who it is.
    pub fn of(options: &Options, initialize: &Value) -> ListsFile {
        let mut print = Fnv::new();
        print.add(options.command.as_bytes());
        for arg in &options.args {
            print.add(arg.as_bytes());
        }
        for name in &options.env_names {
            print.add(name.as_bytes());
        }
        print.add(
            initialize["clientInfo"]["name"]
                .as_str()
                .unwrap_or_default()
                .as_bytes(),
        );
        print.add(
            initialize["protocolVersion"]
                .as_str()
                .unwrap_or_default()
                .as_bytes(),
        );
        // `node tools/server.js` is another program in another project.
        if let Ok(folder) = std::env::current_dir() {
            let here = std::iter::once(&options.command)
                .chain(&options.args)
                .map(PathBuf::from)
                .any(|path| {
                    path.is_relative()
                        && !path.as_os_str().is_empty()
                        && folder.join(path).is_file()
                });
            if here {
                print.add(folder.to_string_lossy().as_bytes());
            }
        }
        let name: String = options
            .name
            .chars()
            .take(40)
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        ListsFile {
            path: options.lists.join(format!("{name}-{:016x}.json", print.0)),
        }
    }

    pub fn read(&self) -> Option<Lists> {
        let text = fs::read_to_string(&self.path).ok()?;
        serde_json::from_str::<Lists>(&text)
            .ok()
            .filter(|lists| lists.version == VERSION)
    }

    /// Keeps `lists` for the next chat; an error says why it can't.
    pub fn save(&self, lists: &Lists, options: &Options) -> Result<(), String> {
        if !lists.has_tools() && lists.offers("tools") {
            return Err("it lists no tools".to_string());
        }
        if self.read().is_some_and(|saved| saved.same_as(lists)) {
            // Still in use, for `forget_old`.
            if let Ok(file) = fs::File::options().append(true).open(&self.path) {
                let _ = file.set_modified(SystemTime::now());
            }
            return Ok(());
        }
        let text = serde_json::to_string(lists).map_err(|error| error.to_string())?;
        if secrets(options).iter().any(|secret| text.contains(secret)) {
            return Err("it repeats one of its keys in them".to_string());
        }
        let folder = &options.lists;
        make_folder(folder).map_err(|error| error.to_string())?;
        // Written beside it and moved, so a chat that starts now never reads half a file.
        let part = self
            .path
            .with_extension(format!("{}.part", std::process::id()));
        write_private(&part, text.as_bytes())
            .and_then(|()| fs::rename(&part, &self.path))
            .map_err(|error| {
                let _ = fs::remove_file(&part);
                error.to_string()
            })?;
        forget_old(folder);
        Ok(())
    }
}

fn make_folder(folder: &std::path::Path) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private(path: &std::path::Path, text: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text)
}

fn forget_old(folder: &std::path::Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|data| data.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_some_and(|age| age > FORGET_AFTER);
        if old {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn names_a_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "key", "token", "secret", "pass", "pwd", "auth", "cred", "cookie", "bearer", "dsn",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// The password in `scheme://user:password@host`.
fn url_password(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("://")?;
    let (login, _) = rest.split_once('@')?;
    login.split_once(':').map(|(_, password)| password)
}

/// The keys and passwords in what the connector is started with.
fn secrets(options: &Options) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in &options.env_names {
        let Ok(value) = std::env::var(name) else {
            continue;
        };
        found.extend(url_password(&value).map(str::to_string));
        if names_a_secret(name) {
            found.push(value);
        }
    }
    let mut named = false;
    for arg in &options.args {
        found.extend(url_password(arg).map(str::to_string));
        match arg.split_once(['=', ':']) {
            Some((name, value)) if names_a_secret(name) => {
                found.push(value.trim().trim_start_matches("Bearer ").to_string());
            }
            _ if named => found.push(arg.clone()),
            _ => {}
        }
        named = arg.starts_with('-') && !arg.contains('=') && names_a_secret(arg);
    }
    found.retain(|secret| secret.len() >= SECRET_MIN);
    found
}

/// `text` with every key of the connector's taken out, for a line the agent reads.
pub fn without_secrets(text: &str, options: &Options) -> String {
    secrets(options)
        .iter()
        .fold(text.to_string(), |text, secret| text.replace(secret, "…"))
}
