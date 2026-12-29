//! What gxserver keeps for the apps outside Ghostex that may use it: one owner-only file,
//! `<app state>/auth/outside-apps.json`. Tokens are kept as SHA-256 only, so the file opens nothing.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::paths::GxserverPaths;

const FILE: &str = "outside-apps.json";
/// More than anybody connects; it keeps the file and the page readable.
pub(crate) const APPS_MAX: usize = 32;
/// The replaced refresh token still works this long, for an app that never got the answer.
const REFRESH_GRACE_MS: i64 = 60_000;

/// The most an app may do. Ordered: each level includes the ones before it.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Level {
    Look,
    Send,
    Start,
}

impl Level {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "look" => Some(Self::Look),
            "send" => Some(Self::Send),
            "start" => Some(Self::Start),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Look => "look",
            Self::Send => "send",
            Self::Start => "start",
        }
    }
}

/// The projects an app reaches: all of them, new ones included, or only the named ones.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "kind", content = "ids")]
pub(crate) enum Projects {
    All,
    Only(Vec<String>),
}

impl Projects {
    pub(crate) fn allows(&self, project_id: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(ids) => ids.iter().any(|id| id == project_id),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredToken {
    pub(crate) hash: String,
    pub(crate) expires_at_ms: i64,
}

impl StoredToken {
    pub(crate) fn new(token: &str, expires_at_ms: i64) -> Self {
        Self {
            hash: token_hash(token),
            expires_at_ms,
        }
    }

    fn is(&self, hash: &str) -> bool {
        self.hash.as_bytes().ct_eq(hash.as_bytes()).into()
    }
}

/// One app the user let in.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutsideApp {
    pub(crate) id: String,
    /// What the app calls itself, cleaned (`oauth::clean_name`). Never proof of who it is.
    pub(crate) name: String,
    /// The app picked in the connect window (`apps::KINDS`), for its logo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<String>,
    /// Where its sign-in went back to, such as `claude.ai`.
    pub(crate) return_host: String,
    pub(crate) client_id: String,
    pub(crate) level: Level,
    pub(crate) projects: Projects,
    pub(crate) enabled: bool,
    pub(crate) connected_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_used_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) access: Option<StoredToken>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) refresh: Option<StoredToken>,
    /// The refresh token before this one, and until when it is still taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) refresh_before: Option<StoredToken>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutsideApps {
    /// "Let other apps in". Off closes the address for all of them and forgets nobody.
    #[serde(default)]
    pub(crate) on: bool,
    /// The user's own public address (`https://host`), instead of the built-in tunnel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) own_address: Option<String>,
    /// The built-in tunnel's name for this computer, kept so the address stays the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) route_name: Option<String>,
    /// Signs the ids given to apps that register, so registering stores nothing here.
    #[serde(default)]
    pub(crate) signing_key: String,
    #[serde(default)]
    pub(crate) apps: Vec<OutsideApp>,
}

/// What a refresh token turned out to be.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RefreshMatch {
    /// The current one, or the one before it inside its grace.
    Good(String),
    /// One already replaced: somebody has a copy, so the app was signed out.
    Reused(String),
    Unknown,
}

impl OutsideApps {
    pub(crate) fn app(&self, id: &str) -> Option<&OutsideApp> {
        self.apps.iter().find(|app| app.id == id)
    }

    pub(crate) fn app_mut(&mut self, id: &str) -> Option<&mut OutsideApp> {
        self.apps.iter_mut().find(|app| app.id == id)
    }

    /// The app an access token belongs to, while it is let in.
    pub(crate) fn by_access_token(&self, token: &str, now_ms: i64) -> Option<&OutsideApp> {
        if !self.on {
            return None;
        }
        let hash = token_hash(token);
        self.apps.iter().find(|app| {
            app.enabled
                && app
                    .access
                    .as_ref()
                    .is_some_and(|access| access.is(&hash) && access.expires_at_ms > now_ms)
        })
    }

    /// Finds the app of a refresh token and signs the app out when the token was replaced before.
    pub(crate) fn match_refresh(
        &mut self,
        token: &str,
        client_id: &str,
        now_ms: i64,
    ) -> RefreshMatch {
        let hash = token_hash(token);
        for app in &mut self.apps {
            if app.client_id != client_id {
                continue;
            }
            if app.refresh.as_ref().is_some_and(|kept| kept.is(&hash)) {
                let live = app
                    .refresh
                    .as_ref()
                    .is_some_and(|kept| kept.expires_at_ms > now_ms);
                return if live {
                    RefreshMatch::Good(app.id.clone())
                } else {
                    RefreshMatch::Unknown
                };
            }
            if let Some(before) = app.refresh_before.as_ref().filter(|kept| kept.is(&hash)) {
                if before.expires_at_ms > now_ms {
                    return RefreshMatch::Good(app.id.clone());
                }
                app.sign_out();
                return RefreshMatch::Reused(app.id.clone());
            }
        }
        RefreshMatch::Unknown
    }
}

impl OutsideApp {
    /// Gives the app new tokens; the refresh token it used stays good for a minute.
    pub(crate) fn take_tokens(&mut self, access: StoredToken, refresh: StoredToken, now_ms: i64) {
        self.refresh_before = self.refresh.take().map(|before| StoredToken {
            hash: before.hash,
            expires_at_ms: now_ms + REFRESH_GRACE_MS,
        });
        self.access = Some(access);
        self.refresh = Some(refresh);
    }

    pub(crate) fn sign_out(&mut self) {
        self.access = None;
        self.refresh = None;
        self.refresh_before = None;
    }
}

pub(crate) fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn file_path(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("auth").join(FILE)
}

/// One writer at a time; a reader sees the file before or after a change, never half of it.
static CHANGING: Mutex<()> = Mutex::new(());

/// What is stored. An unreadable file lets nobody in.
pub(crate) fn read(paths: &GxserverPaths) -> OutsideApps {
    std::fs::read(file_path(paths))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Reads, changes and writes the file. An error means nothing changed.
pub(crate) fn change<T>(
    paths: &GxserverPaths,
    change: impl FnOnce(&mut OutsideApps) -> T,
) -> Result<T, String> {
    let _one = CHANGING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = file_path(paths);
    let mut file = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<OutsideApps>(&bytes) {
            Ok(file) => file,
            Err(_) => {
                // Set aside, not written over: the apps in it connect again.
                let _ = std::fs::rename(&path, path.with_extension("json.unreadable"));
                OutsideApps::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => OutsideApps::default(),
        Err(error) => return Err(format!("Couldn't read the connected apps: {error}")),
    };
    let before = file.clone();
    if file.signing_key.is_empty() {
        file.signing_key = crate::connectors::random_token();
    }
    let answer = change(&mut file);
    if file != before {
        let bytes = serde_json::to_vec_pretty(&file).map_err(|error| error.to_string())?;
        crate::sealed_copy::write_private(&path, &bytes)
            .map_err(|error| format!("Couldn't save the connected apps: {error}"))?;
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> OutsideApp {
        OutsideApp {
            id: id.into(),
            name: "Grok Bot".into(),
            kind: Some("grok-bot".into()),
            return_host: "grok.com".into(),
            client_id: "client".into(),
            level: Level::Send,
            projects: Projects::All,
            enabled: true,
            connected_at_ms: 0,
            last_used_at_ms: None,
            access: Some(StoredToken::new("access-1", 1_000)),
            refresh: Some(StoredToken::new("refresh-1", 10_000)),
            refresh_before: None,
        }
    }

    fn file() -> OutsideApps {
        OutsideApps {
            on: true,
            apps: vec![app("a")],
            ..OutsideApps::default()
        }
    }

    #[test]
    fn an_access_token_opens_only_while_the_app_is_let_in() {
        let mut file = file();
        assert!(file.by_access_token("access-1", 999).is_some());
        assert!(file.by_access_token("access-1", 1_000).is_none());
        assert!(file.by_access_token("access-2", 0).is_none());
        file.apps[0].enabled = false;
        assert!(file.by_access_token("access-1", 0).is_none());
        file.apps[0].enabled = true;
        file.on = false;
        assert!(file.by_access_token("access-1", 0).is_none());
    }

    #[test]
    fn a_replaced_refresh_token_works_for_a_minute_then_signs_the_app_out() {
        let mut file = file();
        file.apps[0].take_tokens(
            StoredToken::new("access-2", 5_000_000),
            StoredToken::new("refresh-2", 9_000_000),
            1_000,
        );
        let good = RefreshMatch::Good("a".into());
        assert_eq!(file.match_refresh("refresh-1", "client", 60_999), good);
        assert_eq!(file.match_refresh("refresh-2", "client", 61_000), good);
        let other = file.match_refresh("refresh-2", "someone-else", 61_000);
        assert_eq!(other, RefreshMatch::Unknown);
        let reused = file.match_refresh("refresh-1", "client", 61_000);
        assert_eq!(reused, RefreshMatch::Reused("a".into()));
        assert!(file.by_access_token("access-2", 61_000).is_none());
        let after = file.match_refresh("refresh-2", "client", 61_000);
        assert_eq!(after, RefreshMatch::Unknown);
    }

    #[test]
    fn an_app_reaches_only_its_projects() {
        let only = Projects::Only(vec!["p1".into()]);
        assert!(only.allows("p1") && !only.allows("p2") && Projects::All.allows("p2"));
        assert!(Level::Look < Level::Send && Level::Send < Level::Start);
    }
}
