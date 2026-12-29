//! Jira Cloud's REST API (v3): the sign-in check, project keys, issue reads and searches, behind
//! TTL caches the presentation projection only reads. Every call goes to the one site a
//! workspace saved, over HTTPS, without following redirects.
//!
//! CDXC:WorkMode 2026-11-28 DECISION:
//! The repository owner picked Jira Cloud only for the first version, signed in on each workspace with one row (Site, Email, API token, one Save), Jira as a third short segment of the Primary tracker picker (Linear | GitHub | Jira), and Create ticket opening Jira's own Create page instead of a Ghostex dialog.
//!
//! CDXC:WorkMode 2026-11-28 WHY:
//! The API token is a password to the user's whole Jira account, so it is sent only to the site it was saved with: the site must be a `<name>.atlassian.net` host (no IP address, no port, no path, no plain `http`), every URL is built from that host and fixed paths, the agent refuses plain `http` and follows no redirect, and it uses no proxy. The token lives in the owner-only credentials file next to the Linear keys, is never written to a log or an error, and no route sends it back (`JiraCredential` prints as `••••`).

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;

use super::*;

/// `workspaceJira.<workspaceId>`: one workspace's site, email, API token and the account they
/// signed in as. The default workspace keeps its own entry under its id.
pub(crate) const JIRA_CREDENTIALS_KEY: &str = "workspaceJira";
const JIRA_TIMEOUT: Duration = Duration::from_secs(15);
const JIRA_ISSUE_TTL: Duration = Duration::from_secs(120);
const JIRA_MISSING_ISSUE_TTL: Duration = Duration::from_secs(10 * 60);
const JIRA_PROJECT_KEYS_TTL: Duration = Duration::from_secs(60 * 60);
const JIRA_FEED_TTL: Duration = Duration::from_secs(90);
/// After a refused or failed call a credential is left alone for this long.
const JIRA_FAILURE_BACKOFF: Duration = Duration::from_secs(5 * 60);
/// Requests one background pass may send to Jira.
pub(crate) const MAX_JIRA_REQUESTS_PER_PASS: usize = 6;
/// Rows each of the Issues view's two Jira searches returns.
const JIRA_LIST_LIMIT: usize = 100;
const JIRA_LIST_FIELDS: &str = "summary,status,assignee,labels,project,updated";

/// One workspace's Jira sign-in. Its token never prints (`Debug`) and never leaves this module
/// except as the request's `Authorization` header to `site`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct JiraCredential {
    /// The checked host, `acme.atlassian.net`.
    pub(crate) site: String,
    pub(crate) email: String,
    token: String,
    /// Who the token signed in as, saved by the check: the display name and the account id that
    /// tells "Assigned to me".
    pub(crate) account_name: Option<String>,
    pub(crate) account_id: Option<String>,
}

impl std::fmt::Debug for JiraCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JiraCredential")
            .field("site", &self.site)
            .field("token", &"••••")
            .finish()
    }
}

impl JiraCredential {
    /// A credential to check before it is saved.
    pub(crate) fn new(site: &str, email: &str, token: &str) -> Result<Self, String> {
        let email = email.trim();
        if email.is_empty() || !email.contains('@') {
            return Err("Enter the email you sign in to Jira with.".to_string());
        }
        let token = token.trim();
        if token.is_empty() {
            return Err("Enter a Jira API token.".to_string());
        }
        Ok(Self {
            site: normalize_jira_site(site)?,
            email: email.to_string(),
            token: token.to_string(),
            account_name: None,
            account_id: None,
        })
    }

    /// A saved entry, checked again as it is read, so a hand-edited file can't point the token
    /// at another host.
    pub(crate) fn from_entry(entry: &Value) -> Option<Self> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str);
        let mut credential = Self::new(text("site")?, text("email")?, text("apiToken")?).ok()?;
        credential.account_name = text("accountName").map(str::to_string);
        credential.account_id = text("accountId").map(str::to_string);
        Some(credential)
    }

    pub(crate) fn to_entry(&self) -> Value {
        json!({
            "site": self.site,
            "email": self.email,
            "apiToken": self.token,
            "accountName": self.account_name,
            "accountId": self.account_id,
        })
    }

    /// Names the credential in the caches without keeping its token.
    pub(crate) fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        (&self.site, &self.email, &self.token).hash(&mut hasher);
        hasher.finish()
    }

    fn authorization(&self) -> String {
        format!(
            "Basic {}",
            STANDARD.encode(format!("{}:{}", self.email, self.token))
        )
    }
}

/// `https://acme.atlassian.net/jira/…`, `acme.atlassian.net` → `acme.atlassian.net`. Only a Jira
/// Cloud host is taken (CDXC:WorkMode 2026-11-28 at the top of this file).
pub(crate) fn normalize_jira_site(text: &str) -> Result<String, String> {
    const ONLY_CLOUD: &str = "Enter your Jira Cloud site, like acme.atlassian.net.";
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("http://") {
        return Err("Jira sites use https. Enter it like acme.atlassian.net.".to_string());
    }
    let rest = lower.strip_prefix("https://").unwrap_or(&lower);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let name = host.strip_suffix(".atlassian.net").ok_or(ONLY_CLOUD)?;
    let valid = !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        return Err(ONLY_CLOUD.to_string());
    }
    Ok(host.to_string())
}

/// `acm-12` → `ACM-12`; anything that is not `<project key>-<number>` → `None`. Jira's keys start
/// with a letter and hold letters, digits and underscores.
pub(crate) fn normalize_jira_key(text: &str) -> Option<String> {
    let (key, number) = text.trim().rsplit_once('-')?;
    let valid = !key.is_empty()
        && key.len() <= 30
        && key.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !number.is_empty()
        && number.len() <= 12
        && number.chars().all(|c| c.is_ascii_digit());
    valid.then(|| format!("{}-{}", key.to_ascii_uppercase(), number))
}

pub(crate) fn jira_browse_url(site: &str, key: &str) -> String {
    format!("https://{site}/browse/{key}")
}

/// Jira's own Create issue page, which Create ticket opens.
pub(crate) fn jira_create_url(site: &str) -> String {
    format!("https://{site}/secure/CreateIssue!default.jspa")
}

/// The credential a workspace's projects use; `None` = the default workspace.
pub(crate) fn jira_credential(
    paths: &GxserverPaths,
    workspace_id: Option<&str>,
) -> Option<JiraCredential> {
    WorkCredentials::new(paths).jira_credential(workspace_id)
}

/// Saves (or, with `None`, removes) one workspace's Jira sign-in.
pub(crate) fn store_jira_credential(
    paths: &GxserverPaths,
    workspace_id: &str,
    credential: Option<&JiraCredential>,
) -> std::io::Result<()> {
    mutate_credentials(paths, |credentials| {
        let mut entries = credentials
            .get(JIRA_CREDENTIALS_KEY)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        match credential {
            Some(credential) => {
                entries.insert(workspace_id.to_string(), credential.to_entry());
            }
            None => {
                entries.remove(workspace_id);
            }
        }
        credentials.insert(JIRA_CREDENTIALS_KEY.to_string(), Value::Object(entries));
    })
}

/// Which workspaces have a Jira sign-in, with the site, email and account each one shows; never
/// the token.
pub(crate) fn jira_credential_summary(paths: &GxserverPaths) -> Value {
    let credentials = read_credentials(paths);
    let workspaces: Map<String, Value> = credentials
        .get(JIRA_CREDENTIALS_KEY)
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(workspace_id, entry)| {
            let credential = JiraCredential::from_entry(entry)?;
            Some((
                workspace_id.clone(),
                json!({
                    "site": credential.site,
                    "email": credential.email,
                    "accountName": credential.account_name,
                }),
            ))
        })
        .collect();
    json!({ "workspaces": workspaces })
}

/// The workspace a project's Jira calls use: its own, else the default one.
pub(crate) fn jira_workspace_id(workspace_id: Option<&str>) -> &str {
    workspace_id
        .filter(|id| !id.trim().is_empty())
        .unwrap_or(crate::workspaces::DEFAULT_WORKSPACE_ID)
}

/// One Jira issue as the searches and reads return it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JiraIssue {
    pub(crate) key: String,
    pub(crate) summary: Option<String>,
    pub(crate) status_name: Option<String>,
    /// `new`, `indeterminate` or `done`.
    pub(crate) status_category: Option<String>,
    pub(crate) assignee_name: Option<String>,
    pub(crate) assignee_avatar: Option<String>,
    pub(crate) assignee_id: Option<String>,
    pub(crate) labels: Vec<String>,
    pub(crate) project_key: Option<String>,
    pub(crate) project_name: Option<String>,
    pub(crate) updated: Option<String>,
}

pub(crate) fn parse_jira_issue(issue: &Value) -> Option<JiraIssue> {
    let key = normalize_jira_key(issue.get("key")?.as_str()?)?;
    let fields = issue.get("fields").cloned().unwrap_or(Value::Null);
    let text = |pointer: &str| {
        fields
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    Some(JiraIssue {
        key,
        summary: text("/summary"),
        status_name: text("/status/name"),
        status_category: text("/status/statusCategory/key"),
        assignee_name: text("/assignee/displayName"),
        assignee_avatar: text("/assignee/avatarUrls/48x48"),
        assignee_id: text("/assignee/accountId"),
        labels: fields
            .get("labels")
            .and_then(Value::as_array)
            .map(|labels| {
                labels
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        project_key: text("/project/key"),
        project_name: text("/project/name"),
        updated: text("/updated"),
    })
}

/// The Issues view's group and Jira's own name for an issue's status.
pub(crate) fn jira_status(category: Option<&str>, name: Option<&str>) -> WorkItemStatus {
    let name = name.unwrap_or("Open").to_string();
    let in_review = name.to_ascii_lowercase().contains("review");
    let group = match category {
        Some("indeterminate") if in_review => "review",
        Some("indeterminate") => "progress",
        Some("done") => "done",
        _ => "todo",
    };
    WorkItemStatus { group, name }
}

/// Why a call to Jira gave nothing usable; each message is fit to show a person and names no
/// credential.
#[derive(Debug, PartialEq)]
pub(crate) enum JiraError {
    /// Jira says there is no such issue (or the account can't see it).
    NotFound,
    Failed(String),
}

impl JiraError {
    pub(crate) fn message(self, what: &str) -> String {
        match self {
            Self::NotFound => format!("Jira has no {what} this account can see."),
            Self::Failed(message) => message,
        }
    }
}

/// One agent for every Jira call: HTTPS only, no redirects, no proxy (CDXC:WorkMode 2026-11-28 at
/// the top of this file).
fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        crate::http_agent::config()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(JIRA_TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into()
    })
}

/// One call to the credential's own site. `path` is a fixed API path with only checked keys in
/// it.
fn jira_call(
    credential: &JiraCredential,
    path: &str,
    body: Option<Value>,
) -> Result<Value, JiraError> {
    let url = format!("https://{}{path}", credential.site);
    let authorization = credential.authorization();
    let response = match body {
        Some(body) => agent()
            .post(&url)
            .header("Authorization", &authorization)
            .header("Accept", "application/json")
            .send_json(body),
        None => agent()
            .get(&url)
            .header("Authorization", &authorization)
            .header("Accept", "application/json")
            .call(),
    };
    let response = response
        .map_err(|_| JiraError::Failed(format!("Could not reach Jira at {}.", credential.site)))?;
    match response.status().as_u16() {
        200..=299 => crate::http_agent::read_json(response)
            .map_err(|_| JiraError::Failed("Jira sent an answer Ghostex can't read.".to_string())),
        401 | 403 => Err(JiraError::Failed(
            "Jira did not accept this email and API token.".to_string(),
        )),
        404 => Err(JiraError::NotFound),
        300..=399 => Err(JiraError::Failed(format!(
            "{} sent Ghostex somewhere else. Check the Jira site.",
            credential.site
        ))),
        429 => Err(JiraError::Failed(
            "Jira asked Ghostex to slow down. It tries again in a few minutes.".to_string(),
        )),
        code => Err(JiraError::Failed(format!(
            "Jira answered with HTTP {code}."
        ))),
    }
}

/// Checks a credential before it is saved: who it signs in as.
pub(crate) fn check_jira_credential(credential: &JiraCredential) -> Result<JiraCredential, String> {
    let me = jira_call(credential, "/rest/api/3/myself", None).map_err(|error| match error {
        JiraError::NotFound => format!("{} is not a Jira site.", credential.site),
        JiraError::Failed(message) => message,
    })?;
    let mut checked = credential.clone();
    checked.account_name = me
        .get("displayName")
        .and_then(Value::as_str)
        .map(str::to_string);
    checked.account_id = me
        .get("accountId")
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(checked)
}

/// Up to 300 project keys the account can see.
fn fetch_jira_project_keys(credential: &JiraCredential) -> Result<Vec<String>, JiraError> {
    let mut keys = Vec::new();
    for page in 0..3 {
        let answer = jira_call(
            credential,
            &format!(
                "/rest/api/3/project/search?maxResults=100&startAt={}",
                page * 100
            ),
            None,
        )?;
        let values = answer
            .get("values")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        keys.extend(
            values
                .iter()
                .filter_map(|project| project.get("key").and_then(Value::as_str))
                .filter(|key| normalize_jira_key(&format!("{key}-1")).is_some())
                .map(str::to_ascii_uppercase),
        );
        if answer.get("isLast").and_then(Value::as_bool) != Some(false) {
            break;
        }
    }
    Ok(keys)
}

/// One JQL search's issues.
fn search_jira_issues(
    credential: &JiraCredential,
    jql: &str,
    limit: usize,
) -> Result<Vec<JiraIssue>, JiraError> {
    let answer = jira_call(
        credential,
        "/rest/api/3/search/jql",
        Some(json!({
            "jql": jql,
            "maxResults": limit,
            "fields": JIRA_LIST_FIELDS.split(',').collect::<Vec<_>>(),
        })),
    )?;
    Ok(answer
        .get("issues")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(parse_jira_issue)
        .collect())
}

/// One issue with the fields named, as Jira returns it.
pub(crate) fn fetch_jira_issue(
    credential: &JiraCredential,
    key: &str,
    fields: &str,
) -> Result<Value, JiraError> {
    let key = normalize_jira_key(key).ok_or(JiraError::NotFound)?;
    jira_call(
        credential,
        &format!("/rest/api/3/issue/{key}?fields={fields}"),
        None,
    )
}

struct Cached<T> {
    value: T,
    fetched_at: Instant,
}

#[derive(Default)]
struct JiraCache {
    project_keys: HashMap<u64, Cached<Vec<String>>>,
    failed_at: HashMap<u64, Instant>,
    /// `None` = Jira said there is no such issue.
    issues: HashMap<(u64, String), Cached<Option<JiraIssue>>>,
    feeds: HashMap<(u64, String), Cached<Result<Vec<JiraIssue>, String>>>,
    /// Which workspace, credential and site each project's Jira calls use, refreshed by the
    /// background pass so the projection never reads the credentials file.
    projects: HashMap<String, ProjectJira>,
}

fn cache() -> &'static Mutex<JiraCache> {
    static CACHE: OnceLock<Mutex<JiraCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(JiraCache::default()))
}

fn in_backoff(cache: &JiraCache, fingerprint: u64) -> bool {
    cache
        .failed_at
        .get(&fingerprint)
        .is_some_and(|failed_at| failed_at.elapsed() < JIRA_FAILURE_BACKOFF)
}

fn note_failure(fingerprint: u64, error: &JiraError) {
    if matches!(error, JiraError::Failed(_)) {
        if let Ok(mut cache) = cache().lock() {
            cache.failed_at.insert(fingerprint, Instant::now());
        }
    }
}

/// The Jira sign-in a project uses, as the background pass last found it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProjectJira {
    /// The workspace the project is in (a worktree follows its parent checkout), whose sign-in it
    /// uses.
    pub(crate) workspace_id: String,
    pub(crate) fingerprint: u64,
    pub(crate) site: String,
}

/// Remembers which workspace's sign-in a project uses, for the projection.
pub(crate) fn remember_project_jira(
    project_id: &str,
    workspace_id: &str,
    credential: Option<&JiraCredential>,
) {
    if let Ok(mut cache) = cache().lock() {
        match credential {
            Some(credential) => {
                cache.projects.insert(
                    project_id.to_string(),
                    ProjectJira {
                        workspace_id: workspace_id.to_string(),
                        fingerprint: credential.fingerprint(),
                        site: credential.site.clone(),
                    },
                );
            }
            None => {
                cache.projects.remove(project_id);
            }
        }
        super::note_presentation_changed();
    }
}

/// The sign-in the background pass found for a project.
pub(crate) fn project_jira(project_id: &str) -> Option<ProjectJira> {
    cache().lock().ok()?.projects.get(project_id).cloned()
}

/// The project keys a credential sees, as last read.
pub(crate) fn cached_jira_project_keys(fingerprint: u64) -> Option<Vec<String>> {
    let cache = cache().lock().ok()?;
    cache
        .project_keys
        .get(&fingerprint)
        .map(|cached| cached.value.clone())
}

/// Reads a credential's project keys when stale. Whether a request was sent.
pub(crate) fn refresh_jira_project_keys(credential: &JiraCredential) -> bool {
    let fingerprint = credential.fingerprint();
    {
        let Ok(cache) = cache().lock() else {
            return false;
        };
        let fresh = cache
            .project_keys
            .get(&fingerprint)
            .is_some_and(|cached| cached.fetched_at.elapsed() < JIRA_PROJECT_KEYS_TTL);
        if fresh || in_backoff(&cache, fingerprint) {
            return false;
        }
    }
    match fetch_jira_project_keys(credential) {
        Ok(keys) => {
            if let Ok(mut cache) = cache().lock() {
                cache.project_keys.insert(
                    fingerprint,
                    Cached {
                        value: keys,
                        fetched_at: Instant::now(),
                    },
                );
                super::note_presentation_changed();
            }
        }
        Err(error) => note_failure(fingerprint, &error),
    }
    true
}

/// What the caches know about one issue: `None` = never read, `Some(None)` = not found.
pub(crate) fn cached_jira_issue(fingerprint: u64, key: &str) -> Option<Option<JiraIssue>> {
    let cache = cache().lock().ok()?;
    cache
        .issues
        .get(&(fingerprint, key.to_string()))
        .map(|cached| cached.value.clone())
}

fn remember_jira_issue(fingerprint: u64, key: &str, issue: Option<JiraIssue>) {
    if let Ok(mut cache) = cache().lock() {
        cache.issues.insert(
            (fingerprint, key.to_string()),
            Cached {
                value: issue,
                fetched_at: Instant::now(),
            },
        );
        super::note_presentation_changed();
    }
}

/// Reads the stale ones of these issues, one request each, within `budget`. The requests sent.
pub(crate) fn refresh_jira_issues(
    credential: &JiraCredential,
    keys: &[String],
    budget: usize,
) -> usize {
    let fingerprint = credential.fingerprint();
    let stale: Vec<String> = {
        let Ok(cache) = cache().lock() else {
            return 0;
        };
        if in_backoff(&cache, fingerprint) {
            return 0;
        }
        let mut seen = BTreeSet::new();
        keys.iter()
            .filter(|key| seen.insert((*key).clone()))
            .filter(|key| {
                cache
                    .issues
                    .get(&(fingerprint, (*key).clone()))
                    .is_none_or(|cached| {
                        let ttl = if cached.value.is_some() {
                            JIRA_ISSUE_TTL
                        } else {
                            JIRA_MISSING_ISSUE_TTL
                        };
                        cached.fetched_at.elapsed() >= ttl
                    })
            })
            .take(budget)
            .cloned()
            .collect()
    };
    for key in &stale {
        match fetch_jira_issue(credential, key, JIRA_LIST_FIELDS) {
            Ok(answer) => remember_jira_issue(fingerprint, key, parse_jira_issue(&answer)),
            Err(JiraError::NotFound) => remember_jira_issue(fingerprint, key, None),
            Err(error) => {
                note_failure(fingerprint, &error);
                break;
            }
        }
    }
    stale.len()
}

/// What one credential is asked for on the Issues view: the account's open issues, plus the open
/// issues of these projects (the ones its workspaces' sessions link to).
#[derive(Clone, Debug)]
pub(crate) struct JiraFeedRequest {
    pub(crate) credential: JiraCredential,
    pub(crate) project_keys: BTreeSet<String>,
}

impl JiraFeedRequest {
    fn cache_key(&self) -> (u64, String) {
        (
            self.credential.fingerprint(),
            self.project_keys
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(","),
        )
    }
}

pub(crate) fn jira_feeds_stale(requests: &[JiraFeedRequest]) -> bool {
    let Ok(cache) = cache().lock() else {
        return false;
    };
    requests.iter().any(|request| {
        cache
            .feeds
            .get(&request.cache_key())
            .is_none_or(|cached| cached.fetched_at.elapsed() >= JIRA_FEED_TTL)
    })
}

pub(crate) fn cached_jira_feed(
    request: &JiraFeedRequest,
) -> Option<Result<Vec<JiraIssue>, String>> {
    let cache = cache().lock().ok()?;
    cache
        .feeds
        .get(&request.cache_key())
        .map(|cached| cached.value.clone())
}

/// Fetches the stale feeds (every one with `force`), one thread per credential. Blocking.
pub(crate) fn refresh_jira_feeds(requests: &[JiraFeedRequest], force: bool) {
    let stale: Vec<&JiraFeedRequest> = {
        let Ok(cache) = cache().lock() else {
            return;
        };
        requests
            .iter()
            .filter(|request| {
                force
                    || cache
                        .feeds
                        .get(&request.cache_key())
                        .is_none_or(|cached| cached.fetched_at.elapsed() >= JIRA_FEED_TTL)
            })
            .collect()
    };
    std::thread::scope(|scope| {
        for request in stale {
            scope.spawn(move || {
                let value = fetch_jira_feed(request);
                if let Ok(mut cache) = cache().lock() {
                    cache.feeds.insert(
                        request.cache_key(),
                        Cached {
                            value,
                            fetched_at: Instant::now(),
                        },
                    );
                }
            });
        }
    });
}

/// The account's open issues, then the open issues of the linked projects, each search with its
/// own limit and merged without repeats, so a busy project never pushes the user's own issues
/// out (the reason Linear's feed asks twice, CDXC:WorkMode 2026-10-10 in feeds.rs).
fn fetch_jira_feed(request: &JiraFeedRequest) -> Result<Vec<JiraIssue>, String> {
    const OPEN: &str = "statusCategory != Done";
    let mut issues = search_jira_issues(
        &request.credential,
        &format!("assignee = currentUser() AND {OPEN} ORDER BY updated DESC"),
        JIRA_LIST_LIMIT,
    )
    .map_err(|error| error.message("search"))?;
    if !request.project_keys.is_empty() {
        let projects = request
            .project_keys
            .iter()
            .map(|key| format!("\"{key}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let more = search_jira_issues(
            &request.credential,
            &format!("project in ({projects}) AND {OPEN} ORDER BY updated DESC"),
            JIRA_LIST_LIMIT,
        )
        .map_err(|error| error.message("search"))?;
        for issue in more {
            if !issues.iter().any(|known| known.key == issue.key) {
                issues.push(issue);
            }
        }
    }
    Ok(issues)
}

/// The details page's Jira issue: its fields, its description and up to `MAX_COMMENTS` comments,
/// as plain text.
pub(crate) fn fetch_jira_issue_detail(
    credential: &JiraCredential,
    key: &str,
) -> Result<Value, String> {
    let answer = fetch_jira_issue(
        credential,
        key,
        "summary,status,assignee,reporter,labels,project,updated,created,priority,description,comment",
    )
    .map_err(|error| error.message(&format!("issue {key}")))?;
    let issue = parse_jira_issue(&answer).ok_or_else(|| format!("Jira has no issue {key}."))?;
    let fields = answer.get("fields").cloned().unwrap_or(Value::Null);
    let all_comments = fields
        .pointer("/comment/comments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let comments: Vec<Value> = all_comments
        .iter()
        .rev()
        .take(MAX_COMMENTS)
        .rev()
        .map(|comment| {
            json!({
                "author": comment.pointer("/author/displayName"),
                "avatarUrl": comment.pointer("/author/avatarUrls/48x48"),
                "body": cut(&adf_text(comment.get("body").unwrap_or(&Value::Null)), MAX_TEXT_CHARS),
                "createdAt": comment.get("created"),
            })
        })
        .collect();
    let comment_count = fields
        .pointer("/comment/total")
        .and_then(Value::as_u64)
        .map_or(all_comments.len(), |total| total as usize);
    let is_me = issue.assignee_id.is_some() && issue.assignee_id == credential.account_id;
    let detail_fields = json!({
        "updatedAt": issue.updated,
        "createdAt": fields.get("created"),
        "priority": fields.pointer("/priority/name"),
        "assignee": issue.assignee_name.as_ref().map(|name| json!({
            "name": name,
            "avatarUrl": issue.assignee_avatar,
            "isMe": is_me,
        })),
        "author": fields.pointer("/reporter/displayName"),
        "team": issue.project_key.as_ref().map(|key| json!({ "key": key, "name": issue.project_name })),
        "labels": issue.labels,
    });
    let description = fields
        .get("description")
        .map(adf_text)
        .filter(|text| !text.is_empty())
        .map(|text| cut(&text, MAX_TEXT_CHARS));
    let ticket = TicketRef::new(WorkSourceId::Jira, issue.key.clone());
    Ok(ticket_detail_value(TicketDetail {
        ticket: &ticket,
        title: issue.summary.clone(),
        url: Some(jira_browse_url(&credential.site, &issue.key)),
        description,
        status: jira_status(
            issue.status_category.as_deref(),
            issue.status_name.as_deref(),
        ),
        state: issue.status_category.clone(),
        fields: detail_fields.as_object().cloned().unwrap_or_default(),
        comments,
        comment_count,
    }))
}

/// Jira's rich text (Atlassian Document Format) as Markdown-ish plain text: paragraphs, line
/// breaks, lists, code blocks, mentions and links.
pub(crate) fn adf_text(node: &Value) -> String {
    let mut output = String::new();
    write_adf(node, &mut output, "");
    output.trim().to_string()
}

fn write_adf(node: &Value, output: &mut String, indent: &str) {
    let children = |output: &mut String, indent: &str| {
        for child in node
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            write_adf(child, output, indent);
        }
    };
    let attr = |key: &str| {
        node.pointer(&format!("/attrs/{key}"))
            .and_then(Value::as_str)
    };
    match node.get("type").and_then(Value::as_str).unwrap_or_default() {
        "text" => output.push_str(node.get("text").and_then(Value::as_str).unwrap_or_default()),
        "hardBreak" => {
            output.push('\n');
            output.push_str(indent);
        }
        "mention" | "emoji" | "date" | "status" => output.push_str(
            attr("text")
                .or_else(|| attr("shortName"))
                .unwrap_or_default(),
        ),
        "inlineCard" | "blockCard" | "embedCard" => {
            output.push_str(attr("url").unwrap_or_default())
        }
        "paragraph" | "heading" | "blockquote" | "panel" => {
            if node.get("type").and_then(Value::as_str) == Some("heading") {
                output.push_str("### ");
            }
            children(output, indent);
            output.push_str("\n\n");
        }
        "codeBlock" => {
            output.push_str("```\n");
            children(output, indent);
            output.push_str("\n```\n\n");
        }
        "bulletList" | "orderedList" => {
            let ordered = node.get("type").and_then(Value::as_str) == Some("orderedList");
            for (index, item) in node
                .get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                output.push_str(indent);
                if ordered {
                    output.push_str(&format!("{}. ", index + 1));
                } else {
                    output.push_str("- ");
                }
                let mut item_text = String::new();
                write_adf(item, &mut item_text, &format!("{indent}  "));
                output.push_str(item_text.trim());
                output.push('\n');
            }
            output.push('\n');
        }
        "rule" => output.push_str("---\n\n"),
        _ => children(output, indent),
    }
}
