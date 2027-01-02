//! A Live page on claude.ai, made from the Share window: `/api/sharing`'s `claudeRead`,
//! `claudeCreate`, `claudeCancel` and `claudeLook`. A hidden Claude Code puts it there (helper.rs)
//! while the window looks how far it is. The page's link, its account and its files are kept in
//! `sharing/claude/<page id>.json`, so Update keeps the link.
//!
//! CDXC:Sharing 2027-01-02 WHY:
//! An agent publishes every change of a page as a new page that replaces the older one, so the link is looked up along those versions too: without that, the newer version had no link and could only get a second one, against "Yes, keep the same link". The window says while the link still shows the older version; Update, a press of the user, moves it over.
//!
//! CDXC:Sharing 2027-01-01 DECISION:
//! User, of Send to Claude, which opened a chat: "i dont like that it asks a new session to do artifact also, maybe we need the concept of "utility sessions" like are sessions that are just for a utility then go away", and its name "doesn't make sense". Then picked "In the Share link window" (Q4143), an account picker ("also let him pick which account"), "Yes, keep the same link" when it is pressed again, and to build "The window with every way in it, and the claude.ai link made by a hidden helper" (Q4163). The chat of claude_copy.rs stays for when the helper can't do it (Open as a chat) and for older phones.
//!
//! CDXC:Sharing 2027-01-01 DECISION:
//! User: "it's not really "private" btw more like "unlisted" ?". The page starts open to its owner alone, and no tool can change that: the user presses Share on claude.ai once. So the window tells "Only you can open it so far" from "Anyone with the link can open it" by asking claude.ai (`claudeLook`).
//!
//! CDXC:Sharing 2027-01-01 WHY:
//! Only a press of the user starts any of this (`SecurityState::makes_owner_clicks`), never an agent, also not one that reads the token file. Anthropic doesn't let another app use someone's Claude sign-in, so the user's own Claude Code does the work on the user's account.
//! SEE-ALSO: visual_pages/claude_folder.rs (what it is given), apps/desktop/src/app/window/share_link_popover/claude_page.rs, apps/mobile/app/src/sharing/claudePage.ts.

mod helper;

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::{
    accounts::{
        self,
        model::{Provider, SavedAccount},
    },
    domain::DomainStateError,
    server::AppState,
    visual_pages::{is_newer_version, write_claude_folder},
};

use self::helper::{Access, Earlier, Failure, Published};
use super::{
    config::sharing_dir,
    links::{private_dir, write_private},
    manager::broadcast_sharing_changed,
};

/// The account id of this computer's own Claude sign-in, when Ghostex has no Claude account saved.
const THIS_LOGIN: &str = "this-computer";

/// A page that is on claude.ai.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeCopy {
    url: String,
    title: String,
    account_id: String,
    made_at_ms: i64,
    updated_at_ms: i64,
    /// Who could open it when claude.ai was last asked: `owner`, `users`, `org` or `public`.
    access: String,
    files: Vec<String>,
}

/// What a page's job is at, or how it ended without a page.
enum Job {
    Making {
        cancel: Arc<AtomicBool>,
        account_id: String,
    },
    Private {
        what: String,
        account_id: String,
    },
    Failed {
        reason: String,
        sign_in: bool,
        account_id: String,
    },
}

pub(super) struct ClaudePages {
    dir: PathBuf,
    state_dir: PathBuf,
    jobs: Mutex<HashMap<String, Job>>,
    looking: Mutex<HashSet<String>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ClaudePages {
    pub(super) fn new(state_dir: &Path) -> Self {
        Self {
            dir: sharing_dir(state_dir).join("claude"),
            state_dir: state_dir.to_path_buf(),
            jobs: Mutex::default(),
            looking: Mutex::default(),
        }
    }

    fn copy(&self, page_id: &str) -> Option<ClaudeCopy> {
        let bytes = fs::read(self.dir.join(format!("{page_id}.json"))).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// The page's link and the id it is kept under: its own, or that of an older version of it.
    fn link_of(&self, page_id: &str) -> Option<(String, ClaudeCopy)> {
        if let Some(copy) = self.copy(page_id) {
            return Some((page_id.to_string(), copy));
        }
        fs::read_dir(&self.dir)
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                is_newer_version(&self.state_dir, id, page_id)
                    .then(|| Some((id.to_string(), self.copy(id)?)))?
            })
            .max_by_key(|(_, copy)| copy.updated_at_ms)
    }

    fn forget(&self, page_id: &str) {
        let _ = fs::remove_file(self.dir.join(format!("{page_id}.json")));
    }

    fn keep(&self, page_id: &str, copy: &ClaudeCopy) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(copy).map_err(|error| error.to_string())?;
        write_private(&self.dir, &format!("{page_id}.json"), &bytes)
            .map_err(|error| error.to_string())
    }

    /// The page's link on claude.ai and its job, and the accounts it can go to. BLOCKING.
    pub(super) fn read(&self, state: &AppState, page_id: &str, picked: Option<&str>) -> Value {
        let accounts = accounts_here(state);
        let names: HashMap<&str, &str> = (accounts.list.iter())
            .filter_map(|account| Some((account["id"].as_str()?, account["name"].as_str()?)))
            .collect();
        let copy = self.link_of(page_id).map(|(kept_as, copy)| {
            json!({
                "url": copy.url,
                "accountId": copy.account_id,
                // "In {name}'s Claude account": this computer's own sign-in has no name to say there.
                "accountName": names
                    .get(copy.account_id.as_str())
                    .filter(|_| copy.account_id != THIS_LOGIN),
                "updatedAtMs": copy.updated_at_ms,
                "access": copy.access,
                "older": kept_as != page_id,
            })
        });
        let (job, last) = match locked(&self.jobs).get(page_id) {
            None => (Value::Null, None),
            Some(Job::Making { account_id, .. }) => {
                (json!({ "state": "making" }), Some(account_id.clone()))
            }
            Some(Job::Private { what, account_id }) => (
                json!({ "state": "private", "what": what }),
                Some(account_id.clone()),
            ),
            Some(Job::Failed {
                reason,
                sign_in,
                account_id,
            }) => (
                json!({ "state": "failed", "reason": reason, "signIn": sign_in }),
                Some(account_id.clone()),
            ),
        };
        let known = |id: &str| names.contains_key(id);
        let account_id = (last.as_deref())
            .or(copy.as_ref().and_then(|copy| copy["accountId"].as_str()))
            .or(picked)
            .filter(|id| known(id))
            .or(accounts.starts_on.as_deref().filter(|id| known(id)))
            .or(accounts.list.first().and_then(|first| first["id"].as_str()))
            .map(str::to_string);
        json!({
            "available": accounts.missing.is_none(),
            "reason": accounts.missing,
            "accounts": accounts.list,
            "accountId": account_id,
            "copy": copy,
            "job": job,
            "looking": locked(&self.looking).contains(page_id),
        })
    }

    /// Puts the page `params` ask for on claude.ai, or its newer version in place of the one that is
    /// there, and says its id; the rest goes on in the background. BLOCKING.
    pub(super) fn create(
        self: &Arc<Self>,
        state: &AppState,
        params: &Map<String, Value>,
        account_id: &str,
    ) -> Result<String, DomainStateError> {
        let page_id = page_id_of(params)
            .ok_or_else(|| DomainStateError::bad_request("claudeCreate requires pageId or url."))?;
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut jobs = locked(&self.jobs);
            if matches!(jobs.get(&page_id), Some(Job::Making { .. })) {
                return Ok(page_id);
            }
            jobs.insert(
                page_id.clone(),
                Job::Making {
                    cancel: cancel.clone(),
                    account_id: account_id.to_string(),
                },
            );
        }
        broadcast_sharing_changed(state);
        let (pages, state, params) = (self.clone(), state.clone(), params.clone());
        let (id, account_id) = (page_id.clone(), account_id.to_string());
        tokio::task::spawn_blocking(move || {
            let made = pages.make(&state, &params, &id, &account_id, &cancel);
            let mut jobs = locked(&pages.jobs);
            match made {
                Ok(Published::At(_) | Published::Cancelled) => jobs.remove(&id),
                Ok(Published::Private(what)) => jobs.insert(id, Job::Private { what, account_id }),
                Err(Failure { reason, sign_in }) => jobs.insert(
                    id,
                    Job::Failed {
                        reason,
                        sign_in,
                        account_id,
                    },
                ),
            };
            drop(jobs);
            broadcast_sharing_changed(&state);
        });
        Ok(page_id)
    }

    fn make(
        &self,
        state: &AppState,
        params: &Map<String, Value>,
        page_id: &str,
        account_id: &str,
        cancel: &AtomicBool,
    ) -> Result<Published, Failure> {
        let program = claude_program(state, account_id)?;
        let folder = WorkFolder::new(&self.dir)?;
        let page = write_claude_folder(state, params, &folder.0)
            .map_err(|error| Failure::plain(error.message))?;
        // A page on another account is that account's: this one gets a page of its own.
        let before = (self.link_of(page_id)).filter(|(_, copy)| copy.account_id == account_id);
        let earlier = before.as_ref().map(|(_, copy)| Earlier {
            url: copy.url.clone(),
            files: copy.files.clone(),
        });
        let may_be_private = params.get("anyway").and_then(Value::as_bool) == Some(true);
        let published = helper::publish(
            &program,
            &folder.0,
            &page,
            earlier.as_ref(),
            may_be_private,
            cancel,
        )?;
        if let Published::At(url) = &published {
            let now = chrono::Utc::now().timestamp_millis();
            let (kept_as, same) = before.filter(|(_, copy)| &copy.url == url).unzip();
            let copy = ClaudeCopy {
                url: url.clone(),
                title: page.title.clone(),
                account_id: account_id.to_string(),
                made_at_ms: same.as_ref().map_or(now, |copy| copy.made_at_ms),
                updated_at_ms: now,
                access: same.map_or_else(|| "owner".to_string(), |copy| copy.access),
                files: page.files.clone(),
            };
            self.keep(page_id, &copy).map_err(|error| {
                Failure::plain(format!(
                    "The page is at {url}, but Ghostex could not save that: {error}"
                ))
            })?;
            // One link, one page: the newest version has it now.
            if let Some(older) = kept_as.filter(|id| id != page_id) {
                self.forget(&older);
            }
        }
        Ok(published)
    }

    /// Stops a page's job, or puts away how it ended.
    pub(super) fn cancel(&self, page_id: &str) {
        let mut jobs = locked(&self.jobs);
        match jobs.get(page_id) {
            Some(Job::Making { cancel, .. }) => cancel.store(true, Ordering::Relaxed),
            Some(_) => {
                jobs.remove(page_id);
            }
            None => {}
        }
    }

    /// Asks claude.ai in the background who may open the page, and forgets one that is gone there.
    pub(super) fn look(self: &Arc<Self>, state: &AppState, page_id: &str) {
        let Some((kept_as, copy)) = self.link_of(page_id) else {
            return;
        };
        let busy = matches!(locked(&self.jobs).get(page_id), Some(Job::Making { .. }));
        if busy || !locked(&self.looking).insert(page_id.to_string()) {
            return;
        }
        let (pages, state, page_id) = (self.clone(), state.clone(), page_id.to_string());
        tokio::task::spawn_blocking(move || {
            let access = claude_program(&state, &copy.account_id)
                .and_then(|program| Ok((program, WorkFolder::new(&pages.dir)?)))
                .and_then(|(program, folder)| helper::access(&program, &folder.0, &copy.url));
            // Updated meanwhile: the answer is still about the same link.
            if let Some(mut now) = pages.copy(&kept_as).filter(|now| now.url == copy.url) {
                match access {
                    Ok(Access::Read(access)) => {
                        now.access = access;
                        let _ = pages.keep(&kept_as, &now);
                    }
                    Ok(Access::Gone) => {
                        pages.forget(&kept_as);
                    }
                    // Not known now: what was known before stays on screen.
                    Err(_) => {}
                }
            }
            locked(&pages.looking).remove(&page_id);
            broadcast_sharing_changed(&state);
        });
    }
}

/// The page's id in `{pageId}` or in `{url}`, its address (exported.rs `export_asked`).
pub(super) fn page_id_of(params: &Map<String, Value>) -> Option<String> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::trim);
    let id = match text("pageId") {
        Some(id) => id.to_string(),
        None => url::Url::parse(text("url")?)
            .ok()?
            .path()
            .trim_end_matches('/')
            .rsplit('/')
            .next()?
            .to_string(),
    }
    .to_ascii_lowercase();
    crate::visual_pages::is_page_id(&id).then_some(id)
}

/// A folder for one helper, gone with it.
struct WorkFolder(PathBuf);

impl WorkFolder {
    fn new(dir: &Path) -> Result<Self, Failure> {
        let folder = dir
            .join("work")
            .join(uuid::Uuid::new_v4().simple().to_string());
        private_dir(&folder)
            .map_err(|error| Failure::plain(format!("No room to work in: {error}")))?;
        Ok(Self(folder))
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct AccountsHere {
    /// `{id, name, plan}` each.
    list: Vec<Value>,
    /// The one new Claude chats start on.
    starts_on: Option<String>,
    /// Why no page can go to claude.ai from here.
    missing: Option<&'static str>,
}

fn claude_accounts(state: &AppState) -> Option<accounts::model::Registry> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    accounts::store::read(&db).ok()
}

/// BLOCKING.
fn accounts_here(state: &AppState) -> AccountsHere {
    let missing = claude_itself()
        .is_none()
        .then_some("Needs Claude Code on this computer.");
    let snapshot = accounts::runtime::current_snapshot();
    let registry = claude_accounts(state);
    let found = |account: &SavedAccount| {
        (snapshot.accounts.iter()).find(|row| accounts::endpoint::account_id(row) == account.id)
    };
    let mut list: Vec<Value> = registry
        .iter()
        .flat_map(|registry| &registry.accounts)
        .filter(|account| {
            account.provider == Provider::Claude
                && !account.user_disabled
                && account.disabled.is_none()
                && !account.selector.trim().is_empty()
        })
        .map(|account| {
            json!({
                "id": account.id,
                "name": crate::session_chat_notice::card_account_name(
                    &account.selector,
                    Some(&account.display_name()),
                    None,
                ),
                "plan": found(account).and_then(|row| row.plan).and_then(plan_name),
            })
        })
        .collect();
    if list.is_empty() && missing.is_none() {
        list.push(json!({ "id": THIS_LOGIN, "name": "This computer's Claude", "plan": null }));
    }
    let starts_on = registry.and_then(|registry| {
        let model = accounts::default_account::launch_model(Provider::Claude, None);
        accounts::default_account::quick_launch_account(
            &registry,
            &snapshot,
            Provider::Claude,
            &model,
        )
        .map(|account| account.id.clone())
    });
    AccountsHere {
        list,
        starts_on,
        missing,
    }
}

fn plan_name(plan: &str) -> Option<&'static str> {
    Some(match plan {
        "max_20x" => "Max 20x",
        "max_5x" => "Max 5x",
        "max" => "Max",
        "pro" => "Pro",
        "team" => "Team",
        "enterprise" => "Enterprise",
        "free" => "Free",
        _ => return None,
    })
}

fn claude_itself() -> Option<PathBuf> {
    accounts::helpers::probe_executable(&accounts::launch::home().ok()?, "claude")
}

/// The program that runs Claude Code on the account, before Claude's own arguments.
fn claude_program(state: &AppState, account_id: &str) -> Result<Vec<String>, Failure> {
    let missing = || Failure::plain("Claude Code isn't installed on this computer.");
    if account_id == THIS_LOGIN {
        let program = claude_itself().ok_or_else(missing)?;
        return Ok(vec![program.to_string_lossy().into_owned()]);
    }
    let registry = claude_accounts(state)
        .ok_or_else(|| Failure::plain("Your Claude accounts could not be read."))?;
    let account = (registry.accounts.iter())
        .find(|account| account.id == account_id && account.provider == Provider::Claude)
        .ok_or_else(|| {
            Failure::plain("That Claude account isn't in Ghostex any more. Pick another one.")
        })?;
    accounts::launch::home()
        .and_then(|home| accounts::launch::claude_argv(&home, account))
        .map_err(|error| Failure::plain(error.message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_version_of_a_page_has_the_link_of_the_older_one() {
        let state = tempfile::tempdir().unwrap();
        let [first, second, third, other] = ["a", "b", "c", "d"].map(|letter| letter.repeat(32));
        let records = state.path().join("visual-pages");
        fs::create_dir_all(&records).unwrap();
        let record = |id: &str, next: Option<&str>| {
            let next = next.map(|id| json!({ "id": id }));
            let text = json!({ "title": "Prices", "replacedBy": next }).to_string();
            fs::write(records.join(format!("{id}.json")), text).unwrap();
        };
        record(&first, Some(&second));
        record(&second, Some(&third));
        record(&third, None);
        record(&other, None);
        let pages = ClaudePages::new(state.path());
        let copy = ClaudeCopy {
            url: "https://claude.ai/artifact/made-up".to_string(),
            title: "Prices".to_string(),
            account_id: THIS_LOGIN.to_string(),
            made_at_ms: 1,
            updated_at_ms: 1,
            access: "owner".to_string(),
            files: Vec::new(),
        };
        pages.keep(&first, &copy).unwrap();
        let kept_as = |id: &str| pages.link_of(id).map(|(kept_as, _)| kept_as);
        assert_eq!(kept_as(&first), Some(first.clone()));
        assert_eq!(kept_as(&third), Some(first.clone()));
        assert_eq!(kept_as(&other), None);
        // Its own link goes before an older version's.
        pages.keep(&third, &copy).unwrap();
        assert_eq!(kept_as(&third), Some(third.clone()));
        pages.forget(&first);
        assert_eq!(kept_as(&first), None);
    }
}
