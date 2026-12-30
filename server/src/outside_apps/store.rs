//! What gxserver keeps for the apps outside Ghostex that may use it: one owner-only file,
//! `auth/outside-apps.json`. Tokens are kept as SHA-256 only, so the file opens nothing.
//!
//! The file is read once, at the start; from then on memory counts and [`Store`] is the only
//! writer. What lets an app in or gives it more counts once it is saved. What closes
//! ([`Closing`]) counts at once, saved or not. A program running as the user can still edit the file before a start: that is the same
//! limit gxserver's other owner-only files have, not something this module can prevent.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const FILE: &str = "outside-apps.json";
/// More than anybody connects; it keeps the file and the page readable.
pub(crate) const APPS_MAX: usize = 32;
/// Apps of other computers remembered here, beside the stopped ones.
const VISITORS_MAX: usize = 32;
/// The refresh token used last still works this long, for an app that never got the answer.
const REFRESH_GRACE_MS: i64 = 60_000;
pub(crate) const ACCESS_MS: i64 = 60 * 60 * 1000;
pub(crate) const REFRESH_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// Answers to one refresh token that may be unused at the same time.
const SIBLINGS_MAX: usize = 16;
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

    /// Whether this names a project `had` doesn't.
    pub(crate) fn is_more_than(&self, had: &Self) -> bool {
        match (had, self) {
            (Self::All, _) => false,
            (Self::Only(_), Self::All) => true,
            (had, Self::Only(ids)) => ids.iter().any(|id| !had.allows(id)),
        }
    }

    /// Those of `asked` that were there already.
    fn cut_to(&self, asked: &Self) -> Self {
        match asked {
            Self::All => self.clone(),
            Self::Only(ids) => {
                Self::Only(ids.iter().filter(|id| self.allows(id)).cloned().collect())
            }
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

/// What an app reaches on one of the user's other computers, with the level it has here.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct There {
    pub(crate) server_id: String,
    pub(crate) name: String,
    pub(crate) projects: Projects,
}

/// Whether `asked` gives something on another computer that `had` doesn't.
pub(crate) fn is_more_there(had: &[There], asked: &[There]) -> bool {
    asked.iter().any(|new| {
        let had = had.iter().find(|had| had.server_id == new.server_id);
        had.is_none_or(|had| new.projects.is_more_than(&had.projects))
    })
}

/// An app of another computer that used this one through it (`visits.rs`), so that the user sees
/// it here and can stop it here. It gives nothing: what it may do comes with every call.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Visitor {
    pub(crate) server_id: String,
    pub(crate) computer: String,
    pub(crate) app_id: String,
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<String>,
    pub(crate) level: Level,
    #[serde(default)]
    pub(crate) stopped: bool,
    pub(crate) last_used_at_ms: i64,
}

impl Visitor {
    fn is(&self, server_id: &str, app_id: &str) -> bool {
        self.server_id == server_id && self.app_id == app_id
    }
}

/// One this version can't read counts as stopped, and is written back as it was.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum Visited {
    Visitor(Visitor),
    Unreadable(Value),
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
    /// The user's other computers it reaches through this one. "All projects" never means these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) computers: Vec<There>,
    /// Off: its access tokens open nothing. It may still fetch new ones, which open nothing either,
    /// so it works again when switched on without another sign-in.
    pub(crate) enabled: bool,
    pub(crate) connected_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_used_at_ms: Option<i64>,
    #[serde(default)]
    pub(crate) tokens: Tokens,
    /// What a later version wrote here, kept for it.
    #[serde(flatten)]
    pub(crate) later: Map<String, Value>,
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
    /// Refresh tokens used in the last minute, the newest last. That one is taken again until its
    /// time here is over; none of them signs the app out before that.
    #[serde(default)]
    used: Vec<StoredToken>,
    #[serde(flatten)]
    later: Map<String, Value>,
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
    /// Many requests at once, or it couldn't be saved: the same token works again shortly.
    Later,
    Unknown,
}

/// What one app's tokens say to a refresh token.
enum Renewal {
    New(NewTokens),
    Reuse,
    Later,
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

    fn refresh(&mut self, key: &str, token: &str, now_ms: i64) -> Renewal {
        let hash = token_hash(token);
        if let Some(at) = self.unused.iter().position(|kept| kept.is(&hash)) {
            // An expired one stays listed: its owner was away too long and is no thief.
            if self.unused[at].expires_at_ms <= now_ms {
                return Renewal::Unknown;
            }
            let hash = self.unused.swap_remove(at).hash;
            // Its siblings end here: used later, they are a copy in other hands.
            self.unused.clear();
            self.used.retain(|used| used.expires_at_ms > now_ms);
            self.used.push(StoredToken {
                hash,
                expires_at_ms: now_ms + REFRESH_GRACE_MS,
            });
            return Renewal::New(self.issue(key, now_ms));
        }
        let in_grace = self
            .used
            .iter()
            .rposition(|used| used.is(&hash) && used.expires_at_ms > now_ms);
        if let Some(at) = in_grace {
            let newest = at + 1 == self.used.len();
            return if newest && self.unused.len() < SIBLINGS_MAX {
                Renewal::New(self.issue(key, now_ms))
            } else {
                Renewal::Later
            };
        }
        if self.family.is_empty() || !is_signed_refresh(key, &self.family, token) {
            return Renewal::Unknown;
        }
        self.clear();
        Renewal::Reuse
    }

    fn clear(&mut self) {
        *self = Self {
            later: std::mem::take(&mut self.later),
            ..Self::default()
        };
    }
}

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
    /// Only the connect window switched it on, and no app came of it yet: then it goes off again
    /// with the window, also when gxserver started again meanwhile.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) for_window: bool,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    visitors: Vec<Visited>,
    #[serde(flatten)]
    later: Map<String, Value>,
}

/// An entry this version can't read (a later version's level, say) lets nobody in, and is written
/// back as it was.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
enum Entry {
    App(Box<OutsideApp>),
    Unreadable(Value),
}

impl Entry {
    fn id(&self) -> String {
        match self {
            Self::App(app) => app.id.clone(),
            Self::Unreadable(value) => match value["id"].as_str() {
                Some(id) => id.to_string(),
                None => format!("unreadable-{}", &token_hash(&value.to_string())[..16]),
            },
        }
    }
}

/// Everything that takes something away from an app. None of it can give more than there was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Closing {
    /// "Let other apps in" off.
    Off,
    AppOff(String),
    Remove(String),
    SignOut(String),
    /// At most this level; a lower one stays.
    LevelAtMost(String, Level),
    /// Only those of these projects it already had.
    OnlyProjects(String, Vec<String>),
    /// Only what it already had on these other computers.
    OnlyThere(String, Vec<There>),
    /// An app of another computer (its server id), on this one.
    Visitor(String, String),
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

    pub(crate) fn visitors(&self) -> impl Iterator<Item = &Visitor> {
        self.visitors.iter().filter_map(|visited| match visited {
            Visited::Visitor(visitor) => Some(visitor),
            Visited::Unreadable(_) => None,
        })
    }

    pub(crate) fn visitor_mut(&mut self, server_id: &str, app_id: &str) -> Option<&mut Visitor> {
        let mut own = self
            .visitors
            .iter_mut()
            .filter_map(|visited| match visited {
                Visited::Visitor(visitor) => Some(visitor),
                Visited::Unreadable(_) => None,
            });
        own.find(|visitor| visitor.is(server_id, app_id))
    }

    /// Whether the user stopped this app of another computer here.
    pub(crate) fn is_stopped(&self, server_id: &str, app_id: &str) -> bool {
        self.visitors.iter().any(|visited| match visited {
            Visited::Visitor(visitor) => visitor.stopped && visitor.is(server_id, app_id),
            Visited::Unreadable(value) => {
                value["serverId"] == server_id && value["appId"] == app_id
            }
        })
    }

    /// Notes a visit; the user's stop stays. The one unused longest goes when there are too many,
    /// but never one that is stopped.
    pub(crate) fn note_visitor(&mut self, mut new: Visitor) {
        if let Some(known) = self.visitor_mut(&new.server_id, &new.app_id) {
            new.stopped = known.stopped;
            *known = new;
            return;
        }
        if self.visitors().filter(|one| !one.stopped).count() >= VISITORS_MAX {
            let oldest = self.visitors().filter(|one| !one.stopped);
            let oldest = oldest.min_by_key(|one| one.last_used_at_ms).cloned();
            self.visitors.retain(|visited| {
                !matches!((visited, &oldest), (Visited::Visitor(one), Some(old)) if one == old)
            });
        }
        self.visitors.push(Visited::Visitor(new));
    }

    /// Id and name of the entries a newer Ghostex wrote and this one can't read: listed so the
    /// user can remove them.
    pub(crate) fn from_newer(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::App(_) => None,
            Entry::Unreadable(value) => {
                let name = value["name"].as_str().unwrap_or_default();
                Some((entry.id(), super::oauth::clean_name(name)))
            }
        })
    }

    fn close(&mut self, closing: &Closing) {
        match closing {
            Closing::Off => (self.on, self.for_window) = (false, false),
            Closing::Remove(id) => self.entries.retain(|entry| entry.id() != *id),
            Closing::AppOff(id) => {
                if let Some(app) = self.app_mut(id) {
                    app.enabled = false;
                }
            }
            Closing::SignOut(id) => {
                if let Some(app) = self.app_mut(id) {
                    app.tokens.clear();
                }
            }
            Closing::LevelAtMost(id, level) => {
                if let Some(app) = self.app_mut(id) {
                    app.level = app.level.min(*level);
                }
            }
            Closing::OnlyProjects(id, projects) => {
                if let Some(app) = self.app_mut(id) {
                    let mut kept = projects.clone();
                    kept.retain(|project| app.projects.allows(project));
                    app.projects = Projects::Only(kept);
                }
            }
            Closing::OnlyThere(id, asked) => {
                if let Some(app) = self.app_mut(id) {
                    app.computers.retain_mut(|had| {
                        let same = asked.iter().find(|asked| asked.server_id == had.server_id);
                        if let Some(asked) = same {
                            had.projects = had.projects.cut_to(&asked.projects);
                        }
                        same.is_some()
                    });
                }
            }
            Closing::Visitor(server_id, app_id) => {
                if let Some(visitor) = self.visitor_mut(server_id, app_id) {
                    visitor.stopped = true;
                }
            }
        }
    }

    /// Lets an app in and gives it its first tokens; connected again, it takes its own old place,
    /// with what the user picked now. `None` when there are too many.
    pub(crate) fn add(&mut self, mut app: OutsideApp, now_ms: i64) -> Option<NewTokens> {
        self.entries
            .retain(|entry| !matches!(entry, Entry::App(old) if old.client_id == app.client_id));
        if self.signing_key.is_empty() || self.entries.len() >= APPS_MAX {
            return None;
        }
        app.tokens = Tokens::default();
        let tokens = app.tokens.issue(&self.signing_key, now_ms);
        self.entries.push(Entry::App(Box::new(app)));
        self.for_window = false;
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

    /// Whether one more app fits in, or this one takes its old place.
    pub(crate) fn has_room_for(&self, client_id: &str) -> bool {
        self.entries.len() < APPS_MAX || self.apps().any(|app| app.client_id == client_id)
    }

    /// The app this token was given to, access or refresh, also one it just replaced.
    pub(crate) fn holder_of(&self, token: &str) -> Option<&OutsideApp> {
        let hash = token_hash(token);
        self.apps().find(|app| {
            let tokens = &app.tokens;
            tokens.access.iter().any(|kept| kept.is(&hash))
                || tokens.unused.iter().any(|kept| kept.is(&hash))
                || tokens.used.iter().any(|kept| kept.is(&hash))
        })
    }

    fn refresh(&mut self, token: &str, client_id: &str, now_ms: i64) -> Refreshed {
        let key = self.signing_key.clone();
        for app in self.apps_mut().filter(|app| app.client_id == client_id) {
            match app.tokens.refresh(&key, token, now_ms) {
                Renewal::New(tokens) => return Refreshed::New(tokens),
                Renewal::Later => return Refreshed::Later,
                Renewal::Reuse => {
                    return Refreshed::SignedOut {
                        app_id: app.id.clone(),
                        name: app.name.clone(),
                    }
                }
                Renewal::Unknown => {}
            }
        }
        Refreshed::Unknown
    }
}

impl OutsideApp {
    pub(crate) fn is_signed_in(&self, now_ms: i64) -> bool {
        let live = |kept: &StoredToken| kept.expires_at_ms > now_ms;
        self.tokens.unused.iter().any(live) || self.tokens.access.iter().any(live)
    }
}

pub(crate) fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// The connected apps in memory, and their file. Everything that writes blocks on the disk, so call
/// it off the async threads; [`Store::read`] never waits for a write.
pub(crate) struct Store {
    path: PathBuf,
    kept: Mutex<Kept>,
    /// Held while the file is written, always taken before `kept`.
    writing: Mutex<()>,
}

struct Kept {
    apps: OutsideApps,
    /// The file is there but couldn't be read: nobody is let in and nothing is written over it.
    unread: Option<String>,
    /// Closed since the running [`Store::change`] took its copy.
    closed: Vec<Closing>,
    used_written_at_ms: i64,
}

/// Whether what was closed is on the disk too. If not, it comes back when gxserver starts again,
/// and the user has to hear that.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Closed {
    Saved,
    NotSaved(String),
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read_file(path: &Path) -> Result<OutsideApps, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).or_else(|_| {
            // Not our format: set aside, never written over.
            std::fs::rename(path, path.with_extension("json.unreadable"))
                .map(|()| OutsideApps::default())
                .map_err(|error| error.to_string())
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(OutsideApps::default()),
        Err(error) => Err(error.to_string()),
    }
}

impl Store {
    pub(crate) fn load(auth_dir: &Path) -> Self {
        let path = auth_dir.join(FILE);
        let (apps, unread) = match read_file(&path) {
            Ok(apps) => (apps, None),
            Err(reason) => (OutsideApps::default(), Some(reason)),
        };
        Self {
            path,
            kept: Mutex::new(Kept {
                apps,
                unread,
                closed: Vec::new(),
                used_written_at_ms: 0,
            }),
            writing: Mutex::new(()),
        }
    }

    pub(crate) fn read<T>(&self, read: impl FnOnce(&OutsideApps) -> T) -> T {
        read(&locked(&self.kept).apps)
    }

    /// Reads the file again when the start couldn't. Call with `writing` held.
    fn make_readable(&self) -> Result<(), String> {
        if locked(&self.kept).unread.is_none() {
            return Ok(());
        }
        let apps = read_file(&self.path)
            .map_err(|reason| format!("Couldn't read the connected apps: {reason}"))?;
        let mut kept = locked(&self.kept);
        kept.apps = apps;
        kept.unread = None;
        // What was closed while the file couldn't be read stays closed.
        for closing in kept.closed.clone() {
            kept.apps.close(&closing);
        }
        Ok(())
    }

    /// Lets in, gives more, or changes an address: it counts once it is saved, or not at all.
    pub(crate) fn change<T>(
        &self,
        change: impl FnOnce(&mut OutsideApps) -> T,
    ) -> Result<T, String> {
        let _writing = locked(&self.writing);
        self.make_readable()?;
        let before = {
            let mut kept = locked(&self.kept);
            kept.closed.clear();
            kept.apps.clone()
        };
        let mut next = before.clone();
        if next.signing_key.is_empty() {
            next.signing_key = super::oauth::random_token();
        }
        let answer = change(&mut next);
        if next == before {
            return Ok(answer);
        }
        self.write(&next)?;
        let mut kept = locked(&self.kept);
        let closed = std::mem::take(&mut kept.closed);
        for closing in &closed {
            next.close(closing);
        }
        kept.apps = next;
        // What closed meanwhile is written by its own [`Self::close`], which waits for this one.
        Ok(answer)
    }

    /// Takes something away: at once in memory, then on the disk.
    pub(crate) fn close(&self, closing: Closing) -> Closed {
        {
            let mut kept = locked(&self.kept);
            kept.apps.close(&closing);
            kept.closed.push(closing.clone());
        }
        let _writing = locked(&self.writing);
        if let Err(reason) = self.make_readable() {
            return Closed::NotSaved(reason);
        }
        let apps = {
            let mut kept = locked(&self.kept);
            // Again, for a file that could only be read now.
            kept.apps.close(&closing);
            kept.apps.clone()
        };
        match self.write(&apps) {
            Ok(()) => Closed::Saved,
            Err(reason) => Closed::NotSaved(reason),
        }
    }

    /// Trades a refresh token. New tokens count once saved; a sign-out counts at once.
    pub(crate) fn refresh(&self, token: &str, client_id: &str, now_ms: i64) -> Refreshed {
        match self.change(|apps| apps.refresh(token, client_id, now_ms)) {
            Ok(Refreshed::SignedOut { app_id, name }) => Refreshed::SignedOut { app_id, name },
            Ok(answer) => answer,
            Err(_) => {
                let reused = {
                    let mut copy = self.read(OutsideApps::clone);
                    copy.refresh(token, client_id, now_ms)
                };
                match reused {
                    Refreshed::SignedOut { app_id, name } => {
                        let _ = self.close(Closing::SignOut(app_id.clone()));
                        Refreshed::SignedOut { app_id, name }
                    }
                    _ => Refreshed::Later,
                }
            }
        }
    }

    /// Notes that an app was used. True now and then: then call [`Self::save_used`].
    pub(crate) fn note_used(&self, app_id: &str, now_ms: i64) -> bool {
        let mut kept = locked(&self.kept);
        let Some(app) = kept.apps.app_mut(app_id) else {
            return false;
        };
        app.last_used_at_ms = Some(now_ms);
        let due = now_ms - kept.used_written_at_ms >= LAST_USED_EVERY_MS;
        if due {
            kept.used_written_at_ms = now_ms;
        }
        due
    }

    pub(crate) fn save_used(&self) {
        let _writing = locked(&self.writing);
        let apps = {
            let kept = locked(&self.kept);
            if kept.unread.is_some() {
                return;
            }
            kept.apps.clone()
        };
        let _ = self.write(&apps);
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
            computers: Vec::new(),
            enabled: true,
            connected_at_ms: 0,
            last_used_at_ms: None,
            tokens: Tokens::default(),
            later: Map::new(),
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
            Refreshed::Later => panic!("later"),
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
        for _ in 0..3 {
            let late = apps.refresh(&tokens.refresh, "client", REFRESH_MS);
            assert!(matches!(late, Refreshed::Unknown));
        }
    }

    #[test]
    fn many_requests_at_once_never_sign_the_app_out() {
        let (mut apps, tokens) = connected();
        let mut newest = None;
        for _ in 0..SIBLINGS_MAX {
            newest = Some(renewed(&mut apps, &tokens.refresh, 0));
        }
        let more = apps.refresh(&tokens.refresh, "client", REFRESH_GRACE_MS - 1);
        assert!(matches!(more, Refreshed::Later));
        // A late double of the first request, after a newer token was already used.
        let newest = renewed(&mut apps, &newest.unwrap().refresh, 1);
        let double = apps.refresh(&tokens.refresh, "client", 2);
        assert!(matches!(double, Refreshed::Later));
        assert!(apps.by_access_token(&newest.access, 2).is_some());
    }

    #[test]
    fn an_app_reaches_only_its_projects() {
        let only = Projects::Only(vec!["p1".into()]);
        assert!(only.allows("p1") && !only.allows("p2") && Projects::All.allows("p2"));
        assert!(Level::Look < Level::Send && Level::Send < Level::Start);
    }

    fn stored() -> (tempfile::TempDir, Store, NewTokens) {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::load(folder.path());
        let tokens = store
            .change(|apps| {
                apps.on = true;
                apps.add(app("a"), 0).unwrap()
            })
            .unwrap();
        (folder, store, tokens)
    }

    fn file_of(folder: &tempfile::TempDir) -> Value {
        serde_json::from_slice(&std::fs::read(folder.path().join(FILE)).unwrap()).unwrap()
    }

    #[test]
    fn what_a_later_version_wrote_is_kept_but_lets_nobody_in() {
        let (folder, store, _) = stored();
        let mut file = file_of(&folder);
        file["apps"][0]["untilMs"] = 5.into();
        let mut later = file["apps"][0].clone();
        later["id"] = "b".into();
        later["level"] = "everything".into();
        file["apps"].as_array_mut().unwrap().push(later.clone());
        std::fs::write(folder.path().join(FILE), file.to_string()).unwrap();
        // The running store goes on with what it knows.
        assert_eq!(store.read(|apps| apps.from_newer().count()), 0);
        let store = Store::load(folder.path());
        assert_eq!(store.read(|apps| apps.apps().count()), 1);
        let newer: Vec<_> = store.read(|apps| apps.from_newer().collect());
        assert_eq!(newer, [("b".to_string(), "Grok Bot".to_string())]);
        assert_eq!(store.close(Closing::Off), Closed::Saved);
        let file = file_of(&folder);
        assert_eq!(
            (&file["apps"][1], &file["apps"][0]["untilMs"]),
            (&later, &5.into())
        );
        assert_eq!(store.close(Closing::Remove("b".into())), Closed::Saved);
        assert_eq!(file_of(&folder)["apps"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn closing_never_gives_more() {
        let (_folder, store, _) = stored();
        let app = |store: &Store| store.read(|apps| apps.app("a").unwrap().clone());
        let _ = store.close(Closing::LevelAtMost("a".into(), Level::Start));
        assert_eq!(app(&store).level, Level::Send);
        let _ = store.close(Closing::OnlyProjects("a".into(), vec!["p1".into()]));
        let _ = store.close(Closing::OnlyProjects(
            "a".into(),
            vec!["p1".into(), "p2".into()],
        ));
        assert_eq!(app(&store).projects, Projects::Only(vec!["p1".into()]));
    }

    /// A folder where the file belongs: it can be neither read nor replaced, like a full disk or a
    /// lost permission, also for root.
    fn block(folder: &tempfile::TempDir) {
        let path = folder.path().join(FILE);
        let _ = std::fs::remove_file(&path);
        std::fs::create_dir_all(path.join("x")).unwrap();
    }

    #[test]
    fn what_was_closed_while_the_file_was_unreadable_stays_closed() {
        let (folder, store, tokens) = stored();
        let good = std::fs::read(folder.path().join(FILE)).unwrap();
        drop(store);
        block(&folder);
        let store = Store::load(folder.path());
        assert!(matches!(store.close(Closing::Off), Closed::NotSaved(_)));
        let removed = store.close(Closing::Remove("a".into()));
        assert!(matches!(removed, Closed::NotSaved(_)));

        std::fs::remove_dir_all(folder.path().join(FILE)).unwrap();
        std::fs::write(folder.path().join(FILE), good).unwrap();
        let address = Some("https://a.example".to_string());
        store.change(|apps| apps.own_address = address).unwrap();
        for store in [store, Store::load(folder.path())] {
            assert!(store.read(|apps| !apps.on && apps.app("a").is_none()));
            assert!(store.read(|apps| apps.by_access_token(&tokens.access, 1).is_none()));
        }
    }

    #[test]
    fn closing_counts_even_when_it_cannot_be_saved() {
        let (folder, store, tokens) = stored();
        let renewed = store.refresh(&tokens.refresh, "client", 0);
        let Refreshed::New(newer) = renewed else {
            panic!("no new tokens");
        };
        block(&folder);
        // Letting in and new tokens need the disk.
        assert!(store
            .change(|apps| apps.own_address = Some("x".into()))
            .is_err());
        assert!(store.read(|apps| apps.own_address.is_none()));
        let unsaved = store.refresh(&newer.refresh, "client", 1);
        assert!(matches!(unsaved, Refreshed::Later));
        // A copy in other hands is signed out all the same, and so is what the user closes.
        let stolen = store.refresh(&tokens.refresh, "client", REFRESH_GRACE_MS);
        assert!(matches!(stolen, Refreshed::SignedOut { .. }));
        assert!(store.read(|apps| apps.by_access_token(&newer.access, 2).is_none()));
        assert!(matches!(
            store.close(Closing::Remove("a".into())),
            Closed::NotSaved(_)
        ));
        assert_eq!(store.read(|apps| apps.apps().count()), 0);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_written_over() {
        let (folder, _, _) = stored();
        let path = folder.path().join(FILE);
        let good = std::fs::read(&path).unwrap();
        block(&folder);
        let store = Store::load(folder.path());
        assert_eq!(store.read(|apps| apps.apps().count()), 0);
        assert!(store.change(|apps| apps.on = true).is_err());
        assert!(!store.read(|apps| apps.on));
        // Readable again: its apps are back, and the change is on top of them.
        std::fs::remove_dir_all(&path).unwrap();
        std::fs::write(&path, good).unwrap();
        store
            .change(|apps| apps.own_address = Some("x".into()))
            .unwrap();
        assert_eq!(file_of(&folder)["apps"].as_array().unwrap().len(), 1);
    }
}
