//! The sounds in agents' results: found, kept as files on this computer and handed to the chat as
//! `sound-ref` blocks, which every client draws as a small player.
//!
//! What a result can hold, from Codex's own source (codex-rs `protocol/src/models/mcp_content.rs`,
//! `protocol/src/items.rs`) and the MCP content blocks Claude and connectors pass on:
//! - the bytes: `{"type":"audio","data":…,"mimeType":…}`, `{"type":"input_audio","audio_url":"data:…"}`
//!   or `{"type":"resource","resource":{"blob":…,"mimeType":…}}`;
//! - a `resource_link`, also written out as the JSON text of an `input_text` item. Codex's sound
//!   plugin answers with two of them, the WAV and a `.dat` file only it can use.
//!
//! CDXC:SessionChat 2026-12-29 DECISION:
//! User: "pls add sound support from codex please". Codex often can't save its own sound (openai/codex#70471) and its links end soon, so gxserver saves the WAV itself as soon as the result is written, beside Codex's pictures.
//!
//! CDXC:Security 2026-12-29 WHY:
//! The result is the agent's or another program's word. Only an https address of OpenAI's own file host is ever fetched, without following it elsewhere, never this computer's or the home network's addresses; the size is capped, the name cleaned, and only bytes that are a sound are kept.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use ghostex_gx_protocol::sound_file;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use crate::session_chat::{
    as_record, extract_string, SessionChatBlock, SessionChatMessage, SessionChatRole,
};

/// Where Codex's sound links lead.
const LINK_HOST: &str = "oaiusercontent.com";
/// A link older than this has ended, so an old chat never asks for it.
const LINK_LIFE_MS: i64 = 60 * 60 * 1000;
const FETCH_TIMEOUT: Duration = Duration::from_secs(180);
/// How many sounds are fetched at once; the others wait their turn.
const FETCHES_AT_ONCE: usize = 2;
/// A result nested deeper than this holds no sound anybody meant to show.
const MAX_DEPTH: usize = 6;
const MAX_SOUNDS: usize = 12;

/// How the text of a connector's result names a sound Ghostex kept in place of its raw bytes
/// (CDXC:Connectors 2026-12-28 in connectors/executor/agent.rs).
const KEPT_MARK: &str = "[audio](";

/// Whose result it is, which decides where its sounds are kept.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SoundsOf {
    /// Beside the pictures Codex makes.
    Codex,
    /// Beside the pictures other tools return (`tool_picture_path`).
    AnyTool,
}

impl SoundsOf {
    fn folder(self) -> PathBuf {
        match self {
            Self::Codex => {
                let paths = crate::paths::get_gxserver_paths(None);
                ghostex_paths::agent_homes::codex_home(&paths.home_dir, true)
                    .join("generated_images")
                    .join("sounds")
            }
            Self::AnyTool => ghostex_paths::GhostexPaths::resolve().data_dir.join("i"),
        }
    }
}

enum Found<'a> {
    Data {
        base64: &'a str,
        name: Option<String>,
    },
    Link {
        uri: String,
        name: Option<String>,
        mime: Option<String>,
    },
    /// One Ghostex kept before the agent saw the result.
    Kept(PathBuf),
}

/// The sounds in a tool result's `content`, each as a block with the path it is, or will be, at.
pub(crate) fn tool_result_sounds(
    content: Option<&Value>,
    of: SoundsOf,
    written_at: Option<i64>,
) -> Vec<SessionChatBlock> {
    let Some(content) = content else {
        return Vec::new();
    };
    let mut blocks = Vec::new();
    let mut add = |found: Found| {
        if blocks.len() < MAX_SOUNDS {
            blocks.extend(sound_block(found, of, written_at));
        }
    };
    collect(content, 0, &mut add);
    blocks
}

fn collect(value: &Value, depth: usize, add: &mut dyn FnMut(Found)) {
    if depth > MAX_DEPTH {
        return;
    }
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect(item, depth + 1, add)),
        Value::String(text) => collect_text(text, depth, add),
        Value::Object(record) => {
            let text = |key: &str| extract_string(record.get(key));
            match record.get("type").and_then(Value::as_str) {
                Some("audio" | "input_audio") => {
                    let data = record
                        .get("data")
                        .or_else(|| record.get("audio_url"))
                        .and_then(Value::as_str);
                    if let Some(base64) = data.and_then(base64_of) {
                        add(Found::Data {
                            base64,
                            name: text("title").or_else(|| text("name")),
                        });
                    }
                }
                Some("resource_link") => add_link(record, add),
                Some("resource") => {
                    let Some(resource) = as_record(record.get("resource")) else {
                        return;
                    };
                    let is_sound = extract_string(resource.get("mimeType"))
                        .is_some_and(|mime| sound_file::extension_for_mime(&mime).is_some());
                    if let (true, Some(base64)) =
                        (is_sound, resource.get("blob").and_then(Value::as_str))
                    {
                        add(Found::Data {
                            base64,
                            name: extract_string(resource.get("uri")),
                        });
                    }
                }
                Some("text" | "input_text" | "output_text") => {
                    if let Some(text) = record.get("text").and_then(Value::as_str) {
                        collect_text(text, depth, add);
                    }
                }
                _ => record
                    .values()
                    .filter(|value| value.is_array() || value.is_object())
                    .for_each(|value| collect(value, depth + 1, add)),
            }
        }
        _ => {}
    }
}

/// A result's words: JSON that holds a sound's block, or the mark of a sound Ghostex kept.
fn collect_text(text: &str, depth: usize, add: &mut dyn FnMut(Found)) {
    let mut rest = text;
    while let Some(at) = rest.find(KEPT_MARK) {
        rest = &rest[at + KEPT_MARK.len()..];
        let Some(end) = rest.find(')') else { break };
        let path = PathBuf::from(&rest[..end]);
        // Only a file in Ghostex's own folder: anybody can write these words.
        if path.parent() == Some(SoundsOf::AnyTool.folder().as_path()) {
            add(Found::Kept(path));
        }
    }
    let json = text.trim();
    // Most results are plain words: parse only what can hold a sound.
    if json.starts_with(['{', '['])
        && ["resource_link", "\"audio", "input_audio"]
            .iter()
            .any(|word| json.contains(word))
    {
        if let Ok(value) = serde_json::from_str::<Value>(json) {
            // A string inside it that holds JSON again is not a result's shape.
            if !value.is_string() {
                collect(&value, depth + 1, add);
            }
        }
    }
}

fn add_link(record: &Map<String, Value>, add: &mut dyn FnMut(Found)) {
    let Some(uri) = extract_string(record.get("uri")) else {
        return;
    };
    let name = extract_string(record.get("title")).or_else(|| extract_string(record.get("name")));
    let mime = extract_string(record.get("mimeType"));
    let is_sound = mime
        .as_deref()
        .is_some_and(|mime| sound_file::extension_for_mime(mime).is_some())
        || [
            Some(uri.as_str()),
            name.as_deref(),
            record.get("name").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten()
        .any(sound_file::is_sound_path);
    if is_sound {
        add(Found::Link { uri, name, mime });
    }
}

/// The base64 part of plain base64 or of a `data:audio/…` address.
fn base64_of(data: &str) -> Option<&str> {
    let data = match data.split_once(',') {
        Some((head, data)) if head.starts_with("data:") => data,
        _ if data.contains(':') => return None,
        _ => data,
    };
    (!data.trim().is_empty()).then_some(data.trim())
}

fn sound_block(found: Found, of: SoundsOf, written_at: Option<i64>) -> Option<SessionChatBlock> {
    match found {
        // Also when the 60-day cleanup took the file (storage_cleanup/images.rs): Play then says so.
        Found::Kept(path) => {
            sound_file::is_sound_path(&path.to_string_lossy()).then(|| kept_block(&path, None))
        }
        Found::Data { base64, name } => {
            keep_sound(base64, of).map(|path| kept_block(&path, name.as_deref()))
        }
        Found::Link { uri, name, mime } => {
            if let Some(path) = local_path(&uri) {
                let own = path.file_name().map(|name| name.to_string_lossy());
                return Some(kept_block(&path, name.as_deref().or(own.as_deref())));
            }
            let address = OpenAiAddress::parse(&uri)?;
            let extension = mime
                .as_deref()
                .and_then(sound_file::extension_for_mime)
                .unwrap_or("wav");
            let shown = name.as_deref().unwrap_or(address.path());
            let path = of.folder().join(kept_name(
                shown,
                extension,
                &digest(address.without_signature().as_bytes()),
            ));
            if path.is_file() {
                return Some(kept_block(&path, Some(shown)));
            }
            let fresh = written_at
                .is_none_or(|at| chrono::Utc::now().timestamp_millis() - at < LINK_LIFE_MS);
            // Whatever state it is in, a computer that has the file when Play is pressed plays it.
            let state = if fresh {
                fetch_once(&address, &path)
            } else {
                Fetch::Ended
            };
            Some(SessionChatBlock::SoundRef {
                path: Some(path.to_string_lossy().into_owned()),
                name: Some(sound_file::clean_name(shown, extension)),
                length_ms: None,
                state: Some(match state {
                    Fetch::Ended => "ended".to_string(),
                    Fetch::Coming => "coming".to_string(),
                }),
                failure: None,
            })
        }
    }
}

fn local_path(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file://")?;
    let path = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    // `file:///C:/x.wav` on Windows.
    let path = match path.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &path[1..],
        _ => &path,
    };
    if sound_file::is_on_share(path) {
        return None;
    }
    let path = PathBuf::from(path);
    (path.is_absolute() && sound_file::is_sound_path(&path.to_string_lossy())).then_some(path)
}

fn kept_block(path: &Path, name: Option<&str>) -> SessionChatBlock {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("wav");
    SessionChatBlock::SoundRef {
        path: Some(path.to_string_lossy().into_owned()),
        // A sound that came without a name has none: its file's says nothing to a person.
        name: name.map(|name| sound_file::clean_name(name, extension)),
        length_ms: sound_length_ms(path),
        state: None,
        failure: None,
    }
}

/// How long a sound on this computer plays, from its header; remembered, because a chat's rows are
/// read again and again.
pub(crate) fn sound_length_ms(path: &Path) -> Option<u64> {
    static KNOWN: OnceLock<Mutex<HashMap<(PathBuf, u64), Option<u64>>>> = OnceLock::new();
    let size = std::fs::metadata(path)
        .ok()
        .filter(|it| it.is_file())?
        .len();
    let key = (path.to_path_buf(), size);
    let known = KNOWN.get_or_init(Default::default);
    if let Some(length) = known.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return *length;
    }
    let length = std::fs::File::open(path)
        .ok()
        .and_then(|mut file| sound_file::length(&mut file))
        .map(|length| length.as_millis() as u64);
    let mut known = known.lock().unwrap_or_else(|e| e.into_inner());
    if known.len() > 2000 {
        known.clear();
    }
    known.insert(key, length);
    length
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))[..12].to_string()
}

/// The file's name: what it is called, and a mark of where it came from, so reading the transcript
/// again finds the file it wrote the first time.
fn kept_name(shown: &str, extension: &str, digest: &str) -> String {
    let clean = sound_file::clean_name(shown, extension);
    let stem = clean
        .strip_suffix(&format!(".{extension}"))
        .unwrap_or(&clean);
    format!("{stem}-{digest}.{extension}")
}

/// Keeps a sound a tool returned as bytes, once, named after those bytes.
fn keep_sound(base64: &str, of: SoundsOf) -> Option<PathBuf> {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    if base64.len() as u64 > sound_file::MAX_SOUND_BYTES * 4 / 3 + 4 {
        return None;
    }
    let folder = of.folder();
    let digest = digest(base64.as_bytes());
    let head = engine.decode(base64.get(..1024).unwrap_or_default()).ok();
    // A short sound has no first 1,024 characters to look at alone.
    let mut bytes = None;
    let extension = match head.as_deref().and_then(sound_file::sniff) {
        Some(extension) => extension,
        None => {
            let all = engine.decode(base64).ok()?;
            let extension = sound_file::sniff(&all)?;
            bytes = Some(all);
            extension
        }
    };
    let path = folder.join(kept_name("sound", extension, &digest));
    if path.is_file() {
        return Some(path);
    }
    let bytes = match bytes {
        Some(bytes) => bytes,
        None => engine.decode(base64).ok()?,
    };
    write_whole(&path, &bytes).then_some(path)
}

/// What a connector's result says in place of a sound's raw bytes: the sound, kept here for the
/// chat's player, or nothing but the word when it can't be kept.
pub(crate) fn kept_sound_words(block: &Value) -> String {
    let mut kept = None;
    collect(block, 0, &mut |found| {
        if let Found::Data { base64, .. } = found {
            kept = keep_sound(base64, SoundsOf::AnyTool);
        }
    });
    match kept {
        Some(path) => format!("{KEPT_MARK}{})", path.to_string_lossy()),
        None => "[audio]".to_string(),
    }
}

/// Writes beside the file first, so nobody ever plays half a sound.
fn write_whole(path: &Path, bytes: &[u8]) -> bool {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    if std::fs::create_dir_all(folder).is_err() {
        return false;
    }
    let partial = folder.join(format!(
        ".{}.{}.partial",
        name.to_string_lossy(),
        std::process::id()
    ));
    if std::fs::write(&partial, bytes).is_ok() && std::fs::rename(&partial, path).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&partial);
    false
}

/// An address on OpenAI's file host, the only one a result can send gxserver to.
struct OpenAiAddress(url::Url);

impl OpenAiAddress {
    fn parse(uri: &str) -> Option<Self> {
        let address = url::Url::parse(uri.trim()).ok()?;
        let host = address.host_str()?.to_ascii_lowercase();
        let ours = host
            .strip_suffix(LINK_HOST)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
        (address.scheme() == "https"
            && ours
            && address.port().is_none()
            && address.username().is_empty()
            && address.password().is_none())
        .then_some(Self(address))
    }

    fn path(&self) -> &str {
        self.0.path()
    }

    /// The same sound gets a new signature each time Codex asks for it.
    fn without_signature(&self) -> String {
        format!("{}{}", self.0.host_str().unwrap_or_default(), self.0.path())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fetch {
    Coming,
    Ended,
}

/// What a link that will never give the sound answers; any other failure passes.
const LINK_ENDED: &str = "the link has ended";
const LEADS_ELSEWHERE: &str = "the link leads elsewhere";
const TOO_LARGE: &str = "it is too large";
const NO_SOUND: &str = "it is no sound";

fn is_final(reason: &str) -> bool {
    [LINK_ENDED, LEADS_ELSEWHERE, TOO_LARGE, NO_SOUND].contains(&reason)
}

/// How long to wait before each further try, most of a link's hour in all: the network may only
/// be away for a while.
const TRY_AGAIN_AFTER: [Duration; 5] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(2 * 60),
    Duration::from_secs(10 * 60),
    Duration::from_secs(30 * 60),
];

/// The links to one sound: the same file gets a new signature each time Codex asks for it, and
/// that link may work when an earlier one ended.
#[derive(Default)]
struct Links {
    /// Not tried to the end yet, the newest last.
    open: Vec<url::Url>,
    ended: Vec<url::Url>,
    running: bool,
}

fn links() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Links>> {
    static LINKS: OnceLock<Mutex<HashMap<PathBuf, Links>>> = OnceLock::new();
    LINKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// Sees to it that the sound is being fetched to `path`, and says how that stands for this link.
fn fetch_once(address: &OpenAiAddress, path: &Path) -> Fetch {
    // A decoder that runs in a test or a command must not start a download.
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return Fetch::Coming;
    };
    {
        let mut all = links();
        let known = all.entry(path.to_path_buf()).or_default();
        if known.ended.contains(&address.0) {
            return Fetch::Ended;
        }
        if !known.open.contains(&address.0) {
            known.open.push(address.0.clone());
        }
        if std::mem::replace(&mut known.running, true) {
            return Fetch::Coming;
        }
    }
    runtime.spawn(fetch_until_kept(path.to_path_buf()));
    Fetch::Coming
}

/// Tries the links to one sound, the newest first, until its file is there or none is left.
async fn fetch_until_kept(path: PathBuf) {
    static ROOM: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    let mut waits = TRY_AGAIN_AFTER.iter();
    loop {
        let address = {
            let mut all = links();
            let Some(known) = all.get_mut(&path) else {
                return;
            };
            let Some(address) = known.open.last() else {
                known.running = false;
                return;
            };
            address.clone()
        };
        let kept = {
            let room = ROOM.get_or_init(|| tokio::sync::Semaphore::new(FETCHES_AT_ONCE));
            let _room = room.acquire().await;
            let (from, to) = (address.clone(), path.clone());
            tokio::task::spawn_blocking(move || fetch(from.as_str(), &to))
                .await
                .unwrap_or(Err("the download stopped"))
        };
        let Err(reason) = kept else {
            links().remove(&path);
            return;
        };
        // Never the address: whoever has it can read the sound.
        log_failure(reason);
        if is_final(reason) {
            if let Some(known) = links().get_mut(&path) {
                known.open.retain(|open| *open != address);
                known.ended.push(address);
            }
            continue;
        }
        let Some(wait) = waits.next() else {
            // The next time the chat is read asks again, while the link is young enough.
            links().remove(&path);
            return;
        };
        tokio::time::sleep(*wait).await;
    }
}

fn log_failure(reason: &str) {
    use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
    let logger = GxserverLogger::new(crate::paths::get_gxserver_paths(None));
    let _ = logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "sessionChat.soundNotSaved".to_string(),
        server_id: None,
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(reason.to_string()),
        details: None,
    });
}

fn fetch(address: &str, path: &Path) -> Result<(), &'static str> {
    if write_whole(path, &download(address)?) {
        Ok(())
    } else {
        Err("it could not be written")
    }
}

/// The first sound in what an agent printed, as its bytes, for Media Gen; `None` when it holds
/// none. Blocks while a link is read, and reads only the links [`OpenAiAddress`] allows.
#[allow(dead_code)]
pub(crate) fn first_sound(value: &Value) -> Option<Result<Vec<u8>, &'static str>> {
    use base64::Engine as _;
    let mut first = None;
    collect(value, 0, &mut |found| {
        if first.is_some() {
            return;
        }
        first = match found {
            Found::Data { base64, .. }
                if base64.len() as u64 > sound_file::MAX_SOUND_BYTES * 4 / 3 + 4 =>
            {
                Some(Err(TOO_LARGE))
            }
            Found::Data { base64, .. } => {
                let bytes = base64::engine::general_purpose::STANDARD.decode(base64);
                Some(bytes.map_err(|_| NO_SOUND).and_then(checked))
            }
            Found::Link { uri, .. } => {
                OpenAiAddress::parse(&uri).map(|address| download(address.0.as_str()))
            }
            Found::Kept(_) => None,
        };
    });
    first
}

/// The bytes when they are a sound of a size the player takes.
fn checked(bytes: Vec<u8>) -> Result<Vec<u8>, &'static str> {
    if bytes.len() as u64 > sound_file::MAX_SOUND_BYTES {
        return Err(TOO_LARGE);
    }
    if sound_file::sniff(&bytes).is_none() {
        return Err(NO_SOUND);
    }
    Ok(bytes)
}

/// Reads the sound behind an [`OpenAiAddress`].
fn download(address: &str) -> Result<Vec<u8>, &'static str> {
    let agent = crate::http_agent::build_agent(
        crate::http_agent::config()
            .https_only(true)
            // Another address is not one that was checked.
            .max_redirects(0)
            .timeout_global(Some(FETCH_TIMEOUT))
            .build(),
    );
    let answer = agent.get(address).call().map_err(|error| match error {
        // Busy or broken for the moment; any other refusal stays one.
        ureq::Error::StatusCode(408 | 429 | 500..) => "the computer it is on is busy",
        ureq::Error::StatusCode(_) => LINK_ENDED,
        _ => "the computer it is on did not answer",
    })?;
    if answer.status() != 200 {
        return Err(LEADS_ELSEWHERE);
    }
    let mut bytes = Vec::new();
    answer
        .into_body()
        .into_reader()
        .take(sound_file::MAX_SOUND_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "the connection broke off")?;
    checked(bytes)
}

/// Whether an MCP call of Codex asks its sound plugin for a sound.
fn makes_a_sound(item: &Map<String, Value>) -> bool {
    let text = |key: &str| {
        extract_string(item.get(key))
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let tool = text("tool");
    tool.contains("audio")
        && (tool.contains("generate") || tool.contains("result"))
        && (text("pluginId").starts_with("audiogen")
            || text("server").contains("sound")
            || text("server").contains("audiogen")
            || tool.starts_with("sound"))
}

/// The older `mcp_tool_call_end` event as the item it became: `invocation` around the server and
/// tool, and a Rust `Result` around the answer.
pub(crate) fn codex_call_of_event(event: &Map<String, Value>) -> Map<String, Value> {
    let mut call = as_record(event.get("invocation"))
        .cloned()
        .unwrap_or_default();
    if let Some(plugin) = event.get("plugin_id") {
        call.insert("pluginId".into(), plugin.clone());
    }
    let result = event.get("result");
    if let Some(answer) = result.and_then(|result| result.get("Ok")) {
        call.insert("result".into(), answer.clone());
    }
    if let Some(error) = result.and_then(|result| result.get("Err")) {
        call.insert("status".into(), "failed".into());
        call.insert("error".into(), serde_json::json!({ "message": error }));
    }
    call
}

/// The sounds of a finished `McpToolCall` item, or the line that says why there is none.
///
/// A code-mode script's calls are written nowhere else, and it may print nothing of their results.
/// A sound the call's own output holds too has the same path there, and the chat shows it once
/// (gx-chat-core `transcript/sounds.rs`).
pub(crate) fn codex_call_sounds(
    item: &Map<String, Value>,
    written_at: Option<i64>,
) -> Vec<SessionChatBlock> {
    let result = as_record(item.get("result"));
    let content = result.and_then(|result| result.get("content"));
    let sounds = tool_result_sounds(content, SoundsOf::Codex, written_at);
    let failed = item.get("status").and_then(Value::as_str) == Some("failed")
        || result
            .and_then(|result| result.get("isError").or_else(|| result.get("is_error")))
            .and_then(Value::as_bool)
            == Some(true);
    if !sounds.is_empty() || !failed || !makes_a_sound(item) {
        return sounds;
    }
    let said = extract_string(as_record(item.get("error")).and_then(|error| error.get("message")))
        .or_else(|| {
            content?
                .as_array()?
                .iter()
                .find_map(|block| extract_string(block.get("text")))
        })
        .unwrap_or_default();
    vec![SessionChatBlock::SoundRef {
        path: None,
        name: None,
        length_ms: None,
        state: None,
        failure: Some(
            said.lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect(),
        ),
    }]
}

/// Takes the sounds out of a tool row into a row of their own, so a folded older turn keeps the
/// player in view and not the call's bare result beside it. The chat does the same with the rows
/// it holds (gx-chat-core `transcript/sounds.rs`, `lift_sounds`), by the same id.
pub(crate) fn split_tool_sounds(message: &mut SessionChatMessage) -> Option<SessionChatMessage> {
    let is_sound = |block: &SessionChatBlock| matches!(block, SessionChatBlock::SoundRef { .. });
    if message.role != SessionChatRole::Tool || !message.blocks.iter().any(is_sound) {
        return None;
    }
    let (sounds, rest) = std::mem::take(&mut message.blocks)
        .into_iter()
        .partition(is_sound);
    message.blocks = rest;
    let mut row = message.clone();
    row.id
        .push_str(ghostex_gx_chat_core::transcript::sounds::SOUNDS_ID_SUFFIX);
    row.role = SessionChatRole::Assistant;
    row.blocks = sounds;
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A result must not be able to send gxserver to this computer, the home network or anywhere
    /// else than OpenAI's file host.
    #[test]
    fn only_openais_file_host_is_ever_asked() {
        for good in [
            "https://sdmntprindiasocentral.oaiusercontent.com/files/x/raw?sig=1",
            "https://files.oaiusercontent.com/a.wav",
        ] {
            assert!(OpenAiAddress::parse(good).is_some(), "{good}");
        }
        for bad in [
            "http://files.oaiusercontent.com/a.wav",
            "https://eviloaiusercontent.com/a.wav",
            "https://oaiusercontent.com.evil.example/a.wav",
            "https://files.oaiusercontent.com@127.0.0.1/a.wav",
            "https://files.oaiusercontent.com:8443/a.wav",
            "https://user:pw@files.oaiusercontent.com/a.wav",
            "https://127.0.0.1/a.wav",
            "https://localhost/a.wav",
            "file:///etc/passwd",
        ] {
            assert!(OpenAiAddress::parse(bad).is_none(), "{bad}");
        }
    }

    /// Made from Codex's own types: the item as its session file holds it, two links per take.
    #[test]
    fn a_codex_sound_is_one_sound_and_its_failure_is_said() {
        let link = |name: &str, mime: &str| {
            json!({ "type": "resource_link", "name": name, "mimeType": mime,
            "uri": format!("https://x.oaiusercontent.com/f/{name}?sig=secret") })
        };
        let mut item = json!({ "type": "McpToolCall", "id": "call_1", "server": "sound",
            "tool": "get_audio_result", "pluginId": "audiogen", "status": "completed",
            "result": { "content": [ link("Rain.wav", "audio/wav"), link("Rain.dat", "application/octet-stream") ] } });
        // The same two links as a function call's output has them: JSON inside a text item.
        let as_text = json!([
            { "type": "input_text", "text": link("Rain.wav", "audio/wav").to_string() },
            { "type": "input_text", "text": link("Rain.dat", "application/octet-stream").to_string() },
        ]);
        let from_item = codex_call_sounds(item.as_object().unwrap(), Some(0));
        let from_output = tool_result_sounds(Some(&as_text), SoundsOf::Codex, Some(0));
        assert_eq!(from_item, from_output);
        let [SessionChatBlock::SoundRef {
            path: Some(path),
            name: Some(name),
            state: Some(state),
            ..
        }] = &from_item[..]
        else {
            panic!("one sound: {from_item:?}");
        };
        assert_eq!((name.as_str(), state.as_str()), ("Rain.wav", "ended"));
        assert!(!path.contains("secret"));

        item["status"] = json!("failed");
        item["result"] = Value::Null;
        item["error"] = json!({ "message": "You have reached your limit for sounds." });
        let failed = codex_call_sounds(item.as_object().unwrap(), Some(0));
        assert!(
            matches!(&failed[..], [SessionChatBlock::SoundRef { path: None, failure: Some(why), .. }]
            if why == "You have reached your limit for sounds.")
        );
    }
}
