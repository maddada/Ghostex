//! The `CODEX_HOME` a worker's Codex runs in: its own history, and everything else the normal
//! Codex folder's own, linked again at every start so a later change there reaches the workers.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use ghostex_paths::codex_workers::CodexWorkerDirs;
use sha2::{Digest, Sha256};
use toml_edit::{DocumentMut, InlineTable, Item, Value};

/// What makes a chat appear in a Codex folder's list.
const HISTORY_FOLDERS: [&str; 3] = ["sessions", "archived_sessions", "thread-writer-locks"];
const HISTORY_FILES: [&str; 2] = ["session_index.jsonl", "history.jsonl"];

/// Linked before they exist: Codex writes through the link, so a worker that signs in or saves a
/// setting first creates the normal folder's own file.
const ALWAYS_LINKED_FILES: [&str; 2] = ["config.toml", "auth.json"];
const LINKED_FILES: [&str; 5] = [
    "AGENTS.md",
    "AGENTS.override.md",
    "hooks.json",
    "managed_config.toml",
    ".env",
];

/// Made in the normal folder when missing, so what a worker adds (an approved command, a skill)
/// lands there. Codex makes the same ones itself.
const SHARED_FOLDERS: [&str; 3] = ["skills", "rules", "mcp-oauth-locks"];
const LINKED_FOLDERS: [&str; 7] = [
    "agents",
    "hooks",
    "memories",
    "plugins",
    "prompts",
    "themes",
    ".tmp/marketplaces",
];

/// The MCP sign-ins Codex keeps in a file when the computer has no keychain for them.
const MCP_SIGN_INS: &str = ".credentials.json";

/// What Codex's Windows sandbox knows about its two Windows users: their passwords, and that they are
/// set up. The passwords first: with only them shared, the sandbox still works.
const SANDBOX_FOLDERS: [&str; 2] = [".sandbox-secrets", ".sandbox"];
/// What each of them holds once a Codex folder's sandbox is set up.
const SANDBOX_READY: [&str; 2] = [
    ".sandbox/setup_marker.json",
    ".sandbox-secrets/sandbox_users.json",
];

/// Codex's own working files, which never come along when a setting names one.
const KEPT_APART: [&str; 10] = [
    MCP_SIGN_INS,
    "cache",
    "log",
    "packages",
    "secrets",
    "shell_snapshots",
    "tmp",
    ".tmp",
    "worktrees",
    "installation_id",
];

/// Names the normal folder a worker's home is a view of, inside that home.
const BASE_RECORD: &str = ".ghostex-codex-home";

pub(super) struct WorkerHome {
    pub(super) home: PathBuf,
    pub(super) history: PathBuf,
    /// `hooks.state` as one `-c` value, when the normal folder trusts any hook.
    pub(super) hook_trust: Option<String>,
}

/// The normal Codex folder `home` is a view of, when it is a worker's home.
pub(super) fn base_of(dirs: &CodexWorkerDirs, home: &Path) -> Option<PathBuf> {
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if real(home).parent()? != real(&dirs.homes()) {
        return None;
    }
    let base = fs::read_to_string(home.join(BASE_RECORD)).ok()?;
    Some(PathBuf::from(base.trim())).filter(|base| base.is_absolute())
}

/// Brings the worker's view of `base` up to date and returns it.
pub(super) fn prepare(dirs: &CodexWorkerDirs, base: &Path) -> io::Result<WorkerHome> {
    let history = dirs.history();
    let home = dirs.homes().join(home_name(base));
    for folder in [&dirs.root, &history, &dirs.homes(), &home] {
        private_folder(folder)?;
    }
    // Two workers of one account start at once: the second waits for the first's links.
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dirs.root.join(".lock"))?;
    lock.lock()?;

    let record = home.join(BASE_RECORD);
    let base_text = base.to_string_lossy();
    if fs::read_to_string(&record).ok().as_deref() != Some(base_text.as_ref()) {
        fs::write(&record, base_text.as_bytes())?;
    }

    for folder in HISTORY_FOLDERS {
        private_folder(&history.join(folder))?;
        link(&history.join(folder), &home.join(folder), Kind::Folder)?;
    }
    for file in HISTORY_FILES {
        private_file(&history.join(file))?;
        link(&history.join(file), &home.join(file), Kind::File)?;
    }

    for file in ALWAYS_LINKED_FILES {
        link(&base.join(file), &home.join(file), Kind::File)?;
    }
    for folder in SHARED_FOLDERS {
        fs::create_dir_all(base.join(folder))?;
        link(&base.join(folder), &home.join(folder), Kind::Folder)?;
    }
    drop_stale_links(base, &home);
    private_folder(&home.join(".tmp"))?;
    let mut named: BTreeSet<String> = LINKED_FILES
        .iter()
        .chain(LINKED_FOLDERS.iter())
        .map(|name| (*name).to_string())
        .collect();
    let configs = config_files(base);
    for config in &configs {
        named.extend(config.file_name().map(|name| name.to_string_lossy().into()));
        named.extend(named_beside(base, config));
    }
    for name in named {
        if ALWAYS_LINKED_FILES.contains(&name.as_str()) {
            continue;
        }
        let target = base.join(&name);
        match fs::metadata(&target) {
            Ok(meta) if meta.is_dir() => link(&target, &home.join(&name), Kind::Folder)?,
            Ok(_) => link(&target, &home.join(&name), Kind::File)?,
            Err(_) => {}
        }
    }
    share_mcp_sign_ins(base, &home);
    if cfg!(windows) {
        share_sandbox(base, &home);
    }

    Ok(WorkerHome {
        hook_trust: hook_trust(base, &home),
        home,
        history,
    })
}

/// `<folder name>-<hash of its path>`: readable, and one per normal folder.
fn home_name(base: &Path) -> String {
    let real = fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let name: String = real
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(40)
        .collect();
    let hash = Sha256::digest(real.to_string_lossy().as_bytes());
    let hash: String = hash[..4].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{name}-{hash}")
}

#[derive(Clone, Copy)]
enum Kind {
    File,
    Folder,
}

fn private_folder(folder: &Path) -> io::Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn private_file(file: &Path) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(file).map(drop)
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// Makes `at` a link to `target`, replacing what is there. Only ever called inside a worker's
/// home, where anything else at that name is Codex's own cache of it.
fn link(target: &Path, at: &Path, kind: Kind) -> io::Result<()> {
    if is_link(at) {
        if fs::read_link(at).is_ok_and(|current| current == target) {
            return Ok(());
        }
        remove_link(at)?;
    } else if let Ok(meta) = fs::symlink_metadata(at) {
        if meta.is_dir() {
            fs::remove_dir_all(at)?;
        } else {
            fs::remove_file(at)?;
        }
    }
    match kind {
        Kind::Folder => ghostex_agent_sync::fsx::create_dir_link(target, at).map(drop),
        // Never a copy where links are refused (Windows without Developer Mode): a copied login
        // is signed out by the first refresh.
        #[cfg(unix)]
        Kind::File => std::os::unix::fs::symlink(target, at),
        #[cfg(windows)]
        Kind::File => std::os::windows::fs::symlink_file(target, at),
    }
}

fn remove_link(at: &Path) -> io::Result<()> {
    #[cfg(windows)]
    if fs::remove_dir(at).is_ok() {
        return Ok(());
    }
    fs::remove_file(at)
}

/// Takes away the links to what the normal folder no longer has.
fn drop_stale_links(base: &Path, home: &Path) {
    let folders = [home.to_path_buf(), home.join(".tmp")];
    let entries = folders.iter().flat_map(fs::read_dir).flatten().flatten();
    for entry in entries {
        let path = entry.path();
        let kept = ALWAYS_LINKED_FILES
            .iter()
            .any(|name| entry.file_name() == **name);
        if !kept
            && is_link(&path)
            && fs::read_link(&path).is_ok_and(|target| target.starts_with(base))
            && !path.exists()
        {
            let _ = remove_link(&path);
        }
    }
}

/// CDXC:Coordinators 2026-12-18 WHY:
/// Measured on codex-cli 0.178.0: Codex refuses to save MCP sign-ins through a link, and with a copy the first refresh signs the other side out. It writes this file in place, so a hard link keeps both on one file. Where one can't be made (another disk) the file is left out: the worker then asks for that sign-in, which is better than signing the user out. A keychain's sign-ins are shared already, since Codex files those by server, not by folder.
fn share_mcp_sign_ins(base: &Path, home: &Path) {
    let (theirs, ours) = (base.join(MCP_SIGN_INS), home.join(MCP_SIGN_INS));
    // Codex can save the file anew, and an old hard link would then keep the old sign-ins.
    if same_file(&theirs, &ours) {
        return;
    }
    let _ = fs::remove_file(&ours);
    if theirs.is_file() {
        // A link of the user's own is followed first: a hard link to a link is still a link.
        let theirs = fs::canonicalize(&theirs).unwrap_or(theirs);
        let _ = fs::hard_link(theirs, ours);
    }
}

/// Lets the worker use the sandbox the normal folder has set up, instead of setting up its own.
///
/// CDXC:Coordinators 2027-01-01 WHY:
/// GitHub #3609: Codex's sandbox on Windows runs commands as two Windows users that belong to the whole computer, but keeps their passwords in each `CODEX_HOME`, and setting one folder up gives both users new passwords (openai/codex#40627). So a worker's home with a sandbox of its own broke the normal folder's, and Codex there asked for administrator approval again and again.
/// Only once the normal folder's sandbox is ready. Setting up through a link works, but Codex then puts the folder's rights on the link and not on the folder behind it (tried with 0.179.0 on Windows 11). And the service that Codex's desktop app installs refuses a link altogether (codex-rs/windows-sandbox-rs `open_directory_no_reparse`). Until then the worker sets up its own. Two Codex accounts' folders still take the sandbox from each other; only Codex can change that.
fn share_sandbox(base: &Path, home: &Path) {
    let ready = SANDBOX_READY.iter().all(|file| base.join(file).is_file());
    for folder in SANDBOX_FOLDERS {
        let (theirs, ours) = (base.join(folder), home.join(folder));
        let shared = if ready {
            link_in_place_of(&theirs, &ours)
        } else if is_link(&ours) {
            remove_link(&ours)
        } else {
            Ok(())
        };
        if let Err(error) = shared {
            // The worker's Codex then goes on with what its home has.
            eprintln!(
                "ghostex: the Codex sandbox of {} is not shared: {error}",
                base.display()
            );
            return;
        }
    }
}

/// `link`, but a folder that is in use or can't be linked stays whole.
fn link_in_place_of(target: &Path, at: &Path) -> io::Result<()> {
    if is_link(at) || fs::symlink_metadata(at).is_err() {
        return link(target, at, Kind::Folder);
    }
    let mut aside = at.as_os_str().to_owned();
    aside.push(".before");
    let aside = PathBuf::from(aside);
    let _ = fs::remove_dir_all(&aside);
    fs::rename(at, &aside)?;
    if let Err(error) = link(target, at, Kind::Folder) {
        let _ = fs::rename(&aside, at);
        return Err(error);
    }
    let _ = fs::remove_dir_all(&aside);
    Ok(())
}

#[cfg(unix)]
fn same_file(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(left), Ok(right)) = (fs::metadata(left), fs::symlink_metadata(right)) else {
        return false;
    };
    (left.dev(), left.ino()) == (right.dev(), right.ino())
}

/// Not worth asking Windows: the link is made again each time.
#[cfg(windows)]
fn same_file(_: &Path, _: &Path) -> bool {
    false
}

/// `config.toml` and every profile's `<name>.config.toml`.
fn config_files(base: &Path) -> Vec<PathBuf> {
    let mut files = vec![base.join("config.toml")];
    files.extend(
        fs::read_dir(base)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().ends_with(".config.toml"))
            }),
    );
    files
}

/// What a config names by a path relative to its own folder, as the entry of that folder it
/// starts with (`prompts-mine/base.md` gives `prompts-mine`). Codex refuses to start when such a
/// file is missing, and looks for it in `CODEX_HOME`.
fn named_beside(base: &Path, config: &Path) -> Vec<String> {
    let Some(document) = read_config(config) else {
        return Vec::new();
    };
    let mut texts = Vec::new();
    texts_in(document.as_item(), &mut texts);
    texts
        .iter()
        .filter(|text| text.len() < 400 && !text.contains('\n'))
        .filter_map(|text| {
            let mut parts = Path::new(text.as_str())
                .components()
                .filter(|part| *part != Component::CurDir);
            let Some(Component::Normal(first)) = parts.next() else {
                return None;
            };
            Some(first.to_string_lossy().into_owned())
        })
        .filter(|name| {
            !HISTORY_FOLDERS.contains(&name.as_str())
                && !HISTORY_FILES.contains(&name.as_str())
                && !KEPT_APART.contains(&name.as_str())
                && !name.contains(".sqlite")
                && base.join(name).exists()
        })
        .collect()
}

fn texts_in(item: &Item, found: &mut Vec<String>) {
    match item {
        Item::None => {}
        Item::Value(value) => texts_in_value(value, found),
        Item::Table(table) => table.iter().for_each(|(_, item)| texts_in(item, found)),
        Item::ArrayOfTables(tables) => tables
            .iter()
            .flat_map(|table| table.iter())
            .for_each(|(_, item)| texts_in(item, found)),
    }
}

fn texts_in_value(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.value().clone()),
        Value::Array(values) => values.iter().for_each(|value| texts_in_value(value, found)),
        Value::InlineTable(table) => table
            .iter()
            .for_each(|(_, value)| texts_in_value(value, found)),
        _ => {}
    }
}

pub(super) fn read_config(path: &Path) -> Option<DocumentMut> {
    fs::read_to_string(path).ok()?.parse().ok()
}

/// CDXC:AgentHooks 2026-12-18 WHY:
/// Codex files a hook's trust under the path of the `hooks.json` or `config.toml` it read, which in a worker's home is the link's own path, so every hook there was untrusted (measured on codex-cli 0.178.0). The normal folder's trust is handed over on the command line under the worker's paths instead of being written into the user's `config.toml`.
/// SEE-ALSO: server/src/agent_hooks/codex_trust.rs (`codex_hook_key_source`, the two spellings a normal folder's own keys have).
fn hook_trust(base: &Path, home: &Path) -> Option<String> {
    let document = read_config(&base.join("config.toml"))?;
    let state = document
        .get("hooks")?
        .as_table_like()?
        .get("state")?
        .as_table_like()?;
    let plain = |path: &Path| {
        let text = path.to_string_lossy().into_owned();
        text.strip_prefix(r"\\?\")
            .map(str::to_string)
            .unwrap_or(text)
    };
    let real = |path: &Path| plain(&fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    let spellings = [plain(base), real(base)];
    let ours = real(home);
    let mut trusted = InlineTable::new();
    for (key, record) in state.iter() {
        let rest = spellings
            .iter()
            .filter_map(|base| key.strip_prefix(base.as_str()))
            .find(|rest| rest.starts_with(['/', '\\']));
        let record = record.clone().into_value().ok();
        if let (Some(rest), Some(mut record)) = (rest, record) {
            record.decor_mut().clear();
            trusted.insert(format!("{ours}{rest}"), record);
        }
    }
    (!trusted.is_empty()).then(|| Value::InlineTable(trusted).to_string().trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_up(home: &Path, password: &str) {
        for (file, text) in SANDBOX_READY.iter().zip(["{}", password]) {
            fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
            fs::write(home.join(file), text).unwrap();
        }
    }

    fn password(home: &Path) -> String {
        fs::read_to_string(home.join(SANDBOX_READY[1])).unwrap_or_default()
    }

    #[test]
    fn a_worker_uses_the_normal_folders_sandbox_once_that_one_is_set_up() {
        let root = tempfile::tempdir().unwrap();
        let (base, home) = (root.path().join("base"), root.path().join("home"));
        fs::create_dir_all(&base).unwrap();
        set_up(&home, "the worker's own");

        share_sandbox(&base, &home);
        assert_eq!(password(&home), "the worker's own");

        set_up(&base, "the normal folder's");
        share_sandbox(&base, &home);
        share_sandbox(&base, &home);
        assert_eq!(password(&home), "the normal folder's");
        assert!(!home.join(".sandbox-secrets.before").exists());

        // What the worker's Codex saves there reaches the normal folder.
        fs::write(home.join(SANDBOX_READY[1]), "new").unwrap();
        assert_eq!(password(&base), "new");
    }

    #[test]
    fn a_sandbox_that_is_no_longer_set_up_is_let_go_and_kept() {
        let root = tempfile::tempdir().unwrap();
        let (base, home) = (root.path().join("base"), root.path().join("home"));
        fs::create_dir_all(&home).unwrap();
        set_up(&base, "the normal folder's");
        share_sandbox(&base, &home);
        fs::remove_file(base.join(SANDBOX_READY[0])).unwrap();

        share_sandbox(&base, &home);
        assert!(!home.join(".sandbox").exists() && !home.join(".sandbox-secrets").exists());
        assert_eq!(password(&base), "the normal folder's");
    }

    #[test]
    fn a_folder_that_cannot_be_linked_stays_whole() {
        let root = tempfile::tempdir().unwrap();
        let at = root.path().join("own");
        fs::create_dir_all(at.join("in")).unwrap();
        fs::write(root.path().join("own.before"), "in the way").unwrap();

        assert!(link_in_place_of(&root.path().join("target"), &at).is_err());
        assert!(at.join("in").is_dir());
    }
}
