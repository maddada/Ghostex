//! Where a new session daemon's zmx runs from on macOS.
//!
//! CDXC:Zmx 2026-11-14 WHY: macOS decides a session's access to Documents, Desktop and Downloads
//! from the program responsible for it, the session's zmx daemon, and judges that program by the
//! signed app it sits in: a zmx inside Ghostex.app gets Ghostex's grants (a zmx in a copy of
//! Ghostex.app elsewhere gets them too, a lone GhostexSessions.app copy does not). A Sparkle update
//! moves the old Ghostex.app into its Installation folder and deletes it, so every daemon still
//! running from it loses its app, macOS reports it with no path, and every program in the session
//! got "Operation not permitted" in ~/Documents (GitHub #611; reproduced on 2026-11-14 by deleting
//! a copied app under a running daemon: Documents, Desktop and Downloads all turned from granted
//! to denied the moment the copy was removed, while merely moving it changed nothing). So a new
//! daemon runs from an APFS clone made once per installed zmx in `<data>/session-hosts.noindex/`,
//! and a clone stays until no process runs from it. When the clone can't be made (the app is on
//! another volume than the data folder, or not on APFS), or macOS won't run zmx from it
//! (`SessionHostPlan::runs`), daemons run from the app as before.
//! Sessions started by a build without this keep running from the app the update deletes.
//!
//! CDXC:Zmx 2026-12-23 WHY: what is cloned is the session host app, a small app inside Ghostex.app
//! that carries only zmx (`stage_session_host_app` in apps/desktop/scripts/session-host-app.sh).
//! For every permission check of a session's program, tccd looks up the app its zmx sits in and
//! LaunchServices registers that app. The clones used to be whole copies of Ghostex.app, so each
//! one showed in Finder's Open With (GitHub #738). At the same version LaunchServices names the
//! path that sorts first, so a clone also won the lookup of a Ghostex installed in the home folder
//! by identifier and by `ghostex:` link. gxserver took the clones off the list a second after each
//! change to it, and the next check put them back: about 40 registrations a minute with one
//! session that asks twice a second, each of which woke 15 processes that follow the list (Finder,
//! Spotlight and Siri among them) on the Mac this was measured on. The session host app has
//! Ghostex's identifier and signature, so macOS gives it Ghostex's grants, but it claims no
//! documents or links and its version is 0, so it can stay on the list. Nothing watches the list
//! now; a clone leaves it once, when it is deleted. Do not bring the watcher back for the whole
//! copies that sessions from before this still run from: the first cleanup after those sessions end
//! deletes them (`remove_unused`: at gxserver's start, when a new clone is made, and once a day).
//! An app without a session host app (gxserver swapped into an older app by `cargo xtask
//! start-server`, an ad hoc signed build) is cloned whole, as before: folder access after an update
//! matters more than a second Ghostex in Open With. Do not edit the claims out of such a clone's
//! Info.plist: that breaks its signature, and macOS checks the grants against it. This supersedes the notes of 2026-11-14 and
//! 2026-12-01 about unregistering the clones.
//! SEE-ALSO: `remove_leftover_releases` in server/src/setup.rs (the same rule for the release
//! folders of a Ghostex server installed without the app), `macos_zmx_bundle_identifier` in
//! launch.rs (still finds GhostexSessions.app inside the clone).

use crate::toolchain::GxserverResolvedTool;

/// The zmx a new session daemon should run: the one in a clone of the app's session host app, when the bundled zmx sits inside an app.
#[cfg(target_os = "macos")]
pub(crate) fn session_daemon_zmx(zmx: GxserverResolvedTool) -> GxserverResolvedTool {
    let Some(plan) = macos::SessionHostPlan::for_zmx(std::path::Path::new(&zmx.executable_path))
    else {
        return zmx;
    };
    match plan.ensure() {
        Ok(executable) => {
            macos::note_issued(&plan.key);
            if plan.runs(&executable) {
                macos::note_issued(&plan.key);
                GxserverResolvedTool {
                    executable_path: executable.to_string_lossy().into_owned(),
                    ..zmx
                }
            } else {
                zmx
            }
        }
        Err(error) => {
            eprintln!(
                "[gxserver] session daemons run from {} because its copy could not be made: {error}",
                plan.app.display()
            );
            zmx
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn session_daemon_zmx(zmx: GxserverResolvedTool) -> GxserverResolvedTool {
    zmx
}

/// Removes the clones no running program uses any more, each once its LaunchServices entries are
/// gone, and clears, once, the entries of copies deleted while still registered. Runs off-thread.
#[cfg(target_os = "macos")]
pub(crate) fn remove_unused_session_hosts() {
    let _ = std::thread::Builder::new()
        .name("session-host-cleanup".to_string())
        .spawn(|| {
            let root = macos::hosts_root();
            let current = crate::toolchain::require_bundled_zmx()
                .ok()
                .and_then(|zmx| {
                    macos::SessionHostPlan::for_zmx(std::path::Path::new(&zmx.executable_path))
                })
                .map(|plan| plan.key);
            macos::remove_unused(&root, current.as_deref());
            macos::clear_deleted_copies(&root);
        });
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn remove_unused_session_hosts() {}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        collections::HashMap,
        ffi::CString,
        fs, io,
        os::unix::{ffi::OsStrExt, fs::MetadataExt},
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::{LazyLock, Mutex},
        thread,
        time::{Duration, Instant},
    };

    /// Where Ghostex.app keeps its session host app. zmx sits in it at the same place as in Ghostex.app.
    const SESSION_HOST_IN_APP: &str = "Contents/Helpers/GhostexSessionHost.app";

    /// Where an app keeps the gxserver package (GhostexSessions.app, and in Ghostex.app also GhostexServer.app) inside itself.
    const GXSERVER_PACKAGE_IN_APP: &str = "Contents/Resources/Web/gxserver";

    /// Serialises clone creation and unused-host cleanup so a sweep cannot delete a clone while
    /// another thread is creating or handing it out.
    static CLONE_LOCK: Mutex<()> = Mutex::new(());

    /// Last time `session_daemon_zmx` handed out each clone key, so `remove_unused` never deletes
    /// a host while a session is still launching via `launchctl` before its `zmx` process shows up
    /// in `running_executable_paths()`.
    static RECENTLY_ISSUED: LazyLock<Mutex<HashMap<String, Instant>>> =
        LazyLock::new(Default::default);

    /// Grace period after issuing a session host key (well above launchctl startup timeouts).
    const IN_FLIGHT_GRACE: Duration = Duration::from_secs(60);

    /// Whether each clone's zmx runs, by clone key; sessions starting together wait for one check.
    static RUN_CHECKS: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);

    /// A working zmx prints its version in milliseconds; one macOS holds never starts.
    const RUN_CHECK_TIMEOUT: Duration = Duration::from_secs(3);

    pub(super) fn note_issued(key: &str) {
        let mut issued = RECENTLY_ISSUED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        issued.insert(key.to_string(), Instant::now());
    }

    fn is_recently_issued(key: &str) -> bool {
        let mut issued = RECENTLY_ISSUED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        issued.retain(|_, at| now.saturating_duration_since(*at) < IN_FLIGHT_GRACE);
        issued.contains_key(key)
    }

    pub(super) fn hosts_root() -> PathBuf {
        crate::paths::get_gxserver_paths(None)
            .app_data_dir
            .join("session-hosts.noindex")
    }

    pub(super) struct SessionHostPlan {
        /// The outermost app bundle the bundled zmx sits in (Ghostex.app).
        pub(super) app: PathBuf,
        /// What is cloned: that app's session host app, or the whole app when it has none.
        source: PathBuf,
        /// zmx inside `app`, and inside `source`, relative to it.
        relative_zmx: PathBuf,
        /// Names the zmx file that is cloned: it changes whenever an install replaces zmx.
        pub(super) key: String,
        root: PathBuf,
    }

    impl SessionHostPlan {
        /// `None` for a zmx that is not inside another app: a source build, or the Ghostex server
        /// installed without the app, whose release folders already outlive their daemons.
        pub(super) fn for_zmx(zmx: &Path) -> Option<Self> {
            let root = hosts_root();
            let zmx = fs::canonicalize(zmx).ok()?;
            let canonical_root = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
            if zmx.starts_with(&canonical_root) {
                return None;
            }
            let apps: Vec<&Path> = zmx
                .ancestors()
                .skip(1)
                .filter(|path| path.extension().is_some_and(|extension| extension == "app"))
                .collect();
            // The app zmx is the executable of (GhostexSessions.app) is not enough: it must sit in another.
            if apps.len() < 2 {
                return None;
            }
            let app = apps.last()?.to_path_buf();
            let session_host = app.join(SESSION_HOST_IN_APP);
            // Signed bundles ship zmx once inside GhostexSessionHost.app and symlink Web/gxserver/bin/zmx
            // into it, so canonicalizing zmx lands inside `session_host` directly. Older and ad-hoc
            // bundles keep zmx under Ghostex.app/Contents/Resources/Web/gxserver/.
            let (source, relative_zmx) = if let Ok(relative) = zmx.strip_prefix(&session_host) {
                (session_host, relative.to_path_buf())
            } else {
                let relative = zmx.strip_prefix(&app).ok()?.to_path_buf();
                let source = if session_host.join(&relative).is_file() {
                    session_host
                } else {
                    app.clone()
                };
                (source, relative)
            };
            let metadata = fs::metadata(source.join(&relative_zmx)).ok()?;
            let identity = format!(
                "{}:{}:{}:{}:{}:{}",
                source.display(),
                metadata.dev(),
                metadata.ino(),
                metadata.size(),
                metadata.mtime(),
                metadata.mtime_nsec()
            );
            Some(Self {
                app,
                source,
                relative_zmx,
                key: fnv1a_hex(identity.as_bytes()),
                root,
            })
        }

        fn host_dir(&self) -> PathBuf {
            self.root.join(&self.key)
        }

        /// The clone, named like the app so macOS shows the same name for both.
        fn host_app(&self) -> PathBuf {
            self.host_dir()
                .join(self.app.file_name().unwrap_or_default())
        }

        /// The cloned zmx, cloning its app first when this zmx has no clone yet.
        pub(super) fn ensure(&self) -> io::Result<PathBuf> {
            let host_zmx = self.host_app().join(&self.relative_zmx);
            let _guard = CLONE_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if host_zmx.is_file() {
                note_issued(&self.key);
                return Ok(host_zmx);
            }
            if self.source == self.app {
                eprintln!(
                    "[gxserver] {} has no session host app, so session daemons run from a copy of the whole app and Finder's Open With can show it twice",
                    self.app.display()
                );
            }
            fs::create_dir_all(&self.root)?;
            let partial = self
                .root
                .join(format!(".{}.partial-{}", self.key, std::process::id()));
            let _ = fs::remove_dir_all(&partial);
            fs::create_dir(&partial)?;
            let made = clone_tree(
                &self.source,
                &partial.join(self.app.file_name().unwrap_or_default()),
            )
            .and_then(|()| fs::rename(&partial, self.host_dir()));
            if let Err(error) = made {
                let _ = fs::remove_dir_all(&partial);
                return Err(error);
            }
            if !host_zmx.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{} is missing from the copy", self.relative_zmx.display()),
                ));
            }
            note_issued(&self.key);
            let root = self.root.clone();
            let key = self.key.clone();
            let _ = thread::Builder::new()
                .name("session-host-cleanup".to_string())
                .spawn(move || {
                    remove_unused(&root, Some(&key));
                });
            Ok(host_zmx)
        }

        /// CDXC:Zmx 2026-11-14 WHY: macOS can refuse to run zmx from the clone while it runs the same bytes from the app: on 2026-11-14 a source build signed with an Apple Development certificate (not notarized) ran from /Applications, but from the clone the kernel logged "ASP: Security policy would not allow process" and the process waited in dyld forever, so every new session's launchd job hung, never registered, and the app showed "Couldn't open this terminal". Only running it tells, so the clone's `zmx version` must finish once per installed zmx before daemons run from it; one that macOS holds is killed and daemons run from the app as before this clone existed.
        pub(super) fn runs(&self, host_zmx: &Path) -> bool {
            if let Some(&cached) = RUN_CHECKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&self.key)
            {
                return cached;
            }
            let runs = runs_within(host_zmx, RUN_CHECK_TIMEOUT);
            if !runs {
                eprintln!(
                    "[gxserver] session daemons run from {} because macOS did not let its copy's zmx run within {} s",
                    self.app.display(),
                    RUN_CHECK_TIMEOUT.as_secs()
                );
            }
            RUN_CHECKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(self.key.clone(), runs);
            runs
        }
    }

    /// Whether `zmx version` from this executable exits successfully in time; a run still waiting is killed.
    fn runs_within(zmx: &Path, timeout: Duration) -> bool {
        let Ok(mut child) = Command::new(zmx)
            .arg("version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
            }
        }
    }

    /// One `clonefile` call clones a whole folder on APFS and fails on other volumes or file systems.
    fn clone_tree(source: &Path, destination: &Path) -> io::Result<()> {
        let source = CString::new(source.as_os_str().as_bytes())?;
        let destination = CString::new(destination.as_os_str().as_bytes())?;
        if unsafe { libc::clonefile(source.as_ptr(), destination.as_ptr(), 0) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

    const LSREGISTER_TIMEOUT: Duration = Duration::from_secs(15);

    /// Best-effort `lsregister -u` for a clone that is about to be deleted or already is, so no
    /// entry for a missing app stays in LaunchServices. Returns whether the entry is gone; `-10814`
    /// (`kLSApplicationNotFoundErr`) means there was none.
    fn unregister_bundle(app_path: &Path) -> bool {
        let mut command = Command::new(LSREGISTER);
        command.arg("-u").arg(app_path);
        match crate::platform::process::run_bounded(
            command,
            crate::platform::process::RunLimits {
                timeout: LSREGISTER_TIMEOUT,
                stdin: None,
                stdout: crate::platform::process::Keep::Head(64 * 1024),
                stderr: crate::platform::process::Keep::Head(64 * 1024),
            },
        ) {
            Ok(output) if output.status.success() => true,
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                if stderr.contains("-10814") || stdout.contains("-10814") {
                    return true;
                }
                let detail = if !stderr.trim().is_empty() {
                    stderr.trim()
                } else {
                    stdout.trim()
                };
                eprintln!(
                    "[gxserver] lsregister -u {} failed ({}): {}",
                    app_path.display(),
                    output.status,
                    detail
                );
                false
            }
            Err(error) => {
                eprintln!(
                    "[gxserver] failed to run lsregister -u {}: {error:?}",
                    app_path.display()
                );
                false
            }
        }
    }

    /// The `.app` bundles directly inside `folder`.
    fn app_bundles_in(folder: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(folder) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "app"))
            .collect()
    }

    /// Collects the nested and outer `.app` bundle paths inside `host_dir` in unregister order
    /// (nested `GhostexSessions.app` first, then the outer app): tccd registers both.
    fn host_dir_bundle_paths(host_dir: &Path) -> Vec<PathBuf> {
        let mut bundles = Vec::new();
        for app in app_bundles_in(host_dir) {
            bundles.extend(app_bundles_in(&app.join(GXSERVER_PACKAGE_IN_APP)));
            bundles.push(app);
        }
        bundles
    }

    /// Marks that `clear_deleted_copies` already ran under this root (a file, which `remove_unused` leaves alone).
    const DELETED_COPIES_CLEARED_MARKER: &str = ".deleted-copies-unregistered";

    /// Unregisters LaunchServices entries under `root` whose bundle no longer exists: copies
    /// deleted by builds that unregistered only the outer app, or only before its deletion. Reads
    /// the bundle table once (`lsregister -dump Bundle`, about 2 s), then leaves a marker so later
    /// starts skip it; `remove_unused` now unregisters both bundles before it deletes a copy.
    pub(super) fn clear_deleted_copies(root: &Path) {
        let marker = root.join(DELETED_COPIES_CLEARED_MARKER);
        if marker.exists() || !root.is_dir() {
            return;
        }
        let mut command = Command::new(LSREGISTER);
        command.args(["-dump", "Bundle"]);
        // Fail closed (`Keep::AtMost`) if the LaunchServices dump ever exceeds 64 MiB so a
        // truncated dump does not write the marker and silently skip leftover registrations.
        let Ok(output) = crate::platform::process::run_bounded(
            command,
            crate::platform::process::RunLimits {
                timeout: LSREGISTER_TIMEOUT,
                stdin: None,
                stdout: crate::platform::process::Keep::AtMost(64 * 1024 * 1024),
                stderr: crate::platform::process::Keep::Head(0),
            },
        ) else {
            return;
        };
        if !output.status.success() {
            return;
        }
        let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let text = String::from_utf8_lossy(&output.stdout);
        for path in registered_paths_under(&text, &[root, &canonical_root]) {
            if !path.exists() {
                unregister_bundle(&path);
            }
        }
        let _ = fs::write(&marker, b"");
    }

    /// The `path:` lines of an `lsregister -dump` (`path:   /a/b.app (0x1a2e8)`) under one of `roots`.
    fn registered_paths_under(dump: &str, roots: &[&Path]) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = dump
            .lines()
            .filter_map(|line| line.strip_prefix("path:"))
            .map(|rest| {
                let rest = rest.trim();
                match rest.rfind(" (0x") {
                    Some(id) if rest.ends_with(')') => &rest[..id],
                    _ => rest,
                }
            })
            .map(PathBuf::from)
            .filter(|path| roots.iter().any(|root| path.starts_with(root)))
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// Removes every copy but `current` that no running program was started from, and partial copies left by an ended gxserver.
    /// Unregisters each copy (both of its bundles) from LaunchServices before deleting it. A copy whose entries could not all be removed stays for the next cleanup, because nothing looks for an entry again once its folder is gone. Partial copies were never registered, so they always go.
    pub(super) fn remove_unused(root: &Path, current: Option<&str>) {
        use std::sync::atomic::{AtomicU64, Ordering};

        static REMOVE_SEQ: AtomicU64 = AtomicU64::new(1);

        // Snapshot candidate directories without holding `CLONE_LOCK` across `lsregister -u` or
        // recursive directory removal. Each candidate is re-verified and atomically renamed to a
        // sibling `.removing-<pid>-<seq>` path under `CLONE_LOCK` before unregistering or deleting
        // it so a concurrent `SessionHostPlan::ensure()` can never hand out a folder we are removing.
        let pid = std::process::id();
        let own_partial_suffix = format!(".partial-{pid}");
        let own_removing_marker = format!(".removing-{pid}-");
        let candidates: Vec<(String, PathBuf, bool)> = {
            let _guard = CLONE_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Ok(entries) = fs::read_dir(root) else {
                return;
            };
            let mut candidates = Vec::new();
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if Some(name.as_str()) == current
                    || name.ends_with(&own_partial_suffix)
                    || name.contains(&own_removing_marker)
                    || is_recently_issued(&name)
                {
                    continue;
                }
                let is_partial = name.contains(".partial-") || name.contains(".removing-");
                candidates.push((name, entry.path(), is_partial));
            }
            candidates
        };
        if candidates.is_empty() {
            return;
        }
        for (name, raw_path, is_partial) in candidates {
            // Re-read running executables outside `CLONE_LOCK` before claiming each candidate so
            // slow `lsregister` calls on earlier candidates cannot let a newly started daemon
            // outlive `IN_FLIGHT_GRACE` unnoticed.
            let running: Vec<PathBuf> = crate::setup::running_executable_paths()
                .into_iter()
                .map(|exe| fs::canonicalize(&exe).unwrap_or(exe))
                .collect();
            let seq = REMOVE_SEQ.fetch_add(1, Ordering::Relaxed);
            let stem = name
                .trim_start_matches('.')
                .split('.')
                .next()
                .filter(|stem| !stem.is_empty())
                .unwrap_or("clone");
            let staged_path = root.join(format!(".{stem}.removing-{pid}-{seq}"));
            let claimed: Option<(PathBuf, Vec<PathBuf>)> = {
                let _guard = CLONE_LOCK
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if Some(name.as_str()) == current || is_recently_issued(&name) || !raw_path.is_dir()
                {
                    None
                } else {
                    let canon_path =
                        fs::canonicalize(&raw_path).unwrap_or_else(|_| raw_path.clone());
                    if running.iter().any(|exe| exe.starts_with(&canon_path)) {
                        None
                    } else {
                        let bundles = if is_partial {
                            Vec::new()
                        } else {
                            host_dir_bundle_paths(&canon_path)
                        };
                        match fs::rename(&raw_path, &staged_path) {
                            Ok(()) => Some((staged_path, bundles)),
                            Err(_) => None,
                        }
                    }
                }
            };
            let Some((staged, bundles)) = claimed else {
                continue;
            };
            let mut unregistered = true;
            for bundle in &bundles {
                unregistered &= unregister_bundle(bundle);
            }
            if unregistered {
                let _ = fs::remove_dir_all(&staged);
            } else {
                // Put the folder back under its original name if `ensure()` has not recreated it,
                // so the next cleanup retries unregistering it instead of stranding its entry.
                let restored = {
                    let _guard = CLONE_LOCK
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    !raw_path.exists() && fs::rename(&staged, &raw_path).is_ok()
                };
                if !restored {
                    let _ = fs::remove_dir_all(&staged);
                }
            }
        }
    }

    fn fnv1a_hex(bytes: &[u8]) -> String {
        let mut hash: u64 = 0xcbf29ce484222325;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        format!("{hash:016x}")
    }
}
