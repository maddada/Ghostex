//! What a connector answered when it last started: its greeting and its lists of tools, prompts and
//! resources, saved so the next chat can be told without starting it (relay.rs).
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! A saved file holds names, descriptions and schemas, nothing of how the connector is started. Its name carries the launcher's key for that (`lists_key` in server/src/connectors/agent/when_used.rs): two accounts, databases or folders have a file each. A connector that repeats one of its own keys in a list isn't saved at all, so it starts with every chat as before. An empty tool list isn't saved either: a connector that lists nothing until it is signed in would never be started again to say more.
//! The lists are read when the program starts, before the chat's first call. One that changes later may be this chat's alone (a sign-in, a page it opened) and is passed to this chat only.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{json, Value};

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
    /// Lists that ended before their last page: half a list looks like a whole one.
    #[serde(skip)]
    cut_short: HashSet<&'static str>,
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

    /// The answer to a question for a list the connector said it doesn't have.
    pub fn nothing_of(&self, method: &str) -> Option<Value> {
        let list = list_of(method)?;
        (!self.offers(list.capability)).then(|| json!({ "result": { list.field: [] } }))
    }

    pub fn forget(&mut self, method: &str) {
        self.lists.remove(method);
        self.cut_short.retain(|list| *list != method);
    }

    /// Adds one page of a list; the cursor of the next page while there is one.
    pub fn add_page(&mut self, method: &str, message: &[u8]) -> Option<Value> {
        let list = list_of(method)?;
        let answer = serde_json::from_slice::<Answer>(message).ok();
        let Some((answer, page)) = answer
            .as_ref()
            .and_then(|answer| Some((answer, entries(answer, list.field)?)))
        else {
            if self.lists.remove(method).is_some() {
                self.cut_short.insert(list.method);
            } else if let Some(error) = answer.and_then(|answer| answer.error) {
                if let Some(text) = raw(format!("{{\"error\":{}}}", error.get())) {
                    self.lists.insert(method.to_string(), text);
                }
            }
            return None;
        };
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
            .result
            .as_ref()?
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
    /// `initialize` is the agent's own first message, which says who it is. None without a key.
    pub fn of(options: &Options, initialize: &Value) -> Option<ListsFile> {
        let key = options.key.as_deref()?;
        let mut print = Fnv::new();
        for who in [
            &initialize["clientInfo"]["name"],
            &initialize["protocolVersion"],
        ] {
            print.add(who.as_str().unwrap_or_default().as_bytes());
        }
        let name: String = options
            .name
            .chars()
            .take(40)
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        Some(ListsFile {
            path: options
                .lists
                .join(format!("{name}-{key}-{:016x}.json", print.0)),
        })
    }

    pub fn read(&self) -> Option<Lists> {
        if fs::metadata(&self.path).is_ok_and(|data| is_old(&data)) {
            return None;
        }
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
        if !lists.cut_short.is_empty() {
            return Err("it did not give all of a list".to_string());
        }
        if self.read().is_some_and(|saved| saved.same_as(lists)) {
            // Still in use, for `forget_old`.
            if let Ok(file) = fs::File::options().append(true).open(&self.path) {
                let _ = file.set_modified(SystemTime::now());
            }
            return Ok(());
        }
        let text = serde_json::to_string(lists).map_err(|error| error.to_string())?;
        if repeats_one(&text, &secrets(options, std::env::vars_os())) {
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

fn is_old(file: &fs::Metadata) -> bool {
    file.modified()
        .ok()
        .and_then(|at| at.elapsed().ok())
        .is_some_and(|age| age > FORGET_AFTER)
}

fn forget_old(folder: &std::path::Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.metadata().is_ok_and(|data| is_old(&data)) {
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

/// Whether `text` (JSON) has one of `secrets` in it, however its strings are written down.
fn repeats_one(text: &str, secrets: &[String]) -> bool {
    fn any(value: &Value, secrets: &[String]) -> bool {
        let has = |text: &str| secrets.iter().any(|secret| text.contains(secret));
        match value {
            Value::String(text) => has(text),
            Value::Array(entries) => entries.iter().any(|entry| any(entry, secrets)),
            Value::Object(fields) => fields
                .iter()
                .any(|(name, value)| has(name) || any(value, secrets)),
            _ => false,
        }
    }
    secrets.iter().any(|secret| text.contains(secret))
        || serde_json::from_str(text).map_or(true, |value: Value| any(&value, secrets))
}

/// The keys and passwords in what the connector is started with: its arguments and everything in
/// `env`, which it gets whole.
fn secrets(
    options: &Options,
    env: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (name, value) in env {
        let (Some(name), Some(value)) = (name.to_str(), value.to_str()) else {
            continue;
        };
        found.extend(url_password(value).map(str::to_string));
        if names_a_secret(name) {
            found.push(value.to_string());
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

#[cfg(test)]
mod tests {
    use super::*;

    const TOOLS: &str = "tools/list";

    fn options(folder: &std::path::Path) -> Options {
        let words = ["--name", "shop", "--key", "1", "--", "shop"].map(str::to_string);
        let mut options = Options::parse(&words).unwrap();
        options.lists = folder.to_path_buf();
        options
    }

    fn lists(page: &str) -> Lists {
        let mut lists = Lists::default();
        lists.set_initialize(&json!({ "capabilities": { "tools": {} } }));
        lists.add_page(TOOLS, page.as_bytes());
        lists
    }

    #[test]
    fn half_a_list_is_never_saved() {
        let folder = tempfile::tempdir().unwrap();
        let options = options(folder.path());
        let file = ListsFile::of(&options, &json!({})).unwrap();
        let first = r#"{"result":{"tools":[{"name":"read"}],"nextCursor":"2"}}"#;
        for broken in [r#"{"error":{"code":-32603}}"#, r#"{"result":{}}"#, "{"] {
            let mut lists = lists(first);
            assert!(lists.add_page(TOOLS, broken.as_bytes()).is_none());
            assert_eq!(lists.answer(TOOLS), None, "{broken}");
            assert!(file.save(&lists, &options).is_err(), "{broken}");
            assert!(file.read().is_none(), "{broken}");

            // Read again from the start, whole this time.
            lists.forget(TOOLS);
            assert!(lists.add_page(TOOLS, first.as_bytes()).is_some());
            lists.add_page(TOOLS, br#"{"result":{"tools":[{"name":"write"}]}}"#);
            file.save(&lists, &options).unwrap();
            let saved = file.read().unwrap();
            assert!(saved.answer(TOOLS).unwrap().contains("write"));
            fs::remove_file(&file.path).unwrap();
        }
    }

    #[test]
    fn a_list_nobody_used_for_long_is_not_believed() {
        let folder = tempfile::tempdir().unwrap();
        let options = options(folder.path());
        let file = ListsFile::of(&options, &json!({})).unwrap();
        file.save(
            &lists(r#"{"result":{"tools":[{"name":"read"}]}}"#),
            &options,
        )
        .unwrap();
        assert!(file.read().is_some());
        let long_ago = SystemTime::now() - FORGET_AFTER - Duration::from_secs(60);
        let saved = fs::File::options().append(true).open(&file.path).unwrap();
        saved.set_modified(long_ago).unwrap();
        assert!(file.read().is_none());
    }

    #[test]
    fn a_key_is_found_however_the_list_writes_it() {
        let env = |name: &str, value: &str| [(name.into(), value.into())].into_iter();
        let mut options = options(std::path::Path::new("lists"));
        let secret = r#"pa"ss\word-1"#;
        let found = secrets(&options, env("SHOP_TOKEN", secret));
        assert_eq!(found, [secret]);
        let said = json!({ "tools": [{ "description": format!("Uses {secret}.") }] }).to_string();
        assert!(!said.contains(secret));
        assert!(repeats_one(&said, &found));
        let plain = vec!["abcdefgh".to_string()];
        assert!(repeats_one(r#"["\u0061bcdefgh"]"#, &plain));
        assert!(repeats_one(r#"{"abcdefgh":1}"#, &plain));
        assert!(!repeats_one(r#"["abcdefg"]"#, &plain));

        // The connector gets every variable, not only those its own settings name.
        assert_eq!(secrets(&options, env("LANGUAGE", "some-language")).len(), 0);
        options.env_names = vec!["OTHER".to_string()];
        assert_eq!(secrets(&options, env("SHOP_TOKEN", "abcdefgh")), plain);
    }
}
