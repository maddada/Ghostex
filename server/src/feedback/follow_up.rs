//! Follow-ups on a feedback issue sent earlier (`ghostex feedback comment`): the relay posts them
//! as a comment on that issue, and only for the sender, who holds the issue's follow-up key.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Map, Value};

use super::attachments::FeedbackAttachment;
use super::draft::{github_username, utf16_len, FeedbackClient, FEEDBACK_BODY_MAX_UNITS};
use super::relay::{
    post_to_relay, relay_base_url, require_relay_feature, FeedbackImage, RelayFailure,
};
use crate::platform::kept_file::read_json_to_change;

/// CDXC:Feedback 2026-12-11 WHY:
/// The relay files every issue as its own GitHub app, so it can't tell who reported one; each
/// filed report answers a random follow-up key instead, and a follow-up on that issue must carry
/// it, so nobody can comment on someone else's issue through the relay (GitHub #1572 asked for
/// follow-ups without `gh`). gxserver keeps the keys of the issues this computer sent in its own
/// state folder (`feedback-follow-ups.json`, readable only by this user), so
/// `ghostex feedback comment --issue <n>` finds the key by itself; `--token` covers a report sent
/// from another computer. Issues sent before the relay answered keys have none and can't be
/// followed up this way.
/// SEE-ALSO: the relay checkout's src/followups.ts and `POST /v1/feedback/:issue/comments`.
const FOLLOW_UP_STORE_FILE: &str = "feedback-follow-ups.json";

static STORE_LOCK: Mutex<()> = Mutex::new(());

fn store_path(state_dir: &Path) -> PathBuf {
    state_dir.join(FOLLOW_UP_STORE_FILE)
}

fn read_store(path: &Path) -> Map<String, Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .map(|value| issues_in(&value))
        .unwrap_or_default()
}

fn issues_in(value: &Value) -> Map<String, Value> {
    value
        .get("issues")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Remembers the follow-up key the relay answered for `issue`. A failure costs only later
/// follow-ups, never the report, so it is logged and not returned.
pub(super) fn remember_follow_up_token(state_dir: &Path, issue: u64, url: &str, token: &str) {
    let _guard = STORE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = store_path(state_dir);
    let mut issues = match read_json_to_change::<Value>(&path) {
        Ok(value) => issues_in(&value),
        Err(error) => {
            eprintln!("Could not save the follow-up key for feedback issue #{issue}: {error}");
            return;
        }
    };
    issues.insert(
        issue.to_string(),
        json!({ "token": token, "url": url, "savedAt": chrono::Utc::now().to_rfc3339() }),
    );
    if let Err(error) = write_private(&path, &json!({ "issues": issues })) {
        eprintln!("Could not save the follow-up key for feedback issue #{issue}: {error}");
    }
}

fn stored_token(state_dir: &Path, issue: u64) -> Option<String> {
    let _guard = STORE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    read_store(&store_path(state_dir))
        .get(&issue.to_string())
        .and_then(|entry| entry["token"].as_str())
        .map(str::to_string)
}

/// Writes through a temporary file, readable and writable only by this user.
fn write_private(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(text.as_bytes())?;
    }
    #[cfg(not(unix))]
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// A follow-up, ready to post.
pub(super) struct FollowUp {
    issue: u64,
    body: String,
    images: Vec<FeedbackImage>,
    attachments: Vec<FeedbackAttachment>,
    client: FeedbackClient,
    collected_by_agent: bool,
    reporter: Option<String>,
    token: String,
}

impl FollowUp {
    /// Reads `{ issue, body, images?, attachments?, githubUsername?, followUpToken?,
    /// collectedByAgent? }`. Without `followUpToken` the key this computer saved for the issue
    /// is used.
    pub(super) fn from_params(
        params: &Map<String, Value>,
        client: FeedbackClient,
        state_dir: &Path,
    ) -> Result<Self, String> {
        let issue = match params.get("issue") {
            Some(Value::Number(number)) => number.as_u64(),
            Some(Value::String(text)) => text.trim().trim_start_matches('#').parse::<u64>().ok(),
            _ => None,
        }
        .filter(|issue| (1..1_000_000_000).contains(issue))
        .ok_or_else(|| String::from("Say which issue to follow up on (its number)."))?;
        let body = params
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if body.is_empty() {
            return Err(String::from("Write the follow-up first."));
        }
        if utf16_len(&body) > FEEDBACK_BODY_MAX_UNITS {
            return Err(String::from(
                "The follow-up can be at most 20,000 characters.",
            ));
        }
        let reporter = github_username(
            params
                .get("githubUsername")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )?;
        let given = params
            .get("followUpToken")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_string);
        let token = match given.or_else(|| stored_token(state_dir, issue)) {
            Some(token) => token,
            None => {
                return Err(format!(
                    "This computer has no follow-up key for issue #{issue}. Follow-ups work on reports sent from this computer's Ghostex since follow-ups arrived; for one sent from another computer, pass the key it printed with --token."
                ))
            }
        };
        Ok(Self {
            issue,
            body,
            images: FeedbackImage::from_params(params)?,
            attachments: FeedbackAttachment::from_params(params)?,
            client,
            collected_by_agent: params
                .get("collectedByAgent")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            reporter,
            token,
        })
    }

    pub(super) fn issue(&self) -> u64 {
        self.issue
    }

    pub(super) fn payload(&self) -> Value {
        let mut payload = json!({
            "followUpToken": self.token,
            "body": self.body,
            "images": self.images.iter().map(FeedbackImage::to_relay_json).collect::<Vec<_>>(),
            "client": self.client.to_json(),
            "collectedByAgent": self.collected_by_agent,
        });
        if !self.attachments.is_empty() {
            payload["attachments"] = Value::Array(
                self.attachments
                    .iter()
                    .map(FeedbackAttachment::to_json)
                    .collect(),
            );
        }
        if let Some(reporter) = &self.reporter {
            payload["reporter"] = json!(reporter);
        }
        payload
    }

    /// The request without the key or the files' data.
    pub(super) fn dry_run(&self) -> Value {
        let mut payload = self.payload();
        payload["followUpToken"] = json!("(saved key)");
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
        json!({ "dryRun": true, "url": comments_url(self.issue), "payload": payload })
    }
}

fn comments_url(issue: u64) -> String {
    format!("{}/v1/feedback/{issue}/comments", relay_base_url())
}

/// Posts a follow-up's `payload` and answers `{ issueNumber, issueUrl, commentUrl }`.
pub(super) fn post_follow_up(issue: u64, payload: &Value) -> Result<Value, RelayFailure> {
    require_relay_feature(
        "followUps",
        "The feedback service can't take follow-ups yet. Please try again after it is updated.",
    )?;
    let answer = post_to_relay(&comments_url(issue), payload)?;
    let issue_url = answer["issueUrl"]
        .as_str()
        .filter(|url| url.starts_with("https://"))
        .ok_or_else(RelayFailure::unreadable)?;
    let comment_url = answer["commentUrl"]
        .as_str()
        .filter(|url| url.starts_with("https://"))
        .unwrap_or(issue_url);
    Ok(json!({
        "issueNumber": issue,
        "issueUrl": issue_url,
        "commentUrl": comment_url,
    }))
}
