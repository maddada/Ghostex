//! What `cargo up` keeps between runs, and the only place that deletes anything: files in its own folder, and build output it made itself.
//!
//! CDXC:Build 2027-01-01 DECISION: storage is "very important" to the user, and only what this command made may be deleted. So a build folder it finds is left alone for good, and one it starts gets a mark (`MADE_HERE`) that allows it to be cleared when it grows past its limit. Everything else has a fixed number.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::{get, run};
use crate::util::{bun, output, root, Res};
use crate::{bail, gxserver, rebuild};

/// Copies of the database kept: the one before the last install and the one before that.
const DATABASES: usize = 2;
/// Folders with one download per version, and how its versions are named: the browser engine, and on Windows the parts for WSL.
const DOWNLOADS: [(&str, &str); 5] = [
    ("apps/desktop/build/cef-cache", ""),
    ("apps/desktop/build/cef-cache/codecs", ""),
    ("build/runtime-artifacts/x64", "code-server-"),
    ("build/runtime-artifacts/arm64", "code-server-"),
    ("build/runtime-artifacts", "ghostex-"),
];
/// Versions of its own kept in each: other worktrees link to the first and may still build with the one before.
const DOWNLOADS_KEPT: usize = 2;
const MADE_HERE: &str = ".made-by-cargo-up";
const GB: u64 = 1_000_000_000;
/// Build output above this is cleared after an install, and the next build is a full one.
const OUTPUT_LIMIT: u64 = 20 * GB;

pub fn folder() -> PathBuf {
    gxserver::ghostex_state_dir().join("cargo-up")
}

/// Private, because it holds copies of the database.
pub fn make_folder() -> Res<PathBuf> {
    let folder = folder();
    fs::create_dir_all(&folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(folder)
}

fn read(file: &Path) -> Value {
    fs::read(file)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_else(|| json!({}))
}

fn state() -> Value {
    read(&folder().join("state.json"))
}

fn write_state(change: impl FnOnce(&mut Value)) -> Res {
    let mut state = state();
    change(&mut state);
    let file = make_folder()?.join("state.json");
    let fresh = file.with_extension("new");
    fs::write(&fresh, serde_json::to_string_pretty(&state)?)?;
    fs::rename(fresh, file)?;
    Ok(())
}

/// Tells one installed app from another: the size and date of its program and of the file that names its build.
fn fingerprint(app: &Path) -> Value {
    let program = app.join(if cfg!(target_os = "macos") {
        "Contents/MacOS/Ghostex"
    } else if cfg!(windows) {
        "Ghostex.exe"
    } else {
        "Ghostex"
    });
    [program, gxserver::build_identity_file(app)]
        .iter()
        .map(|file| {
            let about = fs::metadata(file).ok()?;
            let date = about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some(json!([about.len(), date.as_secs()]))
        })
        .collect::<Option<Vec<_>>>()
        .map_or(Value::Null, Value::from)
}

/// The commit the installed app was built from, when that is certain.
pub fn installed_commit() -> Option<String> {
    let app = rebuild::installed_app();
    let state = state();
    // Broken off halfway, its files may already name the new commit.
    if state["replacing"] == json!(true) {
        return None;
    }
    let now = fingerprint(&app);
    if !now.is_null() && state["installed"] == now {
        return state["commit"].as_str().map(str::to_string);
    }
    // Installed another way: by `cargo xtask start`, or from a kept version.
    let identity = read(&gxserver::build_identity_file(&app));
    (identity["sourceDirty"] == json!(false))
        .then(|| identity["sourceRevision"].as_str().map(str::to_string))
        .flatten()
}

pub fn remember_installed(commit: &str) -> Res {
    let installed = fingerprint(&rebuild::installed_app());
    write_state(|state| {
        state["commit"] = json!(commit);
        state["replacing"] = json!(false);
        state["installed"] = installed;
    })
}

pub fn forget_installed() {
    let _ = write_state(|state| {
        state["commit"] = Value::Null;
        state["replacing"] = json!(false);
    });
}

/// Stands from the moment the installed app changes until an install finished.
pub fn mark_replacing(on: bool) -> Res {
    write_state(|state| state["replacing"] = json!(on))
}

pub fn is_replacing() -> bool {
    state()["replacing"] == json!(true)
}

pub struct Previous {
    pub app: PathBuf,
    pub commit: Option<String>,
    pub name: String,
    database: Option<u64>,
}

/// The app to go back to. Its folder isn't called `.app` on a Mac, so it never shows up beside Ghostex in Finder.
pub fn previous() -> Option<Previous> {
    let folder = folder().join("previous");
    let about = read(&folder.join("version.json"));
    Some(Previous {
        app: folder.join("Ghostex"),
        commit: about["commit"].as_str().map(str::to_string),
        name: about["name"].as_str()?.to_string(),
        database: about["database"].as_u64(),
    })
}

/// Keeps the installed app as the version to go back to, before `next` replaces it.
pub fn keep_installed(installed: &Path, next: &str) -> Res {
    if !installed.exists() {
        return Ok(());
    }
    if is_replacing() {
        run::say("The last install did not finish, so the version kept before it stays the one to go back to.");
        return Ok(());
    }
    // A link would be copied as a link, to the very app that is replaced.
    #[cfg(unix)]
    let installed = &fs::canonicalize(installed)?;
    let commit = installed_commit();
    // The same version again: the one kept already is the one before it, or this very one.
    let same = commit.is_some()
        && (commit.as_deref() == Some(next)
            || previous().is_some_and(|kept| kept.commit == commit));
    if same {
        return Ok(());
    }
    let folder = make_folder()?;
    let fresh = folder.join("previous.new");
    remove(&fresh)?;
    fs::create_dir(&fresh)?;
    let app = fresh.join("Ghostex");
    // Linux and macOS share the disk space with the installed app where the disk can (Btrfs, APFS).
    let mut copy = Command::new(if cfg!(windows) { "robocopy" } else { "cp" });
    if cfg!(windows) {
        copy.arg(installed).arg(&app).args([
            "/E",
            "/COPY:DAT",
            "/DCOPY:DAT",
            "/XJ",
            "/R:2",
            "/W:1",
            "/NFL",
            "/NDL",
            "/NJH",
            "/NJS",
            "/NP",
            "/XD",
        ]);
        copy.arg(installed.join(".retired-native"));
    } else {
        copy.args(if cfg!(target_os = "macos") {
            &["-cRp"][..]
        } else {
            &["-a", "--reflink=auto"][..]
        });
        copy.arg(installed).arg(&app);
    }
    let copied = output(&mut copy)?;
    // robocopy answers 0 to 7 when everything was copied.
    let fine = if cfg!(windows) {
        copied
            .status
            .code()
            .is_some_and(|code| (0..8).contains(&code))
    } else {
        copied.status.success()
    };
    if !fine {
        let _ = remove(&fresh);
        bail!(
            "Couldn't keep a copy of the installed version, so nothing was installed: {}",
            String::from_utf8_lossy(&copied.stderr).trim()
        );
    }
    let name = commit
        .as_deref()
        .map_or_else(|| "the version you had before".into(), get::name);
    let database = commit.as_deref().and_then(get::known_database);
    fs::write(
        fresh.join("version.json"),
        json!({ "commit": commit, "name": name, "database": database }).to_string(),
    )?;
    let kept = folder.join("previous");
    remove(&kept)?;
    fs::rename(&fresh, &kept)?;
    run::say(&format!("Kept {name}: cargo up --back puts it back."));
    Ok(())
}

fn database() -> PathBuf {
    gxserver::ghostex_state_dir().join("gxserver/state.db")
}

/// Runs a few lines against the live database with bun, which every build needs anyway. Read-only: the server keeps writing meanwhile.
fn ask_database(script: &str, extra: &[&Path]) -> Res<String> {
    let mut command = bun(["-e"]);
    command
        .arg(format!(
            "import {{ Database }} from 'bun:sqlite'; const [file, copy] = process.argv.slice(-{}); const db = new Database(file, {{ readonly: true }}); db.run('PRAGMA busy_timeout = 15000'); {script}",
            extra.len() + 1
        ))
        .arg(database())
        .args(extra);
    let out = output(&mut command)?;
    if !out.status.success() {
        bail!(
            "Couldn't read your data in {}: {}",
            database().display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn database_in_use() -> Res<Option<u64>> {
    if !database().exists() {
        return Ok(None);
    }
    let said = ask_database(
        "console.log(db.query('PRAGMA user_version').get().user_version)",
        &[],
    )?;
    Ok(Some(said.parse().map_err(|_| {
        format!("Couldn't read the number of your database, it said: {said}")
    })?))
}

/// Refuses a build that is older than the data, before the time is spent on it.
pub fn check_database(commit: &str) -> Res {
    if let (Some(now), Some(knows)) = (database_in_use()?, get::known_database(commit)) {
        if now > knows {
            bail!("Your data was last used by a Ghostex that is newer than main (database {now}, main knows {knows}), so it isn't replaced.");
        }
    }
    Ok(())
}

/// Going back runs the older server on data the newer one already changed. Changes only ever add (ai/database-rules.md), so it is allowed and said.
pub fn check_way_back(previous: &Previous) -> Res {
    if !previous.app.exists() {
        bail!(
            "The version before is gone from {}.",
            previous.app.display()
        );
    }
    let version = previous.name.split(' ').next().unwrap_or_default();
    // Without a known commit the name holds no number.
    if version.starts_with(|c: char| c.is_ascii_digit()) && get::too_old_to_go_back(version) {
        run::say(&format!("Your data was changed in a way {version} can't read, so parts of it may be missing there. A copy of your data is kept."));
    }
    if let (Some(now), Some(knows)) = (database_in_use()?, previous.database) {
        if now > knows {
            run::say(&format!(
                "Your data has moved on since that version (database {knows}, now {now}). It is made to work with it, and a copy of your data is kept."
            ));
        }
    }
    Ok(())
}

/// A checked copy of the database as it is right now.
pub fn keep_database() -> Res {
    if !database().exists() {
        return Ok(());
    }
    let folder = make_folder()?.join("data");
    fs::create_dir_all(&folder)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let copy = folder.join(format!("state-{now}.db"));
    let checked = ask_database(
        "db.query('VACUUM INTO ?').run(copy); console.log(new Database(copy, { readonly: true }).query('PRAGMA quick_check').get().quick_check)",
        &[&copy],
    );
    if !matches!(checked.as_deref(), Ok("ok")) {
        let _ = fs::remove_file(&copy);
        bail!(
            "Couldn't make a good copy of your data, so nothing was installed: {}",
            checked.unwrap_or_else(|why| why.to_string())
        );
    }
    let mut copies: Vec<PathBuf> = fs::read_dir(&folder)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("state-") && name.ends_with(".db"))
        })
        .collect();
    copies.sort();
    for old in copies.iter().rev().skip(DATABASES) {
        fs::remove_file(old)?;
    }
    run::say("Kept a copy of your data.");
    Ok(())
}

fn remove(folder: &Path) -> Res {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            bail!("Couldn't remove {}: {error}", folder.display())
        }
        _ => Ok(()),
    }
}

/// The release folders a start builds into.
fn output_folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for project in [
        "apps/desktop",
        "server",
        ".dependencies/wmx",
        "apps/editor/desktop",
    ] {
        let target = root().join(project).join("target");
        folders.push(target.join("release"));
        // Builds for a named target (`x86_64-unknown-linux-gnu`) have a folder of their own.
        for entry in fs::read_dir(&target).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().matches('-').count() >= 2 {
                folders.push(entry.path().join("release"));
            }
        }
    }
    folders
}

pub fn has_build_output() -> bool {
    root().join("apps/desktop/target/release").exists()
}

/// Every downloaded version, as a path in this checkout.
fn downloads() -> Vec<String> {
    DOWNLOADS
        .iter()
        .flat_map(|(folder, prefix)| {
            fs::read_dir(root().join(folder))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(move |name| {
                    name.strip_prefix(prefix).is_some_and(|version| {
                        !prefix.is_empty() || version.starts_with(|c: char| c.is_ascii_digit())
                    }) && !name.ends_with(".sha256")
                })
                .map(move |name| format!("{folder}/{name}"))
        })
        .collect()
}

/// The downloads this command made in this checkout, oldest first. Kept per checkout: another one may have had the same version all along.
fn own_downloads(state: &Value) -> Vec<String> {
    state["downloaded"][root().to_string_lossy().as_ref()]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|path| path.as_str().map(str::to_string))
        .collect()
}

fn remember_downloads(state: &mut Value, own: Vec<String>) {
    state["downloaded"][root().to_string_lossy().as_ref()] = json!(own);
}

/// What was there before a build, so that what the build adds is known to be its own.
pub struct BuildOutput {
    folders: Vec<PathBuf>,
    downloads: Vec<String>,
}

impl BuildOutput {
    pub fn before() -> Self {
        Self {
            folders: output_folders()
                .into_iter()
                .filter(|folder| folder.exists())
                .collect(),
            downloads: downloads(),
        }
    }

    /// Marks what is new, also after a failed or stopped build. `took` is remembered for the next run's estimate.
    pub fn after(&self, took: Option<Duration>) {
        for folder in output_folders() {
            if folder.exists() && !self.folders.contains(&folder) {
                let _ = fs::write(folder.join(MADE_HERE), "");
            }
        }
        let new: Vec<String> = downloads()
            .into_iter()
            .filter(|name| !self.downloads.contains(name))
            .collect();
        let _ = write_state(|state| {
            if let Some(took) = took {
                state["buildSeconds"] = json!(took.as_secs());
            }
            let mut own = own_downloads(state);
            own.retain(|path| !new.contains(path));
            own.extend(new);
            remember_downloads(state, own);
        });
    }
}

pub fn last_build() -> Option<Duration> {
    let seconds = state()["buildSeconds"].as_u64()?;
    // A few minutes ago's rebuild of almost nothing says little about the next one.
    (has_build_output() && seconds >= 120).then(|| Duration::from_secs(seconds))
}

fn size(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?)))
        .map(|(path, about)| {
            if about.is_dir() {
                size(&path)
            } else {
                on_disk(&about)
            }
        })
        .sum()
}

#[cfg(unix)]
fn on_disk(about: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    // Cargo links its output to a second name; each name counts its share.
    about.blocks() * 512 / about.nlink().max(1)
}

#[cfg(not(unix))]
fn on_disk(about: &fs::Metadata) -> u64 {
    about.len()
}

/// A version is a folder, or one archive with its checksum beside it.
fn remove_download(path: &Path) -> Res {
    if !path.is_file() {
        return remove(path);
    }
    let _ = fs::remove_file(format!("{}.sha256", path.display()));
    Ok(fs::remove_file(path)?)
}

/// Whether another build writes there right now: it holds cargo's own lock.
fn in_use(folder: &Path) -> bool {
    fs::File::open(folder.join(".cargo-lock")).is_ok_and(|lock| lock.try_lock().is_err())
}

/// Brings what this command made back to its limits. Never fails an update.
pub fn trim() {
    let _ = remove(&folder().join("previous.new"));
    let mut own = own_downloads(&state());
    for (folder, _) in DOWNLOADS {
        let of_folder: Vec<String> = own
            .iter()
            .filter(|path| Path::new(path).parent() == Some(Path::new(folder)))
            .cloned()
            .collect();
        // The oldest come first.
        for old in of_folder.iter().rev().skip(DOWNLOADS_KEPT) {
            if remove_download(&root().join(old)).is_ok() {
                own.retain(|path| path != old);
            }
        }
    }
    let _ = write_state(|state| remember_downloads(state, own));

    let (mine, others): (Vec<PathBuf>, Vec<PathBuf>) = output_folders()
        .into_iter()
        .filter(|folder| folder.exists())
        .partition(|folder| folder.join(MADE_HERE).exists());
    let total: u64 = mine.iter().map(|folder| size(folder)).sum();
    if total > OUTPUT_LIMIT {
        let cleared = mine
            .iter()
            .filter(|folder| !in_use(folder) && remove(folder).is_ok())
            .count();
        if cleared > 0 {
            run::say(&format!(
                "Cleared {} GB of old build output. The next build is a full one.",
                total / GB
            ));
        }
    }
    let left: u64 = others.iter().map(|folder| size(folder)).sum();
    if left > OUTPUT_LIMIT {
        run::say(&format!(
            "{} GB of build output was here before cargo up. Builds use it and go faster with it, so it stays. If you ever need the room, delete these folders; the next build is a full one and cargo up keeps them below 20 GB from then on: {}",
            left / GB,
            others
                .iter()
                .map(|folder| folder.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
}
