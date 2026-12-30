//! Several Grok Build accounts on one computer, each signed in in a Grok folder of its own.
//!
//! CDXC:AgentProviders 2026-12-30 DECISION:
//! User: "if we can also add grok bot to what we manage in terms of login would be great", and of
//! which login on the page (Q3687): both, the Grok Bot page and the Grok accounts chats run on.
//! Grok Build keeps one sign-in per folder (`GROK_HOME`, default `~/.grok`) and has no account
//! switcher, so account 1 is the computer's own Grok folder and every other account a folder of
//! Ghostex's, in which only the sign-in (`auth.json`, `settings_cache.json`) is its own.
//! Conversations, settings, skills, plugins and hooks are links to the computer's own folder, so a
//! chat can move from one account to another and every account behaves the same. A chat starts on
//! an account with `GROK_HOME` in front of its command (launch.rs).
//! Grok Build signs in to and renews each folder itself; Ghostex never copies a sign-in, and shows
//! its email and usage only.
//!
//! Until a second account is added nothing here is on: `discover` finds no account, and Grok chats
//! run, wait at a limit and show their usage as before (usage_only/grok.rs, quota_wait.rs).
//! SEE-ALSO: ghostex_cli/account_login_grok.rs (the sign-in), quota_wait.rs (a chat at its limit).

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::{model::*, usage_only::grok};

/// Account 1: the Grok folder this computer uses without Ghostex.
pub(crate) const OWN: &str = "1";
/// Present in `root` once the user added an account here, so account 1 stays an account of the
/// list when the others are removed.
const IN_USE: &str = "in-use";
/// In the folder of an account the user removed. The folder stays, without its sign-ins and with
/// its links: a Grok Build still running there goes on saving its chats in the shared folder, and
/// the number is never given to somebody else, whom that Grok Build would then run as.
const REMOVED: &str = "removed-by-ghostex";
/// A folder an unfinished sign-in left.
const NEW_PREFIX: &str = "new-";
/// The sign-in itself, never linked. Everything Grok Build writes that is in neither list below
/// stays each account's own too, [`MCP_SIGN_INS`] with it.
const SIGN_IN_FILES: [&str; 3] = [
    "auth.json",
    "auth-xai-subscription-token.json",
    "settings_cache.json",
];
/// The sign-ins of MCP servers, which each account has of its own.
const MCP_SIGN_INS: &str = "mcp_credentials.json";
const SHARED_FOLDERS: [&str; 17] = [
    "sessions",
    "skills",
    "agents",
    "plugins",
    "installed-plugins",
    "marketplace-cache",
    "hooks",
    "memory",
    "memory-v2",
    "rules",
    "commands",
    "workflows",
    "personas",
    "worktrees",
    "roles",
    "bundled",
    "bundles",
];
const SHARED_FILES: [&str; 12] = [
    "config.toml",
    "AGENTS.md",
    "settings.json",
    "lsp.json",
    "pager.toml",
    "sandbox.toml",
    "trusted_folders.toml",
    "statusline.sh",
    "keybindings.toml",
    "mcp.json",
    "disabled-hooks",
    "hooks-paths",
];

/// The accounts' folders on this computer.
pub(crate) struct Homes {
    root: PathBuf,
    own: PathBuf,
}

/// Where Ghostex keeps the other accounts' folders.
pub(crate) fn root(paths: &crate::paths::GxserverPaths) -> PathBuf {
    paths.root_dir.join("grok-accounts")
}

impl Homes {
    pub(crate) fn here() -> Self {
        Self::of(&crate::paths::get_gxserver_paths(None))
    }

    pub(crate) fn of(paths: &crate::paths::GxserverPaths) -> Self {
        Self {
            root: root(paths),
            own: grok::grok_home(),
        }
    }

    #[cfg(test)]
    fn at(root: PathBuf, own: PathBuf) -> Self {
        Self { root, own }
    }

    pub(crate) fn in_use(&self) -> bool {
        self.root.join(IN_USE).is_file()
    }

    /// The folder of the account numbered `selector`; `None` for a number no account has here.
    pub(crate) fn folder(&self, selector: &str) -> Option<PathBuf> {
        if selector == OWN {
            return Some(self.own.clone());
        }
        let number = selector.parse::<u32>().ok().filter(|number| *number > 1)?;
        let folder = self.root.join(number.to_string());
        (folder.is_dir() && !is_removed(&folder)).then_some(folder)
    }

    /// Every number that was given out, also those of removed accounts.
    fn numbers(&self) -> Vec<u32> {
        let mut numbers: Vec<u32> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .filter(|number| *number > 1)
            .collect();
        numbers.sort_unstable();
        numbers
    }

    /// Every account's number and folder, account 1 first; empty until an account was added.
    pub(crate) fn all(&self) -> Vec<(String, PathBuf)> {
        if !self.in_use() {
            return Vec::new();
        }
        let added = self.numbers().into_iter().filter_map(|number| {
            let number = number.to_string();
            let folder = self.folder(&number)?;
            Some((number, folder))
        });
        std::iter::once((OWN.to_string(), self.own.clone()))
            .chain(added)
            .collect()
    }

    /// A new folder for one sign-in, with everything but the sign-in linked to this computer's
    /// own Grok folder. [`Homes::keep`] or [`Homes::drop_new`] ends it.
    pub(crate) fn prepare_new(&self) -> io::Result<PathBuf> {
        super::hub::launch::private_dir(&self.root)?;
        self.drop_abandoned();
        let folder = self
            .root
            .join(format!("{NEW_PREFIX}{}", uuid::Uuid::new_v4()));
        super::hub::launch::private_dir(&folder)?;
        self.link_shared(&folder)?;
        Ok(folder)
    }

    /// Removes what sign-ins that were stopped half-way left more than a day ago.
    fn drop_abandoned(&self) {
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let old = entry
                .metadata()
                .and_then(|about| about.modified())
                .ok()
                .and_then(|at| at.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(24 * 60 * 60));
            if old {
                self.drop_new(&entry.path());
            }
        }
    }

    /// Removes a sign-in's folder that is not an account: its links and what Grok wrote in it.
    pub(crate) fn drop_new(&self, folder: &Path) {
        let is_new = folder.parent() == Some(self.root.as_path())
            && folder
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(NEW_PREFIX));
        if is_new {
            remove_folder(folder);
        }
    }

    /// Makes the folder a sign-in finished in an account: the one that person already has here,
    /// whose old sign-in it replaces, else a new number. `expected` is the account that was to be
    /// signed in again; another person's sign-in is refused.
    /// `saved` is that account's saved identity, which a signed-out folder no longer names.
    pub(crate) fn keep(
        &self,
        folder: &Path,
        expected: Option<&str>,
        saved: Option<&str>,
    ) -> Result<String, String> {
        let could_not = |error: io::Error| format!("Couldn't save this sign-in: {error}");
        let identity = identity_in(folder)
            .ok_or("Grok Build finished without saying which account it signed in to.")?;
        let existing = self
            .known()
            .into_iter()
            .find(|(_, known)| identity_in(known).as_deref() == Some(identity.as_str()));
        if let Some(expected) = expected {
            let target = self
                .folder(expected)
                .ok_or("This account is no longer on this computer.")?;
            let same = match (&existing, saved) {
                (Some((number, _)), _) => number == expected,
                (None, Some(saved)) => identity == saved,
                // Started by hand for a signed-out folder: its number alone decides.
                (None, None) => identity_in(&target).is_none(),
            };
            if !same {
                return Err("The browser signed in to a different account.".into());
            }
            replace_sign_in(folder, &target).map_err(could_not)?;
            self.drop_new(folder);
            return Ok(expected.to_string());
        }
        let number = match existing {
            Some((number, _)) if number == OWN => {
                self.drop_new(folder);
                number
            }
            Some((number, target)) => {
                replace_sign_in(folder, &target).map_err(could_not)?;
                self.drop_new(folder);
                number
            }
            None => {
                // Above every number ever given out ([`REMOVED`]).
                let next = self.numbers().last().map_or(2, |last| last + 1).to_string();
                fs::rename(folder, self.root.join(&next)).map_err(could_not)?;
                next
            }
        };
        super::hub::launch::write_private(&self.root.join(IN_USE), b"").map_err(could_not)?;
        Ok(number)
    }

    /// Deletes the sign-ins of an account the user removed, and nothing else: its folder stays,
    /// marked ([`REMOVED`]). The computer's own Grok folder is left alone, and so is a folder
    /// another person signed in to since.
    pub(crate) fn remove(&self, selector: &str, identity: &str) {
        let Some(folder) = self.folder(selector).filter(|_| selector != OWN) else {
            return;
        };
        if identity_in(&folder).is_none_or(|person| person == identity) {
            let _ = super::hub::launch::write_private(&folder.join(REMOVED), b"");
            delete_sign_ins(&folder);
        }
    }

    /// Deletes a sign-in that a Grok Build still running on a removed account wrote again.
    pub(crate) fn clear_removed(&self) {
        for number in self.numbers() {
            let folder = self.root.join(number.to_string());
            if is_removed(&folder) {
                delete_sign_ins(&folder);
            }
        }
    }

    /// [`native_folder`].
    fn ready(&self, selector: &str) -> Result<PathBuf, String> {
        let folder = self.folder(selector).ok_or(
            "This Grok account is no longer on this computer. Choose another account for this chat, or sign in to it again in Settings > Accounts.",
        )?;
        let linked = self.link_shared(&folder);
        if folder != self.own && !self.shares_chats(&folder) {
            let why = linked.err().map(|error| format!(" ({error})"));
            return Err(format!(
                "This Grok account keeps chats of its own in {}, where the other accounts can't find them{}. Move them to {} and start the chat again.",
                folder.join("sessions").display(),
                why.unwrap_or_default(),
                self.own.join("sessions").display(),
            ));
        }
        Ok(folder)
    }

    /// [`without_prefix`].
    fn without_prefix<'a>(&self, command: &'a str) -> &'a str {
        // Every number given out, also those of removed accounts: their folders stay.
        let added = self.numbers().into_iter();
        std::iter::once(self.own.clone())
            .chain(added.map(|number| self.root.join(number.to_string())))
            .find_map(|folder| command.strip_prefix(&command_prefix(&folder)))
            .unwrap_or(command)
    }

    /// Whether what a chat on `folder` says lands where every account finds it.
    fn shares_chats(&self, folder: &Path) -> bool {
        let real = |path: PathBuf| fs::canonicalize(path).ok();
        let shared = real(self.own.join("sessions"));
        shared.is_some() && shared == real(folder.join("sessions"))
    }

    /// Every account folder, also before the first one was added.
    fn known(&self) -> Vec<(String, PathBuf)> {
        let all = self.all();
        if all.is_empty() {
            vec![(OWN.to_string(), self.own.clone())]
        } else {
            all
        }
    }

    /// Links what every account shares into `folder`; what already stands there is left alone.
    /// Runs again before each start, so a folder Grok Build made since is shared too.
    pub(crate) fn link_shared(&self, folder: &Path) -> io::Result<()> {
        if folder == self.own {
            return Ok(());
        }
        fs::create_dir_all(&self.own)?;
        for name in SHARED_FOLDERS {
            let (shared, link) = (self.own.join(name), folder.join(name));
            // Made here, or Grok Build would make one of its own in this account alone.
            let made = fs::create_dir_all(&shared);
            // An empty folder of the account's own gives way; one with something in it never does.
            if fs::symlink_metadata(&link).is_ok()
                && (is_link(&link) || fs::remove_dir(&link).is_err())
            {
                continue;
            }
            made?;
            super::hub::launch::create_strict_link(&shared, &link, true)?;
        }
        for name in SHARED_FILES {
            let (shared, link) = (self.own.join(name), folder.join(name));
            if let Ok(about) = fs::symlink_metadata(&link) {
                if !about.is_file() {
                    continue;
                }
                // Grok Build saves by renaming a new file over the old one, which can end the
                // link: what it wrote goes back to the shared file.
                same_words(&shared, &link)?;
                #[cfg(unix)]
                fs::remove_file(&link)?;
                #[cfg(not(unix))]
                continue;
            }
            #[cfg(unix)]
            super::hub::launch::create_strict_link(&shared, &link, false)?;
            // Windows links files only with a right most people don't have: a second name for the
            // same file then, and nothing for one that isn't there yet.
            #[cfg(not(unix))]
            if shared.is_file()
                && super::hub::launch::create_strict_link(&shared, &link, false).is_err()
            {
                let _ = fs::hard_link(&shared, &link);
            }
        }
        Ok(())
    }
}

fn is_link(path: &Path) -> bool {
    // A junction is a folder to Windows and a link here.
    fs::symlink_metadata(path).is_ok_and(|about| about.file_type().is_symlink())
}

fn is_removed(folder: &Path) -> bool {
    fs::symlink_metadata(folder.join(REMOVED)).is_ok()
}

fn delete_sign_ins(folder: &Path) {
    for name in SIGN_IN_FILES.into_iter().chain([MCP_SIGN_INS]) {
        let _ = fs::remove_file(folder.join(name));
    }
}

/// Gives two copies of a file the words of the one written last; the other words stay beside the
/// shared file as `….bak`.
fn same_words(shared: &Path, copy: &Path) -> io::Result<()> {
    let read = |path: &Path| match fs::read(path) {
        Ok(words) => Ok(Some(words)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    let written = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
    let (ours, theirs) = (read(shared)?, read(copy)?);
    if ours == theirs {
        return Ok(());
    }
    let newer = ours.is_none() || (theirs.is_some() && written(copy) > written(shared));
    let (words, older, from, target) = if newer {
        (theirs, ours, copy, shared)
    } else {
        (ours, theirs, shared, copy)
    };
    if let Some(older) = older {
        let mut backup = shared.as_os_str().to_owned();
        backup.push(".bak");
        super::hub::launch::write_private(Path::new(&backup), &older)?;
    }
    // A file the user keeps elsewhere and links in their own Grok folder stays linked.
    let target = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    // A script (statusline.sh) stays one that can be run.
    let rights = fs::metadata(&target)
        .or_else(|_| fs::metadata(from))
        .map(|about| about.permissions());
    super::hub::launch::write_private(&target, &words.unwrap_or_default())?;
    fs::set_permissions(&target, rights?)
}

/// Moves the sign-in Grok Build wrote in `from` over the one in `to`.
fn replace_sign_in(from: &Path, to: &Path) -> io::Result<()> {
    for name in SIGN_IN_FILES {
        // A sign-in file the user keeps elsewhere and links here stays linked.
        let target = to.join(name);
        let target = fs::canonicalize(&target).unwrap_or(target);
        match fs::rename(from.join(name), target) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Removes the folder of a sign-in that became no account, without following its links. One that
/// holds something the accounts share, in a folder of its own, only loses its sign-ins.
fn remove_folder(folder: &Path) {
    let inside: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    for link in inside.iter().filter(|path| is_link(path)) {
        if fs::remove_file(link).is_err() {
            let _ = fs::remove_dir(link);
        }
    }
    let keeps_something = SHARED_FOLDERS.iter().any(|name| {
        let path = folder.join(name);
        fs::symlink_metadata(&path).is_ok() && fs::remove_dir(&path).is_err()
    });
    if keeps_something || inside.iter().any(|path| is_link(path)) {
        delete_sign_ins(folder);
        return;
    }
    let _ = fs::remove_dir_all(folder);
}

/// Who `folder` is signed in as, the same on every computer: xAI's id of the person, else the
/// email. A team's sign-in is another account than the same person's own.
pub(crate) fn identity_in(folder: &Path) -> Option<String> {
    let person = grok::person_in(folder)?;
    let id = if person.user_id.is_empty() {
        person.email.to_lowercase()
    } else {
        person.user_id
    };
    (!id.is_empty()).then(|| {
        if person.team {
            format!("{id}:team")
        } else {
            id
        }
    })
}

/// Every Grok account of this computer with its usage, read side by side.
pub(crate) fn discover() -> Vec<DiscoveredAccount> {
    let homes = Homes::here();
    homes.clear_removed();
    std::thread::scope(|scope| {
        let tasks: Vec<_> = homes
            .all()
            .into_iter()
            .map(|(selector, folder)| {
                std::thread::Builder::new()
                    .name("gx-account-grok".to_string())
                    .spawn_scoped(scope, move || read_account(selector, &folder))
            })
            .collect();
        tasks
            .into_iter()
            .filter_map(|task| task.ok()?.join().ok())
            .collect()
    })
}

fn read_account(selector: String, folder: &Path) -> DiscoveredAccount {
    let mut account = signed_out(selector);
    if let Some(person) = grok::person_in(folder) {
        account.name = grok::display_name(&person.email, &person.name);
        account.email = person.email;
    }
    account.identity = identity_in(folder).unwrap_or_default();
    if super::store::user_disabled(Provider::Grok, &account.selector) {
        account.status = "disabled".into();
    } else if !account.identity.is_empty() {
        let read = grok::read_folder(folder);
        // Re-verify the folder's login after reading so a sign-in switch mid-read never attaches
        // one account's usage to another.
        if identity_in(folder).as_deref() != Some(account.identity.as_str()) {
            account.status = "identityChanged".into();
            account.usage_error = Some(
                "This Grok folder's sign-in changed while reading usage. Refresh Accounts.".into(),
            );
            return account;
        }
        if !read.signed_out {
            account.status = "ready".into();
            if read.error.is_none() {
                account.usage_updated_at = Some(chrono::Utc::now().to_rfc3339());
            }
        }
        account.usage = read.usage;
        account.usage_error = read.error;
    }
    account
}

/// The account numbered `selector` with nobody signed in.
pub(super) fn signed_out(selector: String) -> DiscoveredAccount {
    DiscoveredAccount {
        provider: Provider::Grok,
        selector,
        identity: String::new(),
        name: String::new(),
        email: String::new(),
        status: "loginRequired".into(),
        shared_history: true,
        usage: Vec::new(),
        reset_credits: None,
        reset_credit_details: None,
        reset_credits_error: None,
        usage_updated_at: None,
        usage_error: None,
        usage_stale: false,
        plan: None,
        login_ends_at: None,
        long_token: false,
    }
}

/// Why an added account can't run a chat now: Grok Build's own sandbox is on.
///
/// CDXC:AgentProviders 2026-12-30 WHY:
/// Tried with grok 1.0.116: with a profile other than `off` it refuses to start in a folder whose
/// settings or hooks are links, and with copies of those it may not write to the linked `sessions`
/// ("Couldn't create session: Permission denied"). Chats every account can go on with and that
/// sandbox exclude each other, so the start says so instead of failing in Grok Build's words.
pub(crate) fn sandbox_refusal(selector: &str) -> Option<&'static str> {
    if selector == OWN {
        return None;
    }
    let from_config = || {
        let config = fs::read_to_string(grok::grok_home().join("config.toml")).ok()?;
        sandbox_profile(&config)
    };
    let profile = std::env::var("GROK_SANDBOX")
        .ok()
        .filter(|profile| !profile.trim().is_empty())
        .or_else(from_config)?;
    (!matches!(profile.trim(), "off" | "devbox")).then_some(
        "Grok Build's sandbox is on, and it only allows the account Grok Build is signed in to itself. Use that account, or turn the sandbox off in Grok Build's settings.",
    )
}

/// `[sandbox] profile` of Grok Build's settings file.
fn sandbox_profile(config: &str) -> Option<String> {
    let config = config.parse::<toml_edit::DocumentMut>().ok()?;
    Some(config.get("sandbox")?.get("profile")?.as_str()?.to_string())
}

/// What a command starts with to run Grok Build in `folder`, trailing space included.
pub(crate) fn command_prefix(folder: &Path) -> String {
    let folder = folder.to_string_lossy();
    if cfg!(windows) {
        format!("$env:GROK_HOME='{}'; ", folder.replace('\'', "''"))
    } else {
        format!(
            "GROK_HOME={} ",
            crate::agents::quote_shell_arg(folder.as_ref())
        )
    }
}

/// `command` without the account folder [`command_prefix`] put in front of it, also that of an
/// account that is gone. A folder the user chose for themselves stays: such a command picks its
/// own login (`launch::uses_own_login`).
pub(crate) fn without_prefix(command: &str) -> &str {
    if !command.contains("GROK_HOME") {
        return command;
    }
    Homes::here().without_prefix(command)
}

/// Whether `folder` is one Ghostex made for an added account.
pub(crate) fn is_added(folder: &Path) -> bool {
    folder.parent() == Some(root(&crate::paths::get_gxserver_paths(None)).as_path())
}

/// Whether `folder`, as a command names it, is an account's here, or was.
pub(crate) fn is_account_folder(folder: &str) -> bool {
    let folder = Path::new(folder.trim().trim_matches(['\'', '"']));
    is_added(folder) || Homes::here().all().iter().any(|(_, known)| known == folder)
}

/// The folder a chat on account `selector` runs Grok Build in, with its links made whole, or why
/// it can't: never another account, and never one whose chats the others would not find.
pub(crate) fn native_folder(selector: &str) -> Result<PathBuf, String> {
    Homes::here().ready(selector)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign_in(folder: &Path, user: &str, email: &str) {
        fs::create_dir_all(folder).unwrap();
        let entry = serde_json::json!({ "https://auth.x.ai::made-up": {
            "key": "made-up", "user_id": user, "email": email,
            "first_name": "Made", "last_name": "Up", "principal_type": "user",
            "expires_at": "2020-01-01T00:00:00Z",
        }});
        fs::write(folder.join("auth.json"), entry.to_string()).unwrap();
    }

    fn homes(dir: &Path) -> Homes {
        let own = dir.join("own");
        sign_in(&own, "user-a", "a@example.com");
        Homes::at(dir.join("accounts"), own)
    }

    #[test]
    fn nothing_is_listed_until_an_account_was_added() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        assert!(homes.all().is_empty());
        let new = homes.prepare_new().unwrap();
        assert!(homes.all().is_empty());
        homes.drop_new(&new);
        assert!(!new.exists());
        assert!(homes.own.join("sessions").is_dir());
    }

    #[test]
    fn a_second_person_gets_a_folder_that_shares_all_but_the_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        let new = homes.prepare_new().unwrap();
        sign_in(&new, "user-b", "b@example.com");
        assert_eq!(homes.keep(&new, None, None).unwrap(), "2");
        let folder = homes.folder("2").unwrap();
        fs::write(folder.join("sessions/chat"), "said").unwrap();
        assert_eq!(
            fs::read_to_string(homes.own.join("sessions/chat")).unwrap(),
            "said"
        );
        assert_eq!(identity_in(&folder).unwrap(), "user-b");
        assert_eq!(identity_in(&homes.own).unwrap(), "user-a");
        let numbers: Vec<_> = homes.all().into_iter().map(|(number, _)| number).collect();
        assert_eq!(numbers, ["1", "2"]);
    }

    #[test]
    fn signing_in_to_a_known_account_keeps_its_number() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        for (user, number) in [("user-b", "2"), ("user-a", "1"), ("user-b", "2")] {
            let new = homes.prepare_new().unwrap();
            sign_in(&new, user, "x@example.com");
            assert_eq!(homes.keep(&new, None, None).unwrap(), number);
            assert!(!new.exists());
        }
        // The computer's own sign-in was not touched by adding the same person.
        assert_eq!(grok::person_in(&homes.own).unwrap().email, "a@example.com");
    }

    #[test]
    fn reconnecting_refuses_another_person() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        let new = homes.prepare_new().unwrap();
        sign_in(&new, "user-b", "b@example.com");
        homes.keep(&new, None, None).unwrap();
        for user in ["user-a", "user-c"] {
            let new = homes.prepare_new().unwrap();
            sign_in(&new, user, "x@example.com");
            assert!(homes.keep(&new, Some("2"), None).is_err());
            homes.drop_new(&new);
        }
        // Signed out, the folder names nobody, and the saved account still does.
        fs::remove_file(homes.folder("2").unwrap().join("auth.json")).unwrap();
        let new = homes.prepare_new().unwrap();
        sign_in(&new, "user-c", "c@example.com");
        assert!(homes.keep(&new, Some("2"), Some("user-b")).is_err());
        homes.drop_new(&new);
        let new = homes.prepare_new().unwrap();
        sign_in(&new, "user-b", "b@example.com");
        assert_eq!(homes.keep(&new, Some("2"), None).unwrap(), "2");
        assert_eq!(identity_in(&homes.folder("2").unwrap()).unwrap(), "user-b");
    }

    #[test]
    fn removing_an_unfinished_sign_in_never_empties_the_shared_folders() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        fs::create_dir_all(homes.own.join("sessions")).unwrap();
        fs::write(homes.own.join("sessions/kept"), "kept").unwrap();
        fs::write(homes.own.join("config.toml"), "kept").unwrap();
        let new = homes.prepare_new().unwrap();
        homes.drop_new(&new);
        // Only a sign-in's own folder is ever removed.
        homes.drop_new(&homes.own);
        assert!(homes.own.join("sessions/kept").is_file());
        assert!(homes.own.join("config.toml").is_file());
    }

    fn second(homes: &Homes) -> PathBuf {
        let new = homes.prepare_new().unwrap();
        sign_in(&new, "user-b", "b@example.com");
        homes.keep(&new, None, None).unwrap();
        homes.folder("2").unwrap()
    }

    #[test]
    fn removing_an_account_deletes_its_sign_ins_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        let folder = second(&homes);
        fs::write(folder.join("sessions/chat"), "said").unwrap();
        fs::write(folder.join("mcp_credentials.json"), "{}").unwrap();
        // The computer's own folder, and a number somebody else signed in to, stay.
        homes.remove(OWN, "user-a");
        homes.remove("2", "user-c");
        assert!(folder.join("auth.json").is_file());
        homes.remove("2", "user-b");
        assert!(!folder.join("auth.json").exists());
        assert!(!folder.join("mcp_credentials.json").exists());
        assert!(homes.own.join("auth.json").is_file());
        assert_eq!(homes.all().len(), 1);
        assert!(homes.ready("2").is_err());
        // A Grok Build still running there goes on saving where every account looks, and what it
        // signs in to again is deleted.
        fs::write(folder.join("sessions/later"), "said").unwrap();
        assert!(homes.own.join("sessions/chat").is_file());
        assert!(homes.own.join("sessions/later").is_file());
        sign_in(&folder, "user-b", "b@example.com");
        homes.clear_removed();
        assert!(!folder.join("auth.json").exists());
    }

    #[test]
    fn a_removed_accounts_number_never_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        second(&homes);
        homes.remove("2", "user-b");
        for (user, number) in [("user-c", "3"), ("user-b", "4")] {
            let new = homes.prepare_new().unwrap();
            sign_in(&new, user, "x@example.com");
            assert_eq!(homes.keep(&new, None, None).unwrap(), number);
        }
        assert!(homes.folder("2").is_none());
    }

    #[test]
    fn a_chat_starts_only_where_every_account_finds_it() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        let folder = second(&homes);
        assert_eq!(homes.ready("2").unwrap(), folder);
        let sessions = folder.join("sessions");
        fs::remove_file(&sessions)
            .or_else(|_| fs::remove_dir(&sessions))
            .unwrap();
        // An empty folder of its own gives way to the link, one with chats in it stays.
        fs::create_dir(&sessions).unwrap();
        assert!(homes.ready("2").is_ok());
        assert!(is_link(&sessions));
        fs::remove_file(&sessions)
            .or_else(|_| fs::remove_dir(&sessions))
            .unwrap();
        fs::create_dir(&sessions).unwrap();
        fs::write(sessions.join("chat"), "said").unwrap();
        assert!(homes.ready("2").is_err());
        homes.remove("2", "user-b");
        assert!(sessions.join("chat").is_file());
    }

    #[test]
    fn a_shared_folder_that_was_deleted_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        let folder = second(&homes);
        fs::remove_dir_all(homes.own.join("memory")).unwrap();
        homes.ready("2").unwrap();
        assert!(folder.join("memory").is_dir());
    }

    #[test]
    fn a_commands_account_folder_comes_off_also_when_it_was_removed() {
        let dir = tempfile::tempdir().unwrap();
        // A quote in the path is written differently in a command.
        let homes = homes(&dir.path().join("O'Brien"));
        let folder = second(&homes);
        homes.remove("2", "user-b");
        for folder in [homes.own.clone(), folder] {
            let command = format!("{}grok -m x", command_prefix(&folder));
            assert_eq!(homes.without_prefix(&command), "grok -m x");
        }
        let mine = format!("{}grok", command_prefix(&dir.path().join("mine")));
        assert_eq!(homes.without_prefix(&mine), mine);
    }

    #[cfg(unix)]
    #[test]
    fn a_script_saved_over_its_link_can_still_be_run() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        let shared = homes.own.join("statusline.sh");
        fs::write(&shared, "old").unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
        let folder = second(&homes);
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(folder.join("new"), "changed").unwrap();
        fs::rename(folder.join("new"), folder.join("statusline.sh")).unwrap();
        homes.link_shared(&folder).unwrap();
        assert_eq!(fs::read_to_string(&shared).unwrap(), "changed");
        let mode = fs::metadata(&shared).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        let kept = homes.own.join("statusline.sh.bak");
        assert_eq!(fs::read_to_string(kept).unwrap(), "old");
    }

    #[test]
    fn reads_which_sandbox_is_on() {
        assert_eq!(
            sandbox_profile("[sandbox]\nprofile = \"workspace\"\n").as_deref(),
            Some("workspace")
        );
        assert_eq!(sandbox_profile("[ui]\ntheme = \"dark\"\n"), None);
        assert_eq!(sandbox_refusal(OWN), None);
    }

    #[test]
    fn a_settings_file_saved_over_its_link_reaches_the_shared_one() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes(dir.path());
        fs::write(homes.own.join("config.toml"), "old").unwrap();
        fs::write(homes.own.join("disabled-hooks"), "one").unwrap();
        let folder = second(&homes);
        assert_eq!(
            fs::read_to_string(folder.join("disabled-hooks")).unwrap(),
            "one"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        // The way Grok Build saves: a new file renamed over the name.
        fs::write(folder.join("new"), "changed").unwrap();
        fs::rename(folder.join("new"), folder.join("config.toml")).unwrap();
        homes.link_shared(&folder).unwrap();
        assert_eq!(
            fs::read_to_string(homes.own.join("config.toml")).unwrap(),
            "changed"
        );
        fs::write(homes.own.join("config.toml"), "again").unwrap();
        homes.link_shared(&folder).unwrap();
        assert_eq!(
            fs::read_to_string(folder.join("config.toml")).unwrap(),
            "again"
        );
        assert!(!folder.join("mcp_credentials.json").exists());
    }
}
