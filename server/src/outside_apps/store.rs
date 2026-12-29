//! What gxserver keeps for the apps outside Ghostex that may use it: one owner-only file,
//! `auth/outside-apps.json`. Tokens are kept as SHA-256 only, so the file opens nothing.
//!
//! The file is read once, at the start; from then on memory counts and [`Store::change`] is the only
//! writer. A program running as the user can still edit the file before a start: that is the same
//! limit gxserver's other owner-only files have, not something this module can prevent.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const FILE: &str = "outside-apps.json";
/// More than anybody connects; it keeps the file and the page readable.
pub(crate) const APPS_MAX: usize = 32;
/// The refresh token used last still works this long, for an app that never got the answer.
const REFRESH_GRACE_MS: i64 = 60_000;
pub(crate) const ACCESS_MS: i64 = 60 * 60 * 1000;
pub(crate) const REFRESH_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Answers to one refresh token that may be unused at the same time.
const SIBLINGS_MAX: usize = 4;
/// "Last used" is written with the next change, or on its own this seldom.
const LAST_USED_EVERY_MS: i64 = 15 * 60 * 1000;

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
    /// Off: its access tokens open nothing. It may still fetch new ones, which open nothing either,
    /// so it works again when switched on without another sign-in.
    pub(crate) enabled: bool,
    pub(crate) connected_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_used_at_ms: Option<i64>,
    #[serde(default)]
    pub(crate) tokens: Tokens,
}

/// An app's tokens. A refresh token is signed for its `family`, so one replaced long ago is still
/// recognised without a list of old ones; signing the app out starts no new family until the user
/// connects it again.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Tokens {
    #[serde(default)]
    family: String,
    #[serde(default)]
    access: Vec<StoredToken>,
    /// Handed out and not used yet: usually one. Two requests at once with the same token give two,
    /// and both stay good until one of them is used.
    #[serde(default)]
    unused: Vec<StoredToken>,
    /// The refresh token used last, and until when it is taken once more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used_last: Option<StoredToken>,
}

/// The tokens an app gets, in clear: they are in no file and no log.
pub(crate) struct NewTokens {
    pub(crate) access: String,
    pub(crate) refresh: String,
}

/// What came of a refresh token.
pub(crate) enum Refreshed {
    New(NewTokens),
    /// One already replaced: somebody has a copy, so the app was signed out. Tell the user.
    SignedOut {
        app_id: String,
        name: String,
    },
    Unknown,
}

impl Tokens {
    fn issue(&mut self, key: &str, now_ms: i64) -> NewTokens {
        if self.family.is_empty() {
            self.family = super::oauth::random_token();
        }
        let access = format!("gxa_{}", super::oauth::random_token());
        let refresh = signed_refresh(key, &self.family);
        self.access.retain(|kept| kept.expires_at_ms > now_ms);
        if self.access.len() >= SIBLINGS_MAX {
            self.access.remove(0);
        }
        self.access
            .push(StoredToken::new(&access, now_ms + ACCESS_MS));
        self.unused
            .push(StoredToken::new(&refresh, now_ms + REFRESH_MS));
        NewTokens { access, refresh }
    }

    /// `None`: this app never had the token.
    fn refresh(&mut self, key: &str, token: &str, now_ms: i64) -> Option<Result<NewTokens, Reuse>> {
        let hash = token_hash(token);
        if let Some(at) = self.unused.iter().position(|kept| kept.is(&hash)) {
            let kept = self.unused.swap_remove(at);
            if kept.expires_at_ms <= now_ms {
                return None;
            }
            // Its siblings end here: used later, they are a copy in other hands.
            self.unused.clear();
            self.used_last = Some(StoredToken {
                hash: kept.hash,
                expires_at_ms: now_ms + REFRESH_GRACE_MS,
            });
            return Some(Ok(self.issue(key, now_ms)));
        }
        let again = self.used_last.as_ref().is_some_and(|last| {
            last.is(&hash) && last.expires_at_ms > now_ms && self.unused.len() < SIBLINGS_MAX
        });
        if again {
            return Some(Ok(self.issue(key, now_ms)));
        }
        if self.family.is_empty() || !is_signed_refresh(key, &self.family, token) {
            return None;
        }
        *self = Self::default();
        Some(Err(Reuse))
    }
}

struct Reuse;

fn refresh_key(key: &str) -> hmac::Key {
    let mut bytes = Sha256::new();
    bytes.update(b"ghostex-outside-app-refresh-v1\n");
    bytes.update(key.as_bytes());
    hmac::Key::new(hmac::HMAC_SHA256, &bytes.finalize())
}

fn signed_refresh(key: &str, family: &str) -> String {
    let random = super::oauth::random_token();
    let tag = hmac::sign(&refresh_key(key), format!("{family}\n{random}").as_bytes());
    format!("gxr_{random}.{}", URL_SAFE_NO_PAD.encode(tag.as_ref()))
}

fn is_signed_refresh(key: &str, family: &str, token: &str) -> bool {
    let Some((random, tag)) = token.strip_prefix("gxr_").and_then(|t| t.split_once('.')) else {
        return false;
    };
    let Ok(tag) = URL_SAFE_NO_PAD.decode(tag) else {
        return false;
    };
    let signed = format!("{family}\n{random}");
    hmac::verify(&refresh_key(key), signed.as_bytes(), &tag).is_ok()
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
    /// Signs client ids and refresh tokens.
    #[serde(default)]
    pub(crate) signing_key: String,
    #[serde(default, rename = "apps")]
    entries: Vec<Entry>,
}

/// An entry this version can't read (a later version's level, say) lets nobody in, and is written
/// back as it was.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum Entry {
    App(Box<OutsideApp>),
    Unreadable(Value),
}

impl OutsideApps {
    pub(crate) fn apps(&self) -> impl Iterator<Item = &OutsideApp> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::App(app) => Some(app.as_ref()),
            Entry::Unreadable(_) => None,
        })
    }

    fn apps_mut(&mut self) -> impl Iterator<Item = &mut OutsideApp> {
        self.entries.iter_mut().filter_map(|entry| match entry {
            Entry::App(app) => Some(app.as_mut()),
            Entry::Unreadable(_) => None,
        })
    }

    pub(crate) fn app(&self, id: &str) -> Option<&OutsideApp> {
        self.apps().find(|app| app.id == id)
    }

    pub(crate) fn app_mut(&mut self, id: &str) -> Option<&mut OutsideApp> {
        self.apps_mut().find(|app| app.id == id)
    }

    pub(crate) fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|entry| !matches!(entry, Entry::App(app) if app.id == id));
        self.entries.len() != before
    }

    /// Lets an app in and gives it its first tokens. `None` when there are too many.
    pub(crate) fn add(&mut self, mut app: OutsideApp, now_ms: i64) -> Option<NewTokens> {
        if self.signing_key.is_empty() || self.entries.len() >= APPS_MAX {
            return None;
        }
        app.tokens = Tokens::default();
        let tokens = app.tokens.issue(&self.signing_key, now_ms);
        self.entries.push(Entry::App(Box::new(app)));
        Some(tokens)
    }

    /// The app an access token belongs to, while it is let in.
    pub(crate) fn by_access_token(&self, token: &str, now_ms: i64) -> Option<&OutsideApp> {
        if !self.on {
            return None;
        }
        let hash = token_hash(token);
        self.apps().find(|app| {
            app.enabled
                && app
                    .tokens
                    .access
                    .iter()
                    .any(|access| access.is(&hash) && access.expires_at_ms > now_ms)
        })
    }

    pub(crate) fn refresh(&mut self, token: &str, client_id: &str, now_ms: i64) -> Refreshed {
        let key = self.signing_key.clone();
        for app in self.apps_mut().filter(|app| app.client_id == client_id) {
            match app.tokens.refresh(&key, token, now_ms) {
                Some(Ok(tokens)) => return Refreshed::New(tokens),
                Some(Err(Reuse)) => {
                    return Refreshed::SignedOut {
                        app_id: app.id.clone(),
                        name: app.name.clone(),
                    }
                }
                None => {}
            }
        }
        Refreshed::Unknown
    }
}

impl OutsideApp {
    pub(crate) fn sign_out(&mut self) {
        self.tokens = Tokens::default();
    }

    pub(crate) fn is_signed_in(&self, now_ms: i64) -> bool {
        let live = |kept: &StoredToken| kept.expires_at_ms > now_ms;
        self.tokens.unused.iter().any(live) || self.tokens.access.iter().any(live)
    }
}

pub(crate) fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// The connected apps in memory, and their file.
pub(crate) struct Store {
    path: PathBuf,
    apps: Mutex<Kept>,
}

struct Kept {
    apps: OutsideApps,
    used_written_at_ms: i64,
}

impl Store {
    /// Reads the file, once. An unreadable one is set aside and lets nobody in.
    pub(crate) fn load(auth_dir: &Path) -> Self {
        let path = auth_dir.join(FILE);
        let apps = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                let _ = std::fs::rename(&path, path.with_extension("json.unreadable"));
                OutsideApps::default()
            }),
            Err(_) => OutsideApps::default(),
        };
        Self {
            path,
            apps: Mutex::new(Kept {
                apps,
                used_written_at_ms: 0,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.apps
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn read<T>(&self, read: impl FnOnce(&OutsideApps) -> T) -> T {
        read(&self.lock().apps)
    }

    /// Changes and saves. When it can't be saved, nothing changed.
    pub(crate) fn change<T>(
        &self,
        change: impl FnOnce(&mut OutsideApps) -> T,
    ) -> Result<T, String> {
        let mut kept = self.lock();
        let mut next = kept.apps.clone();
        if next.signing_key.is_empty() {
            next.signing_key = super::oauth::random_token();
        }
        let answer = change(&mut next);
        if next != kept.apps {
            self.write(&next)?;
            kept.apps = next;
        }
        Ok(answer)
    }

    /// Notes that an app was used; written seldom, so a call costs no write.
    pub(crate) fn note_used(&self, app_id: &str, now_ms: i64) {
        let mut kept = self.lock();
        let Some(app) = kept.apps.app_mut(app_id) else {
            return;
        };
        app.last_used_at_ms = Some(now_ms);
        if now_ms - kept.used_written_at_ms >= LAST_USED_EVERY_MS && self.write(&kept.apps).is_ok()
        {
            kept.used_written_at_ms = now_ms;
        }
    }

    fn write(&self, apps: &OutsideApps) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(apps).map_err(|error| error.to_string())?;
        crate::sealed_copy::write_private(&self.path, &bytes)
            .map_err(|error| format!("Couldn't save the connected apps: {error}"))
    }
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
            tokens: Tokens::default(),
        }
    }

    fn connected() -> (OutsideApps, NewTokens) {
        let mut apps = OutsideApps {
            on: true,
            signing_key: "key".into(),
            ..OutsideApps::default()
        };
        let tokens = apps.add(app("a"), 0).unwrap();
        (apps, tokens)
    }

    fn renewed(apps: &mut OutsideApps, token: &str, now_ms: i64) -> NewTokens {
        match apps.refresh(token, "client", now_ms) {
            Refreshed::New(tokens) => tokens,
            Refreshed::SignedOut { .. } => panic!("signed out"),
            Refreshed::Unknown => panic!("unknown"),
        }
    }

    #[test]
    fn an_access_token_opens_only_while_the_app_is_let_in() {
        let (mut apps, tokens) = connected();
        let opens = |apps: &OutsideApps, at| apps.by_access_token(&tokens.access, at).is_some();
        assert!(opens(&apps, ACCESS_MS - 1) && !opens(&apps, ACCESS_MS));
        assert!(apps.by_access_token(&tokens.refresh, 0).is_none());
        apps.app_mut("a").unwrap().enabled = false;
        assert!(!opens(&apps, 0));
        apps.app_mut("a").unwrap().enabled = true;
        apps.on = false;
        assert!(!opens(&apps, 0));
    }

    #[test]
    fn two_renewals_at_once_leave_the_honest_app_in_whichever_answer_it_kept() {
        for keep_first in [true, false] {
            let (mut apps, tokens) = connected();
            let first = renewed(&mut apps, &tokens.refresh, 1_000);
            let second = renewed(&mut apps, &tokens.refresh, 1_100);
            let kept = if keep_first { first } else { second };
            assert!(apps.by_access_token(&kept.access, 2_000).is_some());
            let later = renewed(&mut apps, &kept.refresh, ACCESS_MS);
            assert!(apps.by_access_token(&later.access, ACCESS_MS).is_some());
        }
    }

    #[test]
    fn an_old_copy_signs_the_app_out_however_old_it_is() {
        for changes in [1, 2, 5] {
            let (mut apps, tokens) = connected();
            let mut newest = renewed(&mut apps, &tokens.refresh, 0);
            for change in 1..changes {
                newest = renewed(&mut apps, &newest.refresh, change * ACCESS_MS);
            }
            let now = changes * ACCESS_MS;
            let stolen = apps.refresh(&tokens.refresh, "client", now);
            assert!(matches!(stolen, Refreshed::SignedOut { .. }), "{changes}");
            assert!(apps.by_access_token(&newest.access, now - 1).is_none());
            let after = apps.refresh(&newest.refresh, "client", now);
            assert!(matches!(after, Refreshed::Unknown));
        }
    }

    #[test]
    fn a_made_up_or_expired_token_signs_nobody_out() {
        let (mut apps, tokens) = connected();
        for (token, client) in [
            ("gxr_x.y", "client"),
            ("nonsense", "client"),
            (tokens.refresh.as_str(), "someone-else"),
        ] {
            let answer = apps.refresh(token, client, 1);
            assert!(matches!(answer, Refreshed::Unknown), "{token}");
        }
        assert!(apps.by_access_token(&tokens.access, 1).is_some());
        let late = apps.refresh(&tokens.refresh, "client", REFRESH_MS);
        assert!(matches!(late, Refreshed::Unknown));
    }

    #[test]
    fn an_app_reaches_only_its_projects() {
        let only = Projects::Only(vec!["p1".into()]);
        assert!(only.allows("p1") && !only.allows("p2") && Projects::All.allows("p2"));
        assert!(Level::Look < Level::Send && Level::Send < Level::Start);
    }

    #[test]
    fn a_later_versions_app_is_kept_but_not_let_in() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::load(folder.path());
        store
            .change(|apps| {
                apps.on = true;
                apps.add(app("a"), 0).map(|_| ())
            })
            .unwrap();
        let path = folder.path().join(FILE);
        let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut later = file["apps"][0].clone();
        later["id"] = "b".into();
        later["level"] = "everything".into();
        file["apps"].as_array_mut().unwrap().push(later.clone());
        std::fs::write(&path, file.to_string()).unwrap();
        // The running store goes on with what it knows.
        assert_eq!(store.read(|apps| apps.apps().count()), 1);
        let store = Store::load(folder.path());
        assert_eq!(store.read(|apps| apps.apps().count()), 1);
        store.change(|apps| apps.on = false).unwrap();
        let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(file["apps"][1], later);
    }
}
