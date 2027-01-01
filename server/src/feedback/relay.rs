//! Posting a reviewed feedback issue to the Ghostex feedback relay (`POST {relay}/v1/feedback`),
//! which stores the images and files the issue on GitHub.

use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

use super::attachments::FeedbackAttachment;
use super::draft::{
    github_username, utf16_len, with_reporter, FeedbackClient, FEEDBACK_BODY_MAX_UNITS,
    FEEDBACK_TITLE_MAX_UNITS,
};

/// CDXC:Feedback 2026-10-04 WHY:
/// The relay is the only holder of the GitHub credentials, so every client posts through it, and
/// it is reached from gxserver rather than from each app: the desktop, the web page and later the
/// phone all ask gxserver, which keeps the relay address and its app key in one place and spares
/// the web page a cross-origin request. `GHOSTEX_FEEDBACK_RELAY_URL` points a test at a local mock.
/// SEE-ALSO: the relay's own checkout (`ghostex-feedback-relay`, `src/validate.ts` for the limits
/// mirrored here), apps/desktop/src/app/window/feedback_modal/ (the dialog that drafts and sends),
/// server/src/ghostex_cli/feedback.rs (`ghostex feedback send`, the feedback agent's door).
const FEEDBACK_RELAY_URL: &str = "https://feedback.ghostex.dev";
const FEEDBACK_RELAY_URL_ENV: &str = "GHOSTEX_FEEDBACK_RELAY_URL";
/// Opt-in that lets a test copy post feedback to a local or made-up `GHOSTEX_FEEDBACK_RELAY_URL`
/// (never to the real feedback service).
pub const FEEDBACK_ALLOW_TEST_SEND_ENV: &str = "GHOSTEX_FEEDBACK_ALLOW_TEST_SEND";
/// RPC error code when a test copy is prevented from posting feedback publicly.
pub const TEST_COPY_FEEDBACK_BLOCKED_CODE: &str = "testCopyFeedbackBlocked";
/// The relay's `X-Ghostex-App-Key`. Not a secret: it ships inside every build and only lets the
/// relay turn away generic bots and cut off an old client by removing its key.
const FEEDBACK_RELAY_APP_KEY: &str = "gxfb_300d19442e7005ed9fdda519";
/// Five images of 5 MiB and three 2 MiB files in base64 take about 43 MB; a slow uplink needs
/// minutes for that.
const FEEDBACK_RELAY_TIMEOUT: Duration = Duration::from_secs(170);
const FEEDBACK_RELAY_HEALTH_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) const FEEDBACK_MAX_IMAGES: usize = 5;
pub(super) const FEEDBACK_IMAGE_MAX_BYTES: usize = 5 * 1024 * 1024;

/// Why a post did not go through, and whether the same post may go out again later (outbox.rs).
pub(super) struct RelayFailure {
    /// The sentence the user reads when nothing is kept for later.
    pub(super) message: String,
    pub(super) again: Again,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Again {
    /// Trying again changes nothing: the relay or GitHub refused the text itself.
    Never,
    /// Nothing was posted; it can go out after this many seconds.
    After(u64, Hold),
    /// The answer got lost, so it may have been posted. Only a relay that knows submission ids may
    /// get it again.
    Unsure,
}

/// What a report waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Hold {
    /// Ghostex takes no more reports today.
    DayFull,
    /// This network has sent its share today.
    OwnDayFull,
    /// Too soon after the last one.
    Minute,
    /// The service can't be reached, or it or GitHub has a problem.
    Service,
}

const OFFLINE_RETRY_SECONDS: u64 = 5 * 60;
const SERVICE_RETRY_SECONDS: u64 = 15 * 60;

impl RelayFailure {
    fn never(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            again: Again::Never,
        }
    }

    fn transport(error: &ureq::Error) -> Self {
        Self {
            message: format!(
                "Could not reach the feedback service. Check your internet connection and try again. ({error})"
            ),
            again: if crate::http_agent::never_connected(error) {
                Again::After(OFFLINE_RETRY_SECONDS, Hold::Service)
            } else {
                Again::Unsure
            },
        }
    }

    pub(super) fn unreadable() -> Self {
        Self {
            message: String::from("The feedback service sent an unreadable answer."),
            again: Again::Unsure,
        }
    }
}

impl From<String> for RelayFailure {
    fn from(message: String) -> Self {
        Self::never(message)
    }
}

/// The issue the relay filed (or, for another report of a known crash, commented on).
pub(super) struct FiledIssue {
    pub(super) number: u64,
    pub(super) url: String,
    /// What lets this computer post follow-ups on the issue (`ghostex feedback comment`); a relay
    /// from before follow-ups answers none.
    pub(super) follow_up_token: Option<String>,
}

/// A reviewed issue, ready to post.
pub(super) struct FeedbackSubmission {
    title: String,
    body: String,
    images: Vec<FeedbackImage>,
    attachments: Vec<FeedbackAttachment>,
    client: FeedbackClient,
    /// The issue was gathered and written by the feedback agent (`ghostex feedback send`).
    collected_by_agent: bool,
    /// The sender's GitHub username, sent as the relay's `reporter`.
    reporter: Option<String>,
    /// A crash report's `{ fingerprint, version, location }` (the desktop's crash window).
    crash: Option<Value>,
}

pub(super) struct FeedbackImage {
    name: String,
    content_type: &'static str,
    data_base64: String,
}

impl FeedbackSubmission {
    /// Reads `{ title, body, images: [{ name, dataBase64 }], githubUsername?, reporter?,
    /// collectedByAgent? }` and checks it against the relay's limits, so a rejected send says what
    /// to fix without a round trip. `githubUsername` (`ghostex feedback send`) puts the reporter
    /// line on top of the body when it is not there yet; `reporter` (the pop-up, whose Review step
    /// already showed the line and let the user edit it) leaves the body as it is. Either becomes
    /// the relay's `reporter`.
    ///
    /// CDXC:Feedback 2026-10-16 DECISION:
    /// User: "Let the reporter's own line ping them". The relay keeps the mention of a first line
    /// that is exactly `Reported by @<reporter>` and neutralizes every other one, so every client
    /// sends `reporter` with the username. A relay from before that change ignores the field.
    /// SEE-ALSO: the relay checkout's src/issue.ts (`bodyWithReporter`) and src/validate.ts,
    /// apps/mobile/app/src/feedback/feedbackRelay.ts (the phone's copy of this request).
    pub(super) fn from_params(
        params: &serde_json::Map<String, Value>,
        client: FeedbackClient,
    ) -> Result<Self, String> {
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let title = text("title");
        let added = github_username(&text("githubUsername"))?;
        let body = with_reporter(&text("body"), added.as_deref());
        let reporter = match added {
            Some(name) => Some(name),
            None => github_username(&text("reporter"))?,
        };
        if title.is_empty() {
            return Err(String::from("Add a title for the issue."));
        }
        if utf16_len(&title) > FEEDBACK_TITLE_MAX_UNITS {
            return Err(format!(
                "The title can be at most {FEEDBACK_TITLE_MAX_UNITS} characters."
            ));
        }
        if body.is_empty() {
            return Err(String::from("Add a description for the issue."));
        }
        if utf16_len(&body) > FEEDBACK_BODY_MAX_UNITS {
            return Err(String::from(
                "The description can be at most 20,000 characters.",
            ));
        }
        let images = FeedbackImage::from_params(params)?;
        let attachments = FeedbackAttachment::from_params(params)?;
        let crash = crash_from_params(params)?;
        Ok(Self {
            title,
            body,
            images,
            attachments,
            client,
            collected_by_agent: params
                .get("collectedByAgent")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            reporter,
            crash,
        })
    }

    /// The relay request body.
    pub(super) fn payload(&self) -> Value {
        let mut payload = json!({
            "title": self.title,
            "body": self.body,
            "images": self.images.iter().map(FeedbackImage::to_relay_json).collect::<Vec<_>>(),
            "client": self.client.to_json(),
            "collectedByAgent": self.collected_by_agent,
        });
        if let Some(reporter) = &self.reporter {
            payload["reporter"] = json!(reporter);
        }
        if !self.attachments.is_empty() {
            payload["attachments"] = Value::Array(
                self.attachments
                    .iter()
                    .map(FeedbackAttachment::to_json)
                    .collect(),
            );
        }
        if let Some(crash) = &self.crash {
            payload["crash"] = crash.clone();
        }
        payload
    }

    /// What `send` would post and where, with each image's data replaced by its size, so a dry run
    /// shows the exact issue without filing it.
    pub(super) fn dry_run(&self) -> Value {
        let mut payload = self.payload();
        payload["images"] = Value::Array(
            self.images
                .iter()
                .map(FeedbackImage::dry_run_json)
                .collect(),
        );
        if !self.attachments.is_empty() {
            payload["attachments"] = Value::Array(
                self.attachments
                    .iter()
                    .map(FeedbackAttachment::dry_run_json)
                    .collect(),
            );
        }
        json!({ "dryRun": true, "url": relay_feedback_url(), "payload": payload })
    }

    pub(super) fn title(&self) -> &str {
        &self.title
    }
}

/// Posts an issue's `payload` and returns the issue.
pub(super) fn post_issue(payload: &Value) -> Result<FiledIssue, RelayFailure> {
    if payload["attachments"].is_array() {
        require_relay_feature(
            "attachments",
            "The feedback service can't take attached files yet. Send it without the files, or link them in the description.",
        )?;
    }
    let answer = post_to_relay(&relay_feedback_url(), payload)?;
    let number = answer["issueNumber"].as_u64();
    let url = answer["issueUrl"]
        .as_str()
        .filter(|url| url.starts_with("https://"));
    match (number, url) {
        (Some(number), Some(url)) => Ok(FiledIssue {
            number,
            url: url.to_string(),
            follow_up_token: answer["followUpToken"].as_str().map(str::to_string),
        }),
        _ => Err(RelayFailure::unreadable()),
    }
}

/// Posts `payload` to a relay route and returns its JSON answer, or why it did not go through.
pub(super) fn post_to_relay(url: &str, payload: &Value) -> Result<Value, RelayFailure> {
    if let Some(reason) = feedback_send_blocked_reason() {
        return Err(reason.into());
    }
    let response = crate::http_agent::answering_agent()
        .post(url)
        .header("X-Ghostex-App-Key", FEEDBACK_RELAY_APP_KEY)
        .config()
        .timeout_global(Some(FEEDBACK_RELAY_TIMEOUT))
        .build()
        .send_json(payload);
    match response {
        Ok(response) if response.status().as_u16() >= 400 => {
            let status = response.status().as_u16();
            let retry_after = crate::http_agent::header(&response, "Retry-After")
                .and_then(|value| value.trim().parse::<u64>().ok());
            let answer: Value = crate::http_agent::read_json(response).unwrap_or(Value::Null);
            let error = &answer["error"];
            Err(RelayFailure {
                message: relay_error_message(status, error, retry_after),
                again: again_after_refusal(status, error, retry_after),
            })
        }
        Ok(response) => {
            crate::http_agent::read_json(response).map_err(|_| RelayFailure::unreadable())
        }
        Err(transport) => Err(RelayFailure::transport(&transport)),
    }
}

/// Whether a refused post may go out later. The relay's own trouble (500, or an answer that isn't
/// the relay's) says nothing about whether the issue was filed before it broke.
fn again_after_refusal(status: u16, error: &Value, retry_after: Option<u64>) -> Again {
    let seconds = error["retryAfterSeconds"].as_u64().or(retry_after);
    match (status, error["code"].as_str().unwrap_or_default()) {
        (429, _) | (_, "rate_limited") => {
            let hold = match error["limit"].as_str() {
                Some("daily_global") => Hold::DayFull,
                Some("daily_ip") => Hold::OwnDayFull,
                _ => Hold::Minute,
            };
            Again::After(seconds.unwrap_or(60).max(1), hold)
        }
        (_, "not_configured") => Again::After(SERVICE_RETRY_SECONDS, Hold::Service),
        (_, "github_error") => match error["githubStatus"].as_u64() {
            Some(status) if status == 429 || github_is_rate_limiting(error) => {
                Again::After(SERVICE_RETRY_SECONDS, Hold::Service)
            }
            Some(status) if status < 500 => Again::Never,
            _ => Again::Unsure,
        },
        (500.., _) => Again::Unsure,
        _ => Again::Never,
    }
}

fn github_is_rate_limiting(error: &Value) -> bool {
    let said = error["githubMessage"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    said.contains("rate limit") || said.contains("abuse")
}

/// CDXC:Feedback 2026-12-11 WHY:
/// A relay from before attachments and follow-ups would file the issue and silently drop the
/// files (it ignores unknown fields) or answer 404 for a follow-up, so gxserver asks the relay's
/// health check which `features` it has before sending either, and says so in plain words when it
/// lacks one. Older Ghostex versions never send them, so they keep working with any relay.
pub(super) fn require_relay_feature(feature: &str, missing: &str) -> Result<(), RelayFailure> {
    if relay_has_feature(feature)? {
        Ok(())
    } else {
        Err(RelayFailure::never(missing))
    }
}

/// Asks the relay's health check. It posts nothing, so a failure here is never unsure.
pub(super) fn relay_has_feature(feature: &str) -> Result<bool, RelayFailure> {
    if let Some(reason) = feedback_send_blocked_reason() {
        return Err(reason.into());
    }
    let url = format!("{}/v1/health", relay_base_url());
    let certain = |failure: RelayFailure| RelayFailure {
        again: Again::After(OFFLINE_RETRY_SECONDS, Hold::Service),
        ..failure
    };
    let response = crate::http_agent::answering_agent()
        .get(&url)
        .config()
        .timeout_global(Some(FEEDBACK_RELAY_HEALTH_TIMEOUT))
        .build()
        .call()
        .map_err(|error| certain(RelayFailure::transport(&error)))?;
    let answer: Value =
        crate::http_agent::read_json(response).map_err(|_| certain(RelayFailure::unreadable()))?;
    Ok(answer["features"]
        .as_array()
        .is_some_and(|features| features.iter().any(|item| item.as_str() == Some(feature))))
}

/// CDXC:CrashReports 2026-11-17 WHY:
/// The desktop's crash window sends `crash: { fingerprint, version, location }` with its report, so
/// the relay can file the same crash (same version and place, so the same `gxc-` id) from many
/// people on one issue instead of one issue each. A relay without that support ignores the field
/// and files a new issue, as for any feedback.
/// SEE-ALSO: apps/desktop/src/crash_report/ (the record and its fingerprint), the relay checkout's
/// src/index.ts and src/issue.ts.
fn crash_from_params(params: &serde_json::Map<String, Value>) -> Result<Option<Value>, String> {
    let crash = match params.get("crash") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(crash)) => crash,
        Some(_) => return Err(String::from("crash must be an object.")),
    };
    let text = |key: &str| {
        crash
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
    };
    let fingerprint = text("fingerprint");
    let valid_fingerprint = fingerprint
        .strip_prefix("gxc-")
        .is_some_and(|hex| hex.len() == 12 && hex.chars().all(|c| c.is_ascii_hexdigit()));
    if !valid_fingerprint {
        return Err(String::from("The crash id is not in the expected shape."));
    }
    let version: String = text("version")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".+_-".contains(*c))
        .take(64)
        .collect();
    let location: String = text("location")
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    Ok(Some(json!({
        "fingerprint": fingerprint.to_ascii_lowercase(),
        "version": version,
        "location": location,
    })))
}

/// CDXC:Feedback 2026-12-27 DECISION:
/// User (S793, after a test copy clicked Send report in the crash window and filed public issue #2756): a copy that runs as a test (`GHOSTEX_OWNER_KEYS_STORE=file` with its own absolute `GHOSTEX_HOME`, `ghostex_owner_keys::opted_in_to_file_store`) never posts a crash report, bug report, feedback or follow-up comment publicly.
/// Real installs (normal installs, local dev-signed builds, a moved `GHOSTEX_HOME`, Linux without a keyring, WSL) never set `GHOSTEX_OWNER_KEYS_STORE=file`, so sending stays on for every real user.
/// Testing the send itself from a test copy stays possible only with `GHOSTEX_FEEDBACK_ALLOW_TEST_SEND=1` and `GHOSTEX_FEEDBACK_RELAY_URL` pointing at a local loopback or RFC 2606/6761 reserved test address.
/// SEE-ALSO: server/src/feedback/http.rs, server/src/ghostex_cli/feedback.rs, apps/desktop/src/crash_report/mod.rs, apps/desktop/src/app/window/crash_report_modal.rs.
pub fn feedback_send_blocked_reason() -> Option<String> {
    feedback_send_blocked_reason_for(
        ghostex_owner_keys::opted_in_to_file_store(),
        std::env::var(FEEDBACK_ALLOW_TEST_SEND_ENV).ok().as_deref(),
        std::env::var(FEEDBACK_RELAY_URL_ENV).ok().as_deref(),
    )
}

pub fn feedback_send_blocked_reason_for(
    is_test_copy: bool,
    allow_test_send: Option<&str>,
    relay_url_override: Option<&str>,
) -> Option<String> {
    if !is_test_copy {
        return None;
    }
    let explicitly_allowed = allow_test_send
        .map(str::trim)
        .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    if explicitly_allowed && relay_url_override.is_some_and(is_made_up_relay_url) {
        return None;
    }
    if explicitly_allowed {
        return Some(
            "This is a test copy of Ghostex. Testing feedback sending requires a local or made-up GHOSTEX_FEEDBACK_RELAY_URL."
                .to_string(),
        );
    }
    Some("This is a test copy of Ghostex, so feedback is not posted publicly.".to_string())
}

/// Whether `raw_url` points at a loopback or RFC 2606/6761 reserved test address rather than a
/// real public host such as `feedback.ghostex.dev`.
pub fn is_made_up_relay_url(raw_url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Some(url::Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost"
                || domain.ends_with(".localhost")
                || domain == "test"
                || domain.ends_with(".test")
                || domain == "invalid"
                || domain.ends_with(".invalid")
                || domain == "example"
                || domain.ends_with(".example")
                || matches!(
                    domain.as_str(),
                    "example.com" | "example.net" | "example.org"
                )
                || domain.ends_with(".example.com")
                || domain.ends_with(".example.net")
                || domain.ends_with(".example.org")
        }
        None => false,
    }
}

pub(super) fn relay_base_url() -> String {
    let base = std::env::var(FEEDBACK_RELAY_URL_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| FEEDBACK_RELAY_URL.to_string());
    base.trim().trim_end_matches('/').to_string()
}

fn relay_feedback_url() -> String {
    format!("{}/v1/feedback", relay_base_url())
}

/// What the user reads when the relay refused the issue (its `{ error: { code, message } }`).
/// The relay's own sentence is kept where it says what to fix (a bad image); the rest are its
/// internals, so they get a sentence about what the user can do.
fn relay_error_message(status: u16, error: &Value, retry_after: Option<u64>) -> String {
    let code = error["code"].as_str().unwrap_or_default();
    let message = error["message"].as_str();
    let relay_said = |fallback: &str| {
        format!(
            "The feedback service refused the issue: {}",
            message.unwrap_or(fallback)
        )
    };
    match (status, code) {
        (429, _) | (_, "rate_limited") => rate_limit_message(
            error["limit"].as_str(),
            error["retryAfterSeconds"].as_u64().or(retry_after),
        ),
        (401, _) | (_, "unauthorized") => {
            "This version of Ghostex can no longer send feedback. Update Ghostex and try again."
                .to_string()
        }
        (403, _) | (_, "forbidden") => "That issue's follow-up key doesn't match, so the follow-up was not posted. Follow-ups work only on issues sent from this computer's Ghostex.".to_string(),
        (404, _) | (_, "not_found") => {
            "That issue no longer exists on GitHub, so the follow-up was not posted.".to_string()
        }
        (413, _) | (_, "payload_too_large") => relay_said("an image or file is too large."),
        (415, _) | (_, "unsupported_media_type") => relay_said(
            "only PNG, JPEG and WebP images and .txt, .log, .md, .jsonl, .json and .zip files can be attached.",
        ),
        (_, "invalid_json" | "invalid_request" | "invalid_image" | "invalid_attachment")
        | (400, _) => relay_said("the issue was not in the expected shape."),
        (502, _) | (_, "github_error") => github_refusal_message(error),
        (503, _) | (_, "not_configured") => {
            "The feedback service is not available yet. Please try again later.".to_string()
        }
        _ => format!("The feedback service had a problem (HTTP {status}). Please try again."),
    }
}

/// CDXC:Feedback 2026-10-12 WHY:
/// A refusal used to read only "GitHub did not accept the issue just now", which hid why GitHub said no
/// (the 2026-10-11 Windows report). The relay now retries GitHub's transient failures itself and sends
/// GitHub's own status and message (`githubStatus`, `githubMessage`), so a refusal that reaches the user
/// says what GitHub answered. A relay without those fields still gets the old sentence.
fn github_refusal_message(error: &Value) -> String {
    let status = error["githubStatus"].as_u64();
    let said = error["githubMessage"]
        .as_str()
        .map(str::trim)
        .filter(|said| !said.is_empty());
    match (status, said) {
        (Some(status), Some(said)) => {
            format!("GitHub did not accept the issue (HTTP {status}): {said}")
        }
        (Some(status), None) if status >= 500 => format!(
            "GitHub is having trouble right now (HTTP {status}). Please try again in a few minutes."
        ),
        (Some(status), None) => format!("GitHub did not accept the issue (HTTP {status})."),
        _ => "GitHub did not accept the issue just now. Please try again in a moment.".to_string(),
    }
}

/// CDXC:Feedback 2026-10-04 WHY:
/// The relay caps feedback per minute, per network per day and in total per day, and says which
/// cap was hit (`limit`). A daily cap's wait runs to midnight UTC, so it is told as "tomorrow",
/// never as a raw number of seconds; the per-minute caps (`burst`, `flood`) say how long to wait.
fn rate_limit_message(limit: Option<&str>, retry_after: Option<u64>) -> String {
    match limit {
        Some("daily_ip") => "You've sent the daily maximum of feedback from this network. You can send more tomorrow."
            .to_string(),
        Some("daily_global") => {
            "We've received a lot of feedback today. Please try again tomorrow.".to_string()
        }
        _ => match retry_after {
            Some(seconds) => format!(
                "Too many feedback submissions. Try again in {}.",
                wait_label(seconds)
            ),
            None => "Too many feedback submissions. Please try again in a minute.".to_string(),
        },
    }
}

/// `60 s`, `3 min`, `2 h`: a wait the user can read.
fn wait_label(seconds: u64) -> String {
    if seconds <= 120 {
        format!("{} s", seconds.max(1))
    } else if seconds < 3600 {
        format!("{} min", seconds.div_ceil(60))
    } else {
        format!("{} h", seconds.div_ceil(3600))
    }
}

impl FeedbackImage {
    /// The `images` list of a request: `[{ name, dataBase64 }]`, at most five.
    pub(super) fn from_params(
        params: &serde_json::Map<String, Value>,
    ) -> Result<Vec<Self>, String> {
        let raw_images = match params.get("images") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(images)) => images.clone(),
            Some(_) => return Err(String::from("images must be a list.")),
        };
        if raw_images.len() > FEEDBACK_MAX_IMAGES {
            return Err(format!("Attach at most {FEEDBACK_MAX_IMAGES} images."));
        }
        raw_images
            .iter()
            .enumerate()
            .map(|(index, image)| Self::from_param(index, image))
            .collect()
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    /// The image as the relay takes it.
    pub(super) fn to_relay_json(&self) -> Value {
        json!({
            "name": self.name,
            "contentType": self.content_type,
            "dataBase64": self.data_base64,
        })
    }

    /// What a dry run shows: the image's size instead of its data.
    pub(super) fn dry_run_json(&self) -> Value {
        json!({
            "name": self.name,
            "contentType": self.content_type,
            "bytes": self.data_base64.len() / 4 * 3
                - self.data_base64.bytes().rev().take_while(|b| *b == b'=').count(),
        })
    }

    pub(super) fn extension(&self) -> &'static str {
        match self.content_type {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            _ => "png",
        }
    }

    /// The image file's bytes; `from_param` already checked that they decode.
    pub(super) fn bytes(&self) -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(&self.data_base64)
            .unwrap_or_default()
    }

    /// The relay takes PNG, JPEG and WebP. The type is read from the bytes, not from the caller.
    fn from_param(index: usize, value: &Value) -> Result<Self, String> {
        let number = index + 1;
        let data_base64: String = value["dataBase64"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&data_base64)
            .map_err(|_| format!("Image {number} is not valid base64."))?;
        if bytes.is_empty() {
            return Err(format!("Image {number} is empty."));
        }
        if bytes.len() > FEEDBACK_IMAGE_MAX_BYTES {
            return Err(format!("Image {number} is larger than 5 MB."));
        }
        let (content_type, extension) = sniff_image_type(&bytes)
            .ok_or_else(|| format!("Image {number} is not a PNG, JPEG or WebP image."))?;
        let name = value["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("screenshot-{number}.{extension}"));
        Ok(Self {
            name,
            content_type,
            data_base64,
        })
    }
}

fn sniff_image_type(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some(("image/png", "png"))
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(("image/jpeg", "jpg"))
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_up_relay_url_allows_only_loopback_and_reserved_test_hosts() {
        for allowed in [
            "http://127.0.0.1:8787",
            "https://127.0.0.1:8443/prefix",
            "http://127.1.2.3:9999",
            "http://[::1]:8787",
            "http://localhost:8787",
            "http://mock.localhost:8787",
            "https://feedback.test",
            "https://feedback.invalid",
            "https://feedback.example",
            "https://example.com",
            "https://relay.example.org/v1",
        ] {
            assert!(is_made_up_relay_url(allowed), "expected allowed: {allowed}");
        }

        for rejected in [
            "",
            "   ",
            "https://feedback.ghostex.dev",
            "https://feedback.ghostex.dev/",
            "https://FEEDBACK.GHOSTEX.DEV:443",
            "http://127.0.0.1.feedback.ghostex.dev",
            "http://localhost.feedback.ghostex.dev",
            "http://0.0.0.0:8787",
            "https://github.com/maddada/Ghostex",
            "https://1.1.1.1",
            "file:///tmp/relay",
            "not-a-url",
        ] {
            assert!(
                !is_made_up_relay_url(rejected),
                "expected rejected: {rejected}"
            );
        }
    }

    #[test]
    fn feedback_send_blocked_only_for_test_copies_without_made_up_opt_in() {
        assert_eq!(feedback_send_blocked_reason_for(false, None, None), None);
        assert_eq!(
            feedback_send_blocked_reason_for(false, None, Some("https://feedback.ghostex.dev")),
            None
        );

        // Test copy without opt-in is always blocked, even with a loopback relay override.
        assert!(feedback_send_blocked_reason_for(true, None, None).is_some());
        assert!(
            feedback_send_blocked_reason_for(true, None, Some("http://127.0.0.1:8787")).is_some()
        );

        // Test copy with opt-in stays blocked for default or public relay addresses.
        assert!(feedback_send_blocked_reason_for(true, Some("1"), None).is_some());
        assert!(feedback_send_blocked_reason_for(
            true,
            Some("1"),
            Some("https://feedback.ghostex.dev")
        )
        .is_some());

        // Explicit opt-in plus a made-up/local address is allowed.
        assert_eq!(
            feedback_send_blocked_reason_for(true, Some("1"), Some("http://127.0.0.1:8787")),
            None
        );
        assert_eq!(
            feedback_send_blocked_reason_for(true, Some("true"), Some("https://feedback.test")),
            None
        );
    }
}
