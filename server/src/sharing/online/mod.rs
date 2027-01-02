//! GitHub in the Share window (a switch "Keep a copy online" until 2027-01-01): a locked copy of a Live page on the user's own GitHub Pages,
//! which opens while this computer is off (lock.rs how it is locked, site.rs the repository).
//!
//! CDXC:Sharing 2026-12-28 DECISION:
//! User (Q3306, Q3307), who wants to send a Live page without Ghostex running: Share link keeps a copy online, "on github pages if possible". The copy goes to their own GitHub account through their own `gh` sign-in. Someone without GitHub keeps the plain Share link.
//!
//! CDXC:Sharing 2026-12-28 WHY:
//! GitHub Pages only gives files out, it can't take any, so answers come back over the share link behind the copy: the page sends them there with a key of its own (proxy.rs `AnswerKey`), and while this computer can't be reached they wait, locked, on Ghostex's relay (answer_box.rs), or in the visitor's browser when that doesn't take them.
//! A copy goes online and offline in the background and is tried until it worked, also after a restart: a page the user took back must not stay online because GitHub was busy. So each copy is a file of its own (`sharing/online/<id>.json`), deleted only once GitHub has the page no more.

mod lock;
mod site;

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use self::site::{Build, NewPage, Site, REPOSITORY};

/// GitHub warns above 50 MiB for one file and refuses 100.
const FILE_MAX_BYTES: usize = 48 * 1024 * 1024;
/// GitHub Pages holds 1 GB; the rest is for what other computers put there.
const ALL_MAX_BYTES: u64 = 700 * 1024 * 1024;
/// How long the answer to "who is signed in to GitHub" counts.
const ACCOUNT_FRESH: Duration = Duration::from_secs(5 * 60);
/// GitHub says a page can take ten minutes; after this the user hears that it takes long.
const LATE_AFTER_MS: i64 = 15 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Stage {
    /// Its locked file is here and not on GitHub yet.
    Waiting,
    /// On GitHub, which is putting it online.
    Building,
    Live,
    /// To be taken off GitHub.
    Removing,
    /// Off the branch. The site still has it until GitHub has built that, so it is not forgotten yet.
    Leaving,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Copy {
    id: String,
    share_id: String,
    owner: String,
    stage: Stage,
    bytes: u64,
    /// How many pictures it has beside it.
    #[serde(default)]
    pictures: usize,
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    pushed_at_ms: i64,
    /// Why it is not online yet, or still is.
    #[serde(skip)]
    problem: Option<String>,
}

/// What a share link keeps of its copy (links.rs), private like its passcode.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedCopy {
    pub(super) id: String,
    /// The whole address, with the key after its `#`.
    pub(super) url: String,
    /// What the copy sends along with a visitor's answers.
    pub(super) answer_key: String,
    /// The site the copy is on, the only one the answers are taken from.
    pub(super) origin: String,
}

/// What a new copy is made of.
pub(super) struct NewCopy<'a> {
    pub(super) share_id: &'a str,
    pub(super) title: &'a str,
    pub(super) html: &'a str,
    /// The pictures beside it, by the number the page asks for them with (visual_pages/online_page.js).
    pub(super) pictures: &'a [Vec<u8>],
    pub(super) until_ms: Option<i64>,
    pub(super) passcode: Option<&'a str>,
    /// What it sends along with a visitor's answers.
    pub(super) answer_key: &'a str,
    /// `{url, box}`: where its answers go, and where they wait while this computer is off
    /// (answer_box.rs); none for a page without questions.
    pub(super) answers: Option<Value>,
}

pub(super) struct OnlineCopies {
    dir: PathBuf,
    copies: Mutex<HashMap<String, Copy>>,
    account: Mutex<Option<(Instant, Result<String, String>)>>,
    /// One round of [`Self::work`] at a time, and one making of the site.
    working: Mutex<()>,
    making: Mutex<()>,
    failures: Mutex<u32>,
    pub(super) wake: tokio::sync::Notify,
}

impl OnlineCopies {
    pub(super) fn new(sharing_dir: &Path) -> Self {
        let dir = sharing_dir.join("online");
        let mut copies = HashMap::new();
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
                && path.file_name().is_some_and(|name| name != "site.json")
            {
                let copy = fs::read(&path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Copy>(&bytes).ok());
                if let Some(copy) = copy {
                    copies.insert(copy.id.clone(), copy);
                }
            }
        }
        Self {
            dir,
            copies: Mutex::new(copies),
            account: Mutex::default(),
            working: Mutex::default(),
            making: Mutex::default(),
            failures: Mutex::default(),
            wake: tokio::sync::Notify::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Copy>> {
        self.copies.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The account a copy would go to: `{available, account, repository, first}` or
    /// `{available: false, reason}`. BLOCKING.
    pub(super) fn account(&self) -> Value {
        let mut known = self.account.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = known
            .as_ref()
            .filter(|(at, account)| account.is_ok() && at.elapsed() < ACCOUNT_FRESH)
            .map(|(_, account)| account.clone());
        let account = fresh.unwrap_or_else(|| {
            let account = site::signed_in_account();
            *known = Some((Instant::now(), account.clone()));
            account
        });
        match account {
            Ok(account) => json!({
                "available": true,
                "repository": format!("{account}/{REPOSITORY}"),
                "first": self.saved_site().is_none_or(|site| site.owner != account),
                "account": account,
                // Answers wait on the relay while this computer is off.
                "answersViaRelay": super::answer_box::relay_is_up(),
            }),
            Err(reason) => json!({ "available": false, "reason": reason }),
        }
    }

    fn saved_site(&self) -> Option<Site> {
        serde_json::from_slice(&fs::read(self.dir.join("site.json")).ok()?).ok()
    }

    /// The user's site, made on the first use.
    fn site(&self) -> Result<Site, String> {
        let account = site::signed_in_account()?;
        if let Some(site) = self.saved_site().filter(|site| site.owner == account) {
            return Ok(site);
        }
        let _making = self.making.lock().unwrap_or_else(PoisonError::into_inner);
        // Someone else made it while this waited.
        if let Some(site) = self.saved_site().filter(|site| site.owner == account) {
            return Ok(site);
        }
        let site = site::prepare(&self.dir.join("making"))?;
        self.write("site.json", &serde_json::to_vec(&site).unwrap_or_default())?;
        Ok(site)
    }

    /// Locks a page and hands it to [`Self::work`], which puts it online. BLOCKING; the first time
    /// it also makes the repository.
    pub(super) fn add(&self, new: &NewCopy) -> Result<SavedCopy, String> {
        let site = self.site()?;
        let origin = Site::origin(&site.base)
            .ok_or_else(|| "GitHub gave no address for your pages.".to_string())?;
        let id = super::manager::random_hex(16);
        let plain = json!({
            "title": new.title,
            "html": new.html,
            "until": new.until_ms,
            "answers": new.answers.as_ref().map(|to| json!({ "url": to["url"], "key": new.answer_key, "box": to["box"] })),
        })
        .to_string();
        let lock = lock::lock(new.passcode)?;
        let page = lock::seal(&lock, &id, plain.as_bytes())?;
        let pictures = new
            .pictures
            .iter()
            .enumerate()
            .map(|(number, picture)| lock::seal(&lock, &format!("{id}/{number}"), picture))
            .collect::<Result<Vec<_>, _>>()?;
        if page.len() > FILE_MAX_BYTES {
            return Err("This page is too big to keep a copy online. Turn that off, or make the page's videos and pictures smaller.".to_string());
        }
        let bytes = (page.len() + pictures.iter().map(Vec::len).sum::<usize>()) as u64;
        if self.lock().values().map(|copy| copy.bytes).sum::<u64>() + bytes > ALL_MAX_BYTES {
            return Err("Your copies online take up all the room GitHub gives. Stop one in Settings > Share Links first.".to_string());
        }
        let copy = Copy {
            id: id.clone(),
            share_id: new.share_id.to_string(),
            owner: site.owner,
            stage: Stage::Waiting,
            bytes,
            pictures: pictures.len(),
            commit: None,
            pushed_at_ms: 0,
            problem: None,
        };
        let written = self
            .write(&format!("{id}.bin"), &page)
            .and_then(|()| {
                pictures
                    .iter()
                    .enumerate()
                    .try_for_each(|(number, picture)| {
                        self.write(&format!("{id}.{number}.bin"), picture)
                    })
            })
            .and_then(|()| self.keep(copy.clone()));
        written.inspect_err(|_| {
            self.lock().remove(&id);
            self.drop_files(&copy);
        })?;
        Ok(SavedCopy {
            url: format!("{}{id}/#{}", site.base, URL_SAFE_NO_PAD.encode(lock.key)),
            id,
            answer_key: new.answer_key.to_string(),
            origin,
        })
    }

    /// The copies of these links are to go offline. BLOCKING.
    pub(super) fn take_offline(&self, share_ids: &[String]) {
        self.take_offline_where(|copy| share_ids.contains(&copy.share_id));
    }

    /// Takes every copy offline that no link names any more: its link ended while Ghostex was closed,
    /// or an older version, which knows no copies, wrote the link's file again. BLOCKING.
    pub(super) fn keep_only(&self, copy_ids: &[String]) {
        self.take_offline_where(|copy| !copy_ids.contains(&copy.id));
    }

    fn take_offline_where(&self, which: impl Fn(&Copy) -> bool) {
        let leaving: Vec<Copy> = self
            .lock()
            .values()
            .filter(|copy| !matches!(copy.stage, Stage::Removing | Stage::Leaving) && which(copy))
            .cloned()
            .collect();
        for mut copy in leaving {
            copy.stage = Stage::Removing;
            copy.problem = None;
            self.drop_files(&copy);
            // Not written: it is still listed until gxserver ends, and its link is gone then.
            let _ = self.keep(copy);
        }
        self.wake.notify_one();
    }

    /// `{state: "goingOnline"|"live", problem?}` for the copy of a link.
    pub(super) fn state(&self, id: &str) -> Value {
        let copies = self.lock();
        let Some(copy) = copies.get(id) else {
            return json!({ "state": "goingOnline", "problem": "The copy is gone. Stop this link and create a new one." });
        };
        json!({
            "state": if copy.stage == Stage::Live { "live" } else { "goingOnline" },
            "problem": copy.problem,
            "repository": format!("{}/{REPOSITORY}", copy.owner),
        })
    }

    /// How many copies of ended links are still on GitHub, and why.
    pub(super) fn leaving(&self) -> Value {
        let copies = self.lock();
        let leaving: Vec<&Copy> = copies
            .values()
            .filter(|copy| matches!(copy.stage, Stage::Removing | Stage::Leaving))
            .collect();
        json!({
            "count": leaving.len(),
            "problem": leaving.iter().find_map(|copy| copy.problem.clone()),
        })
    }

    /// One round: sends what is new, removes what ended, and asks GitHub what is online. Says
    /// whether anything changed and when to come back, `None` when nothing is left to do. BLOCKING.
    pub(super) fn work(&self) -> (bool, Option<Duration>) {
        let _working = self.working.lock().unwrap_or_else(PoisonError::into_inner);
        let before = self.fingerprint();
        let sent = self.send_changes();
        let asked = self.ask_what_is_live();
        let failed = sent.is_err() || asked.is_err();
        let failures = {
            let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
            *failures = if failed { *failures + 1 } else { 0 };
            *failures
        };
        let left = self.lock().values().any(|copy| copy.stage != Stage::Live);
        let next = left.then(|| match failures {
            0 => Duration::from_secs(5),
            failures => Duration::from_secs(15) * 2u32.pow(failures.min(6) - 1),
        });
        (self.fingerprint() != before, next)
    }

    fn fingerprint(&self) -> Vec<(String, Stage, Option<String>)> {
        let mut all: Vec<_> = self
            .lock()
            .values()
            .map(|copy| (copy.id.clone(), copy.stage, copy.problem.clone()))
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    fn send_changes(&self) -> Result<(), String> {
        let changed: Vec<Copy> = self
            .lock()
            .values()
            .filter(|copy| matches!(copy.stage, Stage::Waiting | Stage::Removing))
            .cloned()
            .collect();
        if changed.is_empty() {
            return Ok(());
        }
        let owner = site::signed_in_account().inspect_err(|error| self.say(&changed, error))?;
        let (mine, others): (Vec<_>, Vec<_>) =
            changed.into_iter().partition(|copy| copy.owner == owner);
        for copy in &others {
            self.say(
                std::slice::from_ref(copy),
                &format!(
                    "It is on the GitHub account {}. Run gh auth switch in a terminal to sign in there again.",
                    copy.owner
                ),
            );
        }
        if mine.is_empty() {
            return Err("another account".to_string());
        }
        let mut add = Vec::new();
        for copy in mine.iter().filter(|copy| copy.stage == Stage::Waiting) {
            let read = || {
                let page = fs::read(self.dir.join(format!("{}.bin", copy.id)))?;
                let pictures = (0..copy.pictures)
                    .map(|number| fs::read(self.dir.join(format!("{}.{number}.bin", copy.id))))
                    .collect::<Result<_, _>>()?;
                Ok::<_, std::io::Error>((page, pictures))
            };
            match read() {
                Ok((file, pictures)) => add.push(NewPage {
                    id: copy.id.clone(),
                    file,
                    pictures,
                }),
                Err(_) => self.say(
                    std::slice::from_ref(copy),
                    "Its file is gone. Stop this link and create a new one.",
                ),
            }
        }
        let remove: Vec<String> = mine
            .iter()
            .filter(|copy| copy.stage == Stage::Removing)
            .map(|copy| copy.id.clone())
            .collect();
        if !site::is_there(&owner).inspect_err(|error| self.say(&mine, error))? {
            // The user deleted or renamed it on GitHub: what was in it is offline.
            for id in &remove {
                self.forget(id);
            }
            if add.is_empty() {
                return Ok(());
            }
            let _ = fs::remove_file(self.dir.join("site.json"));
            self.site().inspect_err(|error| self.say(&mine, error))?;
        }
        let commit =
            site::publish(&self.dir.join("work"), &owner, &add, &remove).inspect_err(|error| {
                self.say(&mine, error);
                // Stopped before it ever went out, and that repository isn't Ghostex's.
                if error.ends_with(site::NOT_OURS) {
                    for copy in mine
                        .iter()
                        .filter(|copy| copy.stage == Stage::Removing && copy.commit.is_none())
                    {
                        self.forget(&copy.id);
                    }
                }
            })?;
        for page in &add {
            // One stopped meanwhile is to be removed again in the next round.
            let copy = self.lock().get(&page.id).cloned();
            if let Some(mut copy) = copy.filter(|copy| copy.stage == Stage::Waiting) {
                copy.stage = Stage::Building;
                copy.commit = Some(commit.clone());
                copy.pushed_at_ms = chrono::Utc::now().timestamp_millis();
                copy.problem = None;
                self.keep(copy.clone())?;
                self.drop_files(&copy);
            }
        }
        // The commit that is there now has the pages GitHub is still busy with as well.
        let going: Vec<Copy> = self
            .lock()
            .values()
            .filter(|copy| {
                matches!(copy.stage, Stage::Building | Stage::Leaving) && copy.owner == owner
                    || remove.contains(&copy.id)
            })
            .cloned()
            .collect();
        for mut copy in going {
            if copy.stage == Stage::Removing {
                copy.stage = Stage::Leaving;
                copy.pushed_at_ms = chrono::Utc::now().timestamp_millis();
                copy.problem = None;
            }
            copy.commit = Some(commit.clone());
            self.keep(copy)?;
        }
        Ok(())
    }

    fn ask_what_is_live(&self) -> Result<(), String> {
        let building: Vec<Copy> = self
            .lock()
            .values()
            .filter(|copy| matches!(copy.stage, Stage::Building | Stage::Leaving))
            .cloned()
            .collect();
        let mut result = Ok(());
        for mut copy in building {
            let stage = copy.stage;
            let Some(commit) = copy.commit.clone() else {
                continue;
            };
            let late = chrono::Utc::now().timestamp_millis() - copy.pushed_at_ms > LATE_AFTER_MS;
            copy.problem = match site::build_of(&copy.owner, &commit, late) {
                Ok(Build::Live) if stage == Stage::Leaving => {
                    self.forget(&copy.id);
                    continue;
                }
                // The whole repository, or its site, is gone. GitHub may say the same to an account
                // that has no rights there.
                Err(why)
                    if stage == Stage::Leaving
                        && site::is_missing(&why)
                        && site::signed_in_account().is_ok_and(|account| account == copy.owner) =>
                {
                    self.forget(&copy.id);
                    continue;
                }
                Ok(Build::Live) => {
                    copy.stage = Stage::Live;
                    None
                }
                Ok(Build::Going) => late.then(|| "GitHub is taking longer than usual.".to_string()),
                Ok(Build::Failed(why)) => {
                    site::build_again(&copy.owner);
                    result = Err(why.clone());
                    Some(format!("GitHub could not update your pages yet: {why}"))
                }
                Err(why) => {
                    result = Err(why);
                    copy.problem
                }
            };
            let still = self.lock().get(&copy.id).map(|copy| copy.stage);
            if still == Some(stage) {
                self.keep(copy)?;
            }
        }
        result
    }

    /// Its locked files here: they are on GitHub, or no longer wanted.
    fn drop_files(&self, copy: &Copy) {
        let _ = fs::remove_file(self.dir.join(format!("{}.bin", copy.id)));
        for number in 0..copy.pictures {
            let _ = fs::remove_file(self.dir.join(format!("{}.{number}.bin", copy.id)));
        }
    }

    fn forget(&self, id: &str) {
        self.lock().remove(id);
        let _ = fs::remove_file(self.dir.join(format!("{id}.json")));
    }

    fn say(&self, which: &[Copy], problem: &str) {
        let mut copies = self.lock();
        for copy in which {
            if let Some(copy) = copies.get_mut(&copy.id) {
                copy.problem = Some(problem.to_string());
            }
        }
    }

    fn keep(&self, copy: Copy) -> Result<(), String> {
        let bytes = serde_json::to_vec(&copy).unwrap_or_default();
        let name = format!("{}.json", copy.id);
        self.lock().insert(copy.id.clone(), copy);
        self.write(&name, &bytes)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        super::links::write_private(&self.dir, name, bytes)
            .map_err(|error| format!("Could not save the copy: {error}"))
    }
}
