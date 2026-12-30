//! Where the conversations of an account kept apart live, and the way there and back.
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! Claude Swap deletes an account's whole profile folder when its login turns out to be signed out (`_cleanup_failed_session`) and when the account is removed, so a private `projects/` inside that folder would go with it. The account's conversations and project memory live in a folder of Ghostex's own instead, and the profile only links there. Claude Swap leaves a link it did not make alone, with `--share-history` too, so a plain `cswap run` and an older Ghostex keep the account apart as well. Its record of links it made (`.cswap-shared.json`) must not name them, or `--no-share-history` takes them out as its own.
//! Codex Swap never deletes an account's folder, so a Codex account keeps its history there (`xswap run <N> --no-share-history`).

use std::collections::HashSet;
use std::fs;
use std::io::{self, ErrorKind, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::accounts::hub::launch::{
    is_link, private_dir, profile_is_quiescent, remove_link_only, share_claude_home, write_private,
};

/// The history items Claude Swap can link into a profile: name and whether it is a folder.
const HISTORY: [(&str, bool); 2] = [("projects", true), ("history.jsonl", false)];
const SWAP_MANIFEST: &str = ".cswap-shared.json";
const FOLDER: &str = "account-history";

/// The folder of the account `id`'s own Claude history.
pub(crate) fn store(data_dir: &Path, id: &str) -> PathBuf {
    let short: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .take(31)
        .collect();
    data_dir.join(FOLDER).join(short)
}

/// Every such folder's `projects`, for the readers of conversations: a profile Claude Swap just
/// deleted has no link to them until the account's next start.
pub(crate) fn project_roots(data_dir: &Path) -> Vec<PathBuf> {
    let folders = fs::read_dir(data_dir.join(FOLDER)).into_iter().flatten();
    folders
        .flatten()
        .map(|folder| folder.path().join("projects"))
        .filter(|projects| projects.is_dir())
        .collect()
}

/// Whether the profile already reads and writes its history in `store`.
fn is_settled(store: &Path, profile: &Path) -> bool {
    let own = |name: &str| leads_to(&profile.join(name), &store.join(name));
    own("projects") && (own("history.jsonl") || !is_link(&profile.join("history.jsonl")))
}

fn leads_to(link: &Path, target: &Path) -> bool {
    is_link(link)
        && matches!((fs::canonicalize(link), fs::canonicalize(target)), (Ok(a), Ok(b)) if a == b)
}

/// Points the profile's history at `store`. What the profile kept itself moves there; what it
/// linked to stays where it is. Nothing changes while a Claude runs in the profile.
pub(crate) fn settle(store: &Path, profile: &Path) -> Result<(), String> {
    if is_settled(store, profile) {
        return Ok(());
    }
    profile_is_quiescent(profile)?;
    let failed = |error: io::Error| error.to_string();
    private_dir(&store.join("projects")).map_err(failed)?;
    private_dir(profile).map_err(failed)?;
    forget_in_manifest(profile).map_err(failed)?;
    for (name, _) in HISTORY {
        let item = profile.join(name);
        if is_link(&item) && !leads_to(&item, &store.join(name)) {
            remove_link_only(&item).map_err(failed)?;
        }
    }
    // Moves a folder the profile kept itself, then links, as a hub's profile is linked.
    share_claude_home(store, profile);
    if !is_settled(store, profile) {
        return Err(format!(
            "{} could not be linked",
            profile.join("projects").display()
        ));
    }
    Ok(())
}

/// Takes the profile's links to `store` out, so Claude Swap links the shared history at the next
/// start.
pub(crate) fn unsettle(store: &Path, profile: &Path) -> io::Result<()> {
    for (name, _) in HISTORY {
        let item = profile.join(name);
        if leads_to(&item, &store.join(name)) {
            remove_link_only(&item)?;
        }
    }
    Ok(())
}

fn forget_in_manifest(profile: &Path) -> io::Result<()> {
    let path = profile.join(SWAP_MANIFEST);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    // One Claude Swap cannot read either counts as empty there.
    let Ok(mut manifest) = serde_json::from_str::<Value>(&text) else {
        return Ok(());
    };
    let Some(items) = manifest.get_mut("items").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let before = items.len();
    items.retain(|item| !HISTORY.iter().any(|(name, _)| *item == json!(name)));
    if items.len() == before {
        return Ok(());
    }
    write_private(&path, manifest.to_string().as_bytes())
}

/// What bringing an account's own history back found.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Brought {
    /// The folder everything stays in as well.
    pub kept_in: PathBuf,
    /// Files both sides had with different content (a project's memory): the shared one stays.
    pub different: usize,
}

/// Gives every conversation in `store` a second name under `claude_home` and sets `store` aside
/// as a copy. Nothing is deleted on either side.
pub(crate) fn bring_back(store: &Path, claude_home: &Path) -> io::Result<Option<Brought>> {
    if !store.is_dir() {
        return Ok(None);
    }
    let mut different = 0;
    add_tree(
        &store.join("projects"),
        &claude_home.join("projects"),
        &mut different,
    )?;
    add_lines(
        &store.join("history.jsonl"),
        &claude_home.join("history.jsonl"),
    )?;
    let name = store.file_name().unwrap_or_default().to_string_lossy();
    let copies = store
        .parent()
        .and_then(Path::parent)
        .unwrap_or(store)
        .join(format!("{FOLDER}-copies"));
    private_dir(&copies)?;
    let now = chrono::Utc::now().format("%Y%m%d-%H%M%S%3f");
    let kept_in = free_name(&copies, &format!("{name}-{now}"));
    fs::rename(store, &kept_in)?;
    Ok(Some(Brought { kept_in, different }))
}

/// `name` in `folder`, or `name-2` and so on: the clock can say the same time twice.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let free = |path: &PathBuf| fs::symlink_metadata(path).is_err();
    let numbered = (2..).map(|n| folder.join(format!("{name}-{n}")));
    std::iter::once(folder.join(name))
        .chain(numbered)
        .find(free)
        .unwrap_or_else(|| folder.join(name))
}

fn add_tree(from: &Path, to: &Path, different: &mut usize) -> io::Result<()> {
    let entries = match fs::read_dir(from) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        let (own, shared) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            add_tree(&own, &shared, different)?;
        } else if kind.is_file() {
            *different += usize::from(!add_file(&own, &shared)?);
        }
    }
    Ok(())
}

/// Makes `own` readable at `shared` too. False when both exist and went different ways.
pub(crate) fn add_file(own: &Path, shared: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(shared) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if let Some(folder) = shared.parent() {
                private_dirs(folder)?;
            }
            second_name(own, shared)?;
            return Ok(true);
        }
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let (own_len, shared_len) = (fs::metadata(own)?.len(), fs::metadata(shared)?.len());
    if !same_start(own, shared, own_len.min(shared_len))? {
        return Ok(false);
    }
    if own_len > shared_len {
        // Written on, never replaced: another account's Claude may have it open.
        let mut rest = fs::File::open(own)?;
        rest.seek(SeekFrom::Start(shared_len))?;
        let mut file = fs::OpenOptions::new().append(true).open(shared)?;
        io::copy(&mut rest, &mut file)?;
        file.sync_all()?;
    }
    Ok(true)
}

fn same_start(a: &Path, b: &Path, length: u64) -> io::Result<bool> {
    let mut a = io::BufReader::new(fs::File::open(a)?).take(length);
    let mut b = io::BufReader::new(fs::File::open(b)?).take(length);
    let (mut left, mut right) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..read])?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

/// A hard link, or a copy where the two folders are on different disks.
fn second_name(own: &Path, shared: &Path) -> io::Result<()> {
    if fs::hard_link(own, shared).is_ok() {
        return Ok(());
    }
    let mut from = fs::File::open(own)?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut to = options.open(shared)?;
    let copied = io::copy(&mut from, &mut to).and_then(|_| to.sync_all());
    copied.inspect_err(|_| {
        let _ = fs::remove_file(shared);
    })
}

fn private_dirs(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

fn add_lines(own: &Path, shared: &Path) -> io::Result<()> {
    let own = match fs::read(own) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let before = match fs::read(shared) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let mut seen: HashSet<&[u8]> = before.split(|byte| *byte == b'\n').collect();
    let mut added = Vec::new();
    for line in own.split(|byte| *byte == b'\n') {
        if !line.is_empty() && seen.insert(line) {
            added.extend_from_slice(line);
            added.push(b'\n');
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    if before.last().is_some_and(|last| *last != b'\n') {
        added.insert(0, b'\n');
    }
    if let Some(folder) = shared.parent() {
        private_dirs(folder)?;
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(shared)?;
    file.write_all(&added)?;
    file.sync_all()
}

/// Gives a conversation from before the account was kept apart (`source`, with what Claude keeps
/// beside it) a second name in the account's own history, so it goes on there. One the account
/// has already is left alone.
pub(crate) fn bring_conversation(source: &Path, own_root: &Path, below: &Path) -> io::Result<()> {
    let dest = own_root.join(below);
    if fs::symlink_metadata(&dest).is_err() {
        add_file(source, &dest)?;
    }
    // A Claude conversation's subagents and saved tool output are in a folder of its name.
    let mut different = 0;
    add_tree(
        &source.with_extension(""),
        &dest.with_extension(""),
        &mut different,
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct Folders {
        _dir: tempfile::TempDir,
        claude: PathBuf,
        profile: PathBuf,
        store: PathBuf,
    }

    /// `~/.claude` with one conversation, and a profile Claude Swap linked to it.
    fn folders() -> Folders {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (claude, profile) = (root.join("claude"), root.join("swap/sessions/2-a"));
        write(&claude.join("projects/p/old.jsonl"), "old\n");
        write(&claude.join("history.jsonl"), "prompt\n");
        fs::create_dir_all(&profile).unwrap();
        for (name, _) in HISTORY {
            std::os::unix::fs::symlink(claude.join(name), profile.join(name)).unwrap();
        }
        write(
            &profile.join(SWAP_MANIFEST),
            r#"{"items":["settings.json","projects","history.jsonl"],"mode":"symlink"}"#,
        );
        let store = store(
            &root.join("data"),
            "claude-0123456789abcdef0123456789abcdef",
        );
        Folders {
            _dir: dir,
            claude,
            profile,
            store,
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(path: PathBuf) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn keeping_apart_takes_out_the_links_and_nothing_else() {
        let f = folders();
        settle(&f.store, &f.profile).unwrap();
        write(&f.profile.join("projects/p/new.jsonl"), "new\n");
        assert_eq!(read(f.store.join("projects/p/new.jsonl")), "new\n");
        assert!(!f.claude.join("projects/p/new.jsonl").exists());
        assert_eq!(read(f.claude.join("projects/p/old.jsonl")), "old\n");
        assert_eq!(read(f.claude.join("history.jsonl")), "prompt\n");
        let manifest = read(f.profile.join(SWAP_MANIFEST));
        assert!(manifest.contains("settings.json") && !manifest.contains("projects"));
    }

    #[test]
    fn a_profile_claude_swap_deleted_loses_no_conversation() {
        let f = folders();
        settle(&f.store, &f.profile).unwrap();
        write(&f.profile.join("projects/p/new.jsonl"), "new\n");
        fs::remove_dir_all(&f.profile).unwrap();
        // The rebuilt profile first kept a folder of its own.
        write(&f.profile.join("projects/p/later.jsonl"), "later\n");
        settle(&f.store, &f.profile).unwrap();
        assert_eq!(read(f.profile.join("projects/p/new.jsonl")), "new\n");
        assert_eq!(read(f.profile.join("projects/p/later.jsonl")), "later\n");
    }

    #[test]
    fn a_running_claude_keeps_everything_as_it_is() {
        let f = folders();
        let pid = std::process::id();
        write(
            &f.profile.join("sessions/1.json"),
            &json!({ "pid": pid }).to_string(),
        );
        assert!(settle(&f.store, &f.profile).is_err());
        assert!(leads_to(
            &f.profile.join("projects"),
            &f.claude.join("projects")
        ));
    }

    #[test]
    fn an_earlier_conversation_goes_on_as_one_file() {
        let f = folders();
        settle(&f.store, &f.profile).unwrap();
        write(&f.claude.join("projects/p/old/subagents/a.jsonl"), "sub\n");
        let (source, own) = (
            f.claude.join("projects/p/old.jsonl"),
            f.store.join("projects"),
        );
        for _ in 0..2 {
            bring_conversation(&source, &own, Path::new("p/old.jsonl")).unwrap();
        }
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(own.join("p/old.jsonl"))
            .unwrap();
        file.write_all(b"more\n").unwrap();
        assert_eq!(read(source), "old\nmore\n");
        assert_eq!(read(own.join("p/old/subagents/a.jsonl")), "sub\n");
    }

    #[test]
    fn sharing_again_brings_everything_and_keeps_a_copy() {
        let f = folders();
        settle(&f.store, &f.profile).unwrap();
        write(&f.store.join("projects/p/new.jsonl"), "new\n");
        write(&f.store.join("projects/p/old.jsonl"), "old\nlonger\n");
        write(&f.store.join("projects/p/memory/MEMORY.md"), "work\n");
        write(&f.claude.join("projects/p/memory/MEMORY.md"), "home\n");
        write(&f.store.join("history.jsonl"), "prompt\nown\n");
        unsettle(&f.store, &f.profile).unwrap();
        let brought = bring_back(&f.store, &f.claude).unwrap().unwrap();
        assert_eq!(brought.different, 1);
        assert_eq!(read(f.claude.join("projects/p/new.jsonl")), "new\n");
        assert_eq!(read(f.claude.join("projects/p/old.jsonl")), "old\nlonger\n");
        assert_eq!(read(f.claude.join("projects/p/memory/MEMORY.md")), "home\n");
        assert_eq!(read(f.claude.join("history.jsonl")), "prompt\nown\n");
        let kept = brought.kept_in;
        assert_eq!(read(kept.join("projects/p/memory/MEMORY.md")), "work\n");
        assert!(!f.store.exists() && !is_link(&f.profile.join("projects")));
        assert_eq!(bring_back(&f.store, &f.claude).unwrap(), None);
    }

    /// What a stop at any point leaves behind: the next start finishes it, and no file is missing.
    #[test]
    fn stopping_halfway_while_turning_it_on_loses_nothing() {
        let f = folders();
        // Stopped after the links came out, before the new ones; the profile then ran by itself.
        forget_in_manifest(&f.profile).unwrap();
        remove_link_only(&f.profile.join("projects")).unwrap();
        write(&f.profile.join("projects/p/between.jsonl"), "between\n");
        settle(&f.store, &f.profile).unwrap();
        assert_eq!(read(f.store.join("projects/p/between.jsonl")), "between\n");
        assert_eq!(read(f.claude.join("projects/p/old.jsonl")), "old\n");
        assert!(is_settled(&f.store, &f.profile));
    }

    #[test]
    fn stopping_halfway_while_sharing_again_loses_nothing() {
        let f = folders();
        settle(&f.store, &f.profile).unwrap();
        for name in ["a", "z"] {
            write(&f.store.join(format!("projects/{name}/new.jsonl")), "new\n");
        }
        // Something in the way of the second folder: it fails after some were added.
        write(&f.claude.join("projects/z"), "in the way\n");
        unsettle(&f.store, &f.profile).unwrap();
        assert!(bring_back(&f.store, &f.claude).is_err());
        for name in ["a", "z"] {
            assert_eq!(
                read(f.store.join(format!("projects/{name}/new.jsonl"))),
                "new\n"
            );
        }
        // Still kept apart, so the next start links the profile to its own chats again.
        settle(&f.store, &f.profile).unwrap();
        assert_eq!(read(f.profile.join("projects/z/new.jsonl")), "new\n");
        fs::remove_file(f.claude.join("projects/z")).unwrap();
        unsettle(&f.store, &f.profile).unwrap();
        let brought = bring_back(&f.store, &f.claude).unwrap().unwrap();
        assert_eq!(brought.different, 0);
        for name in ["a", "z"] {
            assert_eq!(
                read(f.claude.join(format!("projects/{name}/new.jsonl"))),
                "new\n"
            );
        }
    }

    #[test]
    fn two_chats_of_the_same_name_both_stay() {
        let f = folders();
        settle(&f.store, &f.profile).unwrap();
        write(&f.claude.join("projects/p/same.jsonl"), "start\nshared\n");
        write(&f.store.join("projects/p/same.jsonl"), "start\nown\n");
        // Opening it on the account never touches either one.
        let shared = f.claude.join("projects/p/same.jsonl");
        bring_conversation(
            &shared,
            &f.store.join("projects"),
            Path::new("p/same.jsonl"),
        )
        .unwrap();
        assert_eq!(read(f.store.join("projects/p/same.jsonl")), "start\nown\n");
        unsettle(&f.store, &f.profile).unwrap();
        let brought = bring_back(&f.store, &f.claude).unwrap().unwrap();
        assert_eq!(brought.different, 1);
        assert_eq!(read(shared), "start\nshared\n");
        let kept = brought.kept_in.join("projects/p/same.jsonl");
        assert_eq!(read(kept), "start\nown\n");
    }

    #[test]
    fn a_copy_set_aside_never_takes_the_name_of_one_before() {
        let dir = tempfile::tempdir().unwrap();
        for expected in ["a", "a-2", "a-3"] {
            let path = free_name(dir.path(), "a");
            assert_eq!(path, dir.path().join(expected));
            fs::create_dir(path).unwrap();
        }
    }

    /// On, off and on again, with a chat on each side every time.
    #[test]
    fn turning_it_on_and_off_twice_keeps_every_chat() {
        let f = folders();
        for round in ["1", "2"] {
            settle(&f.store, &f.profile).unwrap();
            write(
                &f.profile.join(format!("projects/p/own-{round}.jsonl")),
                "own\n",
            );
            write(
                &f.claude.join(format!("projects/p/shared-{round}.jsonl")),
                "shared\n",
            );
            assert!(!f
                .profile
                .join(format!("projects/p/shared-{round}.jsonl"))
                .exists());
            unsettle(&f.store, &f.profile).unwrap();
            bring_back(&f.store, &f.claude).unwrap().unwrap();
        }
        for name in ["old", "own-1", "shared-1", "own-2", "shared-2"] {
            assert!(
                f.claude.join(format!("projects/p/{name}.jsonl")).is_file(),
                "{name}"
            );
        }
    }
}
