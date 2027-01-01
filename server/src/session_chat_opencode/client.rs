//! CDXC:SessionChat 2026-09-25 DECISION:
//! User: OpenCode chat should match Claude Code support in the GPUI chat with the Rust engine.
//! CDXC:AgentProviders 2026-09-25 WHY:
//! OpenCode owns mutable messages and session controls in its shared service, not a JSONL transcript or a per-terminal agent process. Read its authenticated service registration and public API; never infer conversation identity from another client's server process.

use crate::domain::DomainStateError;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Minimum remaining budget before starting another `/message` page in a bounded resumable fetch,
/// avoiding doomed requests right as the chunk deadline expires.
const MIN_PAGE_START_REMAINING: Duration = Duration::from_millis(500);
/// Hard ceiling on pages per conversation fetch (200,000 messages) so a buggy cursor cannot OOM.
const MAX_MESSAGE_PAGES: usize = 1_000;

pub(crate) struct MessagePageProgress {
    pub(crate) messages: Vec<Value>,
    pub(crate) next_cursor: String,
    pub(crate) cursors: std::collections::HashSet<String>,
}

pub(crate) enum MessagesFetch {
    Complete(Vec<Value>),
    Partial {
        progress: MessagePageProgress,
        /// A page could not be read (rather than the time being up after some were), so the
        /// caller should wait before it goes on from here.
        failed: bool,
        error: DomainStateError,
    },
}

fn request_timeout_for(deadline: Option<Instant>) -> Result<Option<Duration>, RequestFailure> {
    let Some(deadline) = deadline else {
        return Ok(None);
    };
    let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
        return Err(error("Timed out reading the OpenCode conversation.").into());
    };
    if remaining.is_zero() {
        return Err(error("Timed out reading the OpenCode conversation.").into());
    }
    Ok(Some(remaining.min(DEFAULT_REQUEST_TIMEOUT)))
}

/// CDXC:Clipboard 2026-11-01 DECISION: User chose to shrink OpenCode images at send to about 7.5 MB raw, after the shared upload accepts up to 32 MiB.
pub(crate) const OPENCODE_IMAGE_TARGET_BYTES: usize = 7_500_000;

pub(crate) fn opencode_image_bytes(
    bytes: Vec<u8>,
) -> Result<(Vec<u8>, &'static str), DomainStateError> {
    if bytes.len() <= OPENCODE_IMAGE_TARGET_BYTES {
        return Ok((bytes, "original"));
    }
    let mut image = image::load_from_memory(&bytes)
        .map_err(|_| error("The attached image could not be decoded for OpenCode."))?;
    let longest = image.width().max(image.height());
    if longest > 6000 {
        let width = (u64::from(image.width()) * 6000 / u64::from(longest)).max(1) as u32;
        let height = (u64::from(image.height()) * 6000 / u64::from(longest)).max(1) as u32;
        image = image.resize_exact(width, height, image::imageops::FilterType::Lanczos3);
    }
    let mut output = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut output), image::ImageFormat::Png)
        .map_err(|_| error("The attached image could not be reduced for OpenCode."))?;
    if output.len() <= OPENCODE_IMAGE_TARGET_BYTES {
        return Ok((output, "png"));
    }
    let rgb = image.to_rgb8();
    for quality in [85, 70, 55, 40] {
        output.clear();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, quality);
        encoder
            .encode(
                &rgb,
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|_| error("The attached image could not be reduced for OpenCode."))?;
        if output.len() <= OPENCODE_IMAGE_TARGET_BYTES {
            return Ok((output, "jpg"));
        }
    }
    Err(error(
        "The attached image could not be reduced below OpenCode's 7.5 MB limit.",
    ))
}

pub(crate) fn error(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "dependencyUnavailable",
        message: message.into(),
    }
}

/// A failed request: the error to report and the HTTP status, set only for a 4xx or 5xx answer.
pub(crate) struct RequestFailure {
    pub(crate) error: DomainStateError,
    pub(crate) status: Option<u16>,
}

impl From<DomainStateError> for RequestFailure {
    fn from(error: DomainStateError) -> Self {
        Self {
            error,
            status: None,
        }
    }
}

pub(crate) fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn state_directory() -> PathBuf {
    state_directory_for(&crate::resume_lookup::home_dir())
}

pub(crate) fn state_directory_for(home: &Path) -> PathBuf {
    ghostex_paths::xdg_dir_for_home(home, "XDG_STATE_HOME", ".local/state").join("opencode")
}

#[derive(Clone)]
pub(crate) struct Client {
    url: String,
    authorization: String,
    agent: ureq::Agent,
}

impl Client {
    pub(crate) fn discover() -> Result<Self, DomainStateError> {
        Self::discover_in(&state_directory())
    }

    pub(crate) fn discover_for_home(home: &Path) -> Result<Self, DomainStateError> {
        Self::discover_in(&state_directory_for(home))
    }

    fn discover_in(state_dir: &Path) -> Result<Self, DomainStateError> {
        let registration: Value = fs::read(state_dir.join("service.json"))
            .ok().and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or_else(|| error("OpenCode's background service is unavailable. Start OpenCode and open a session."))?;
        let url = registration["url"]
            .as_str()
            .ok_or_else(|| error("OpenCode service registration has no URL."))?;
        let parsed = url::Url::parse(url)
            .map_err(|_| error("OpenCode service registration has an invalid URL."))?;
        if parsed.scheme() != "http"
            || !matches!(
                parsed.host_str(),
                Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
            )
        {
            return Err(error(
                "OpenCode service registration must name a local HTTP service.",
            ));
        }
        let password = registration["password"]
            .as_str()
            .ok_or_else(|| error("OpenCode service registration has no credential."))?;
        Ok(Self {
            url: url.trim_end_matches('/').to_string(),
            authorization: format!("Basic {}", STANDARD.encode(format!("opencode:{password}"))),
            agent: crate::http_agent::config()
                .timeout_global(Some(DEFAULT_REQUEST_TIMEOUT))
                .max_redirects(0)
                .build()
                .into(),
        })
    }

    pub(crate) fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, DomainStateError> {
        self.try_request(method, path, body)
            .map_err(|failure| failure.error)
    }

    pub(crate) fn request_until(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        deadline: Option<Instant>,
    ) -> Result<Value, DomainStateError> {
        let timeout = request_timeout_for(deadline).map_err(|failure| failure.error)?;
        self.try_request_with_timeout(method, path, body, timeout)
            .map_err(|failure| failure.error)
    }

    /// [`Self::request`] for a caller that needs the HTTP status of a refusal.
    pub(crate) fn try_request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, RequestFailure> {
        self.try_request_with_timeout(method, path, body, None)
    }

    fn try_request_with_timeout(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        timeout_override: Option<Duration>,
    ) -> Result<Value, RequestFailure> {
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.url))
            .header("Authorization", &self.authorization);
        let timeout = if method == "POST" && path.ends_with("/shell") {
            Some(Duration::from_secs(3600))
        } else {
            timeout_override
        };
        let response = match body {
            Some(body) => self.run(
                request
                    .header("Content-Type", "application/json")
                    .body(body.to_string()),
                timeout,
            ),
            None => self.run(request.body(()), timeout),
        }?;
        if response.status() == 204 {
            return Ok(Value::Null);
        }
        crate::http_agent::read_json(response)
            .map_err(|_| error("OpenCode returned an invalid response.").into())
    }

    /// Sends a request built with a method chosen at run time; `timeout_override` replaces the
    /// default per-request limit (an hour for `/shell`, or the remaining budget of a bounded fetch).
    fn run(
        &self,
        request: Result<ureq::http::Request<impl ureq::AsSendBody>, ureq::http::Error>,
        timeout_override: Option<Duration>,
    ) -> Result<ureq::http::Response<ureq::Body>, RequestFailure> {
        let request = request.map_err(|_| error("Invalid OpenCode request."))?;
        let mut config = self.agent.configure_request(request);
        if let Some(timeout) = timeout_override {
            config = config.timeout_global(Some(timeout));
        }
        self.agent
            .run(config.build())
            .map_err(|failure| match failure {
                ureq::Error::StatusCode(status) => RequestFailure {
                    error: error(format!("OpenCode rejected the request (HTTP {status}).")),
                    status: Some(status),
                },
                _ => error("Could not reach the OpenCode service.").into(),
            })
    }

    /// A request answered for `directory` (`x-opencode-directory`): the service's shells and MCP
    /// servers are per project folder, and without it the service uses its own folder's (a
    /// `DELETE /api/shell/<id>` of another folder's shell then answers 204 and stops nothing).
    pub(crate) fn request_in(
        &self,
        method: &str,
        path: &str,
        directory: &str,
    ) -> Result<Value, DomainStateError> {
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.url))
            .header("Authorization", &self.authorization)
            .header("x-opencode-directory", directory)
            .body(());
        let response = self.run(request, None).map_err(|failure| failure.error)?;
        if response.status() == 204 {
            return Ok(Value::Null);
        }
        crate::http_agent::read_json(response)
            .map_err(|_| error("OpenCode returned an invalid response."))
    }

    /// `/api/event` stays open for as long as the service runs, so it gets no read timeout.
    pub(crate) fn event_stream(
        &self,
    ) -> Result<ureq::http::Response<ureq::Body>, DomainStateError> {
        ureq::Agent::from(
            crate::http_agent::config()
                .timeout_connect(Some(Duration::from_secs(5)))
                .max_redirects(0)
                .build(),
        )
        .get(format!("{}/api/event", self.url))
        .header("Authorization", &self.authorization)
        .header("Accept", "text/event-stream")
        .call()
        .map_err(|_| error("Could not reach the OpenCode service."))
    }

    pub(crate) fn session(
        &self,
        id: &str,
        suffix: &str,
        method: &str,
        body: Option<Value>,
    ) -> Result<Value, DomainStateError> {
        self.try_session(id, suffix, method, body)
            .map_err(|failure| failure.error)
    }

    pub(crate) fn session_until(
        &self,
        id: &str,
        suffix: &str,
        method: &str,
        body: Option<Value>,
        deadline: Option<Instant>,
    ) -> Result<Value, DomainStateError> {
        self.try_session_until(id, suffix, method, body, deadline)
            .map_err(|failure| failure.error)
    }

    pub(crate) fn try_session_until(
        &self,
        id: &str,
        suffix: &str,
        method: &str,
        body: Option<Value>,
        deadline: Option<Instant>,
    ) -> Result<Value, RequestFailure> {
        if !safe_id(id) {
            return Err(error("Invalid OpenCode session ID.").into());
        }
        let timeout = request_timeout_for(deadline)?;
        self.try_request_with_timeout(method, &format!("/api/session/{id}{suffix}"), body, timeout)
    }

    pub(crate) fn try_session(
        &self,
        id: &str,
        suffix: &str,
        method: &str,
        body: Option<Value>,
    ) -> Result<Value, RequestFailure> {
        if !safe_id(id) {
            return Err(error("Invalid OpenCode session ID.").into());
        }
        self.try_request(method, &format!("/api/session/{id}{suffix}"), body)
    }

    /// Whether the service holds conversation `id`; only its "not found" answer reads as no.
    pub(crate) fn exists(&self, id: &str) -> Result<bool, DomainStateError> {
        if !safe_id(id) {
            return Err(error("Invalid OpenCode session ID."));
        }
        let request = ureq::http::Request::builder()
            .method("GET")
            .uri(format!("{}/api/session/{id}", self.url))
            .header("Authorization", &self.authorization)
            .body(())
            .map_err(|_| error("Invalid OpenCode request."))?;
        match self
            .agent
            .run(self.agent.configure_request(request).build())
        {
            Ok(_) => Ok(true),
            Err(ureq::Error::StatusCode(404)) => Ok(false),
            Err(ureq::Error::StatusCode(status)) => Err(error(format!(
                "OpenCode rejected the request (HTTP {status})."
            ))),
            Err(_) => Err(error("Could not reach the OpenCode service.")),
        }
    }

    pub(crate) fn messages(&self, id: &str) -> Result<Vec<Value>, DomainStateError> {
        self.messages_until(id, None)
    }

    /// Reads every page of conversation `id`.
    ///
    /// CDXC:SessionChat 2026-12-30 WHY:
    /// Each page has a 5-second timeout, so a slow 44-page history ran up to 220 seconds with no
    /// overall bound. Background refreshes pass a total `deadline` across pages and keep the
    /// pages read so far (`messages_until_resumable`) so long histories yield to other chats
    /// without discarding progress and still finish in full; interactive sends (`Client::send`)
    /// keep `deadline = None` so long conversations can still send.
    pub(crate) fn messages_until(
        &self,
        id: &str,
        deadline: Option<Instant>,
    ) -> Result<Vec<Value>, DomainStateError> {
        match self.messages_until_resumable(id, deadline, None)? {
            MessagesFetch::Complete(messages) => Ok(messages),
            MessagesFetch::Partial { error, .. } => Err(error),
        }
    }

    /// Reads pages of conversation `id` up to `deadline`, optionally resuming from a prior
    /// [`MessagePageProgress`]. When `deadline` expires or a page gets no answer, returns
    /// [`MessagesFetch::Partial`] so callers can yield to other conversations and finish the
    /// remaining pages later without discarding work.
    pub(crate) fn messages_until_resumable(
        &self,
        id: &str,
        deadline: Option<Instant>,
        resume: Option<MessagePageProgress>,
    ) -> Result<MessagesFetch, DomainStateError> {
        let (mut messages, mut cursors, mut next_cursor, mut query) = match resume {
            Some(progress) => {
                let encoded: String =
                    url::form_urlencoded::byte_serialize(progress.next_cursor.as_bytes()).collect();
                let query = format!("?limit=200&cursor={encoded}");
                (
                    progress.messages,
                    progress.cursors,
                    Some(progress.next_cursor),
                    query,
                )
            }
            None => (
                Vec::new(),
                std::collections::HashSet::new(),
                None,
                "?limit=200&order=asc".to_string(),
            ),
        };
        let mut pages_added = 0usize;
        loop {
            if cursors.len() >= MAX_MESSAGE_PAGES {
                return Err(error(
                    "OpenCode conversation exceeded the maximum page limit.",
                ));
            }
            if let Some(deadline) = deadline {
                let remaining = deadline
                    .checked_duration_since(Instant::now())
                    .unwrap_or_default();
                if pages_added > 0 && remaining < MIN_PAGE_START_REMAINING {
                    if let Some(next) = next_cursor {
                        return Ok(MessagesFetch::Partial {
                            progress: MessagePageProgress {
                                messages,
                                next_cursor: next,
                                cursors,
                            },
                            failed: false,
                            error: error("Timed out reading the OpenCode conversation."),
                        });
                    }
                }
            }
            let page = match self.try_session_until(
                id,
                &format!("/message{query}"),
                "GET",
                None,
                deadline,
            ) {
                Ok(page) => page,
                Err(failure) => {
                    let deadline_reached = deadline.is_some_and(|d| Instant::now() >= d);
                    // Without an answer from OpenCode nothing says the pages read are wrong.
                    if failure.status.is_none() {
                        if let Some(next) = next_cursor {
                            return Ok(MessagesFetch::Partial {
                                progress: MessagePageProgress {
                                    messages,
                                    next_cursor: next,
                                    cursors,
                                },
                                failed: !deadline_reached || pages_added == 0,
                                error: failure.error,
                            });
                        }
                    }
                    return Err(failure.error);
                }
            };
            let rows = page["data"]
                .as_array()
                .ok_or_else(|| error("OpenCode returned an invalid message page."))?;
            messages.extend(rows.iter().cloned());
            pages_added += 1;
            let Some(next) = page["cursor"]["next"].as_str() else {
                break;
            };
            if !cursors.insert(next.to_string()) {
                return Err(error("OpenCode repeated a message pagination cursor."));
            }
            let encoded: String = url::form_urlencoded::byte_serialize(next.as_bytes()).collect();
            next_cursor = Some(next.to_string());
            query = format!("?limit=200&cursor={encoded}");
        }
        Ok(MessagesFetch::Complete(messages))
    }

    pub(crate) fn send(
        &self,
        id: &str,
        text: &str,
        image_paths: &[String],
        message_id: Option<&str>,
    ) -> Result<(), DomainStateError> {
        let pending = super::snapshot(id)?;
        if !pending.permissions.is_empty() || !pending.forms.is_empty() {
            return Err(error(
                "Answer the pending OpenCode prompt before sending another message.",
            ));
        }
        let mut files = Vec::new();
        let mut paths = image_paths.to_vec();
        for path in super::attachments::image_references(text) {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        for path in &paths {
            let path = std::path::Path::new(path);
            let mime = match path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str()
            {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "gif" => "image/gif",
                "bmp" | "tif" | "tiff" => "image/png",
                _ => {
                    return Err(error(
                        "OpenCode image attachments must be PNG, JPEG, WebP, or GIF.",
                    ));
                }
            };
            let bytes =
                fs::read(path).map_err(|_| error("An attached image could not be read."))?;
            let (bytes, encoding) = if matches!(
                path.extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "bmp" | "tif" | "tiff"
            ) {
                let image = image::load_from_memory(&bytes)
                    .map_err(|_| error("The attached image could not be decoded for OpenCode."))?;
                let mut png = Vec::new();
                image
                    .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
                    .map_err(|_| {
                        error("The attached image could not be converted for OpenCode.")
                    })?;
                opencode_image_bytes(png)?
            } else {
                opencode_image_bytes(bytes)?
            };
            let mime = match encoding {
                "png" => "image/png",
                "jpg" => "image/jpeg",
                _ => mime,
            };
            let data = STANDARD.encode(bytes);
            files.push(json!({"uri": format!("data:{mime};base64,{data}"), "name": path.file_name().and_then(|s| s.to_str())}));
        }
        if let Some(command) = text.strip_prefix('!') {
            if command.trim().is_empty() {
                return Err(error("Enter a shell command after !."));
            }
            self.start_shell(id, command.trim_start(), message_id)?;
        } else if let Some((command, argument)) =
            crate::session_chat_local_command::parse_session_chat_local_command(text)
        {
            let name = command.trim_start_matches('/');
            match name {
                "compact" => {
                    self.session(id, "/compact", "POST", Some(json!({})))?;
                }
                "model" => {
                    if argument.trim().is_empty() {
                        return Err(error(
                            "Choose a model from the chat model picker, or use /model provider/model.",
                        ));
                    }
                    // `/model provider/model [variant]`: a new Terminal-based chat's start model
                    // arrives this way (`controls::start_model_line`), and so does a coordinator
                    // thread's on a connected computer (`coordinators::coordinator_model_line`);
                    // on this computer they go as a deferred model pick.
                    let mut words = argument.split_whitespace();
                    let model = words.next().unwrap_or_default();
                    let variant = words.next().unwrap_or_default();
                    if words.next().is_some() {
                        return Err(error(
                            "Use /model provider/model, then optionally a variant.",
                        ));
                    }
                    super::select(
                        id,
                        json!({"model":model,"effort":variant,"scope":"session"})
                            .as_object()
                            .unwrap(),
                    )?;
                }
                "agent" => {
                    if argument.trim().is_empty() {
                        return Err(error(
                            "Choose Build or Plan from the chat options, or use /agent followed by an agent name.",
                        ));
                    }
                    self.session(id, "/agent", "POST", Some(json!({"agent":argument.trim()})))?;
                }
                _ => {
                    self.session(
                        id,
                        "/command",
                        "POST",
                        Some(json!({"name":name,"text":argument,"files":files})),
                    )?;
                }
            }
        } else {
            let mut prompt = json!({"text": text, "files": files});
            if let Some(id) = message_id {
                prompt["id"] = json!(id);
            }
            self.session(id, "/prompt", "POST", Some(prompt))?;
        }
        Ok(())
    }

    /// The shell endpoint waits for completion; chat acknowledges its durable start instead.
    fn start_shell(
        &self,
        id: &str,
        command: &str,
        message_id: Option<&str>,
    ) -> Result<(), DomainStateError> {
        let message_id = message_id
            .map(str::to_string)
            .unwrap_or_else(|| format!("msg_gx_{}", uuid::Uuid::new_v4().simple()));
        if self.messages(id)?.iter().any(|row| row["id"] == message_id) {
            return Ok(());
        }
        let client = self.clone();
        let session = id.to_string();
        let body = json!({"id":message_id,"command":command});
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(client.session(&session, "/shell", "POST", Some(body)));
        });
        let started = std::time::Instant::now();
        loop {
            if let Ok(result) = rx.try_recv() {
                return result.map(|_| ());
            }
            let page = self.session(id, "/message?limit=50&order=desc", "GET", None)?;
            if page["data"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["id"] == message_id))
            {
                return Ok(());
            }
            if started.elapsed() > Duration::from_secs(10) {
                return Err(error(
                    "OpenCode has not confirmed the shell command. Check the chat before you send it again.",
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

pub(crate) fn session_id(session: &Value) -> Result<String, DomainStateError> {
    crate::server::read_runtime_text(session, "agentSessionId")
        .filter(|id| safe_id(id))
        .ok_or_else(|| error("OpenCode is still starting. Send again in a moment."))
}
