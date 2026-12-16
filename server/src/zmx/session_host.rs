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
//! daemon runs from an APFS clone of the app made once per installed zmx in
//! `<data>/session-hosts.noindex/`, and a clone stays until no process runs from it. A clone
//! shares the app's disk blocks until the app is replaced. When the clone can't be made (the app
//! is on another volume than the data folder, or not on APFS), or macOS won't run zmx from it
//! (`SessionHostPlan::runs`), daemons run from the app as before.
//! Sessions started by a build without this keep running from the app the update deletes.
//! `.noindex` keeps Spotlight out, but LaunchServices still registers cloned bundles when they run
//! and lists every past version in Finder's Open With menu (GitHub #738), so each copy is
//! unregistered with `lsregister -u` (off-thread, best effort) after creation, after launch, at
//! gxserver startup, and before an unused copy is deleted.
//! CDXC:Zmx 2026-12-01 WHY: that was not enough. The user still had a clone's Ghostex.app in Open
//! With: macOS's own privacy daemon registers it again. When a program in a session asks for a
//! protected place, tccd resolves the responsible zmx to the clone's Ghostex.app (the bundle whose
//! grants apply) and looks that bundle up in LaunchServices, which registers it: the unified log
//! of 2026-12-01 00:42:06 shows tccd's "resolves to attributed bundle: .../6960b9638d7a4553/
//! Ghostex.app" followed within 15 ms by lsd's "registered ... as unit 0x18240 on behalf of pid
//! 86226" (the user's tccd), and `lsregister -dump` then listed that path as unit 0x18240 with its
//! document and `ghostex:` claims. Every session that touches Documents, Desktop, Downloads or a
//! removable volume undoes the last unregister. Editing the clone's Info.plist to drop those claims
//! is no way out: it breaks the app's code signature ("invalid Info.plist (plist or signature have
//! been modified)"), and tccd grants by checking that signature against Ghostex's designated
//! requirement. So gxserver also watches the LaunchServices database change notification and
//! unregisters the copies again a second after any change (`watch_registrations`). The copy of
//! GhostexSessions.app inside each clone is unregistered with it: it gets registered too (when a
//! daemon starts from it, and by tccd), and nothing unregistered it before its clone was deleted,
//! which left entries for clones that no longer exist. `lsregister -u` on the missing path removes
//! such an entry (tried on 2026-12-01), so they are cleared once (`clear_deleted_copies`).
//! SEE-ALSO: `remove_leftover_releases` in server/src/setup.rs (the same rule for the release
//! folders of a Ghostex server installed without the app), `macos_zmx_bundle_identifier` in
//! launch.rs (still finds GhostexSessions.app inside the clone).

use crate::toolchain::GxserverResolvedTool;

/// The zmx a new session daemon should run: a clone of the app the bundled zmx sits in, when it sits inside one.
#[cfg(target_os = "macos")]
pub(crate) fn session_daemon_zmx(zmx: GxserverResolvedTool) -> GxserverResolvedTool {
    let Some(plan) = macos::SessionHostPlan::for_zmx(std::path::Path::new(&zmx.executable_path))
    else {
        return zmx;
    };
    match plan.ensure() {
        Ok((executable, created)) => {
            macos::note_issued(&plan.key);
            let runs = plan.runs(&executable);
            if created {
                macos::unregister_bundle_async(plan.host_app());
            }
            if runs {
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

/// Unregisters the session-host app copy containing `zmx_executable` from LaunchServices off-thread.
#[cfg(target_os = "macos")]
pub(crate) fn unregister_session_host_for_zmx(zmx_executable: &std::path::Path) {
    if let Some(app_bundle) = macos::session_host_app_for_zmx(&macos::hosts_root(), zmx_executable)
    {
        macos::unregister_bundle_async_force(app_bundle);
    }
}

/// Removes the app copies no running program uses any more (unregistering each from LaunchServices
/// first), and unregisters all remaining copies so stale Open With entries are cleaned up.
/// Runs off-thread at gxserver start.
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
            macos::unregister_existing(&root);
        });
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn remove_unused_session_hosts() {}

/// Keeps the app copies out of LaunchServices for the life of gxserver: macOS registers them again
/// whenever a session's program asks for a protected folder (see the module doc). Also clears, once,
/// the entries of copies deleted while still registered. Starts at most one watcher per process.
#[cfg(target_os = "macos")]
pub(crate) fn watch_session_host_registrations() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("session-host-lsregister-watch".to_string())
            .spawn(|| {
                let root = macos::hosts_root();
                macos::watch_registrations(&root, || macos::clear_deleted_copies(&root));
            });
    });
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn watch_session_host_registrations() {}

/// Tracks already-unregistered session-host `.app` bundles by canonical path and metadata signature
/// (bundle directory + `Contents/Info.plist`), so `session-host-lsregister-watch` skips redundant
/// `lsregister -u` spawns when LaunchServices notifications fire for unrelated macOS activity while
/// still unregistering newly created, recreated, or modified bundles immediately.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod dedup {
    use std::{
        collections::{HashMap, HashSet},
        fs,
        path::{Path, PathBuf},
        sync::{LazyLock, Mutex},
        time::UNIX_EPOCH,
    };

    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct FileMetaStamp {
        modified_ns: Option<u128>,
        len: u64,
        #[cfg(unix)]
        dev: u64,
        #[cfg(unix)]
        ino: u64,
    }

    impl FileMetaStamp {
        fn from_metadata(meta: &fs::Metadata) -> Self {
            let modified_ns = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_nanos());
            Self {
                modified_ns,
                len: meta.len(),
                #[cfg(unix)]
                dev: meta.dev(),
                #[cfg(unix)]
                ino: meta.ino(),
            }
        }
    }

    /// Filesystem metadata signature for a `.app` bundle directory and its `Contents/Info.plist`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct BundleSignature {
        dir: FileMetaStamp,
        info_plist: Option<FileMetaStamp>,
    }

    pub(super) fn bundle_signature(app_path: &Path) -> Option<BundleSignature> {
        let dir_meta = fs::metadata(app_path).ok()?;
        if !dir_meta.is_dir() {
            return None;
        }
        let info_plist = fs::metadata(app_path.join("Contents/Info.plist"))
            .ok()
            .map(|meta| FileMetaStamp::from_metadata(&meta));
        Some(BundleSignature {
            dir: FileMetaStamp::from_metadata(&dir_meta),
            info_plist,
        })
    }

    pub(super) fn canonical_key(path: &Path) -> PathBuf {
        fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    #[derive(Default)]
    pub(super) struct UnregisteredBundles {
        unregistered: HashMap<PathBuf, BundleSignature>,
        in_flight: HashSet<PathBuf>,
    }

    enum BeginDecision {
        Skip,
        Run {
            key: PathBuf,
            signature: BundleSignature,
        },
    }

    impl UnregisteredBundles {
        fn begin(&mut self, app_path: &Path, force: bool) -> BeginDecision {
            let key = canonical_key(app_path);
            let Some(signature) = bundle_signature(&key) else {
                self.unregistered.remove(&key);
                return BeginDecision::Skip;
            };
            if !force && self.unregistered.get(&key) == Some(&signature) {
                return BeginDecision::Skip;
            }
            if !self.in_flight.insert(key.clone()) {
                return BeginDecision::Skip;
            }
            BeginDecision::Run { key, signature }
        }

        fn finish(&mut self, key: &Path, signature: BundleSignature, succeeded: bool) {
            self.in_flight.remove(key);
            if succeeded {
                self.unregistered.insert(key.to_path_buf(), signature);
            }
        }

        /// Evicts tracked bundle paths under `root` that are no longer present in `existing`.
        pub(super) fn retain_existing_under(&mut self, root: &Path, existing: &HashSet<PathBuf>) {
            let canonical_root = canonical_key(root);
            self.unregistered.retain(|path, _| {
                if path.starts_with(&canonical_root) || path.starts_with(root) {
                    existing.contains(path)
                } else {
                    true
                }
            });
        }

        /// Evicts tracked bundle paths under `dir` (after a session-host copy or root is removed).
        pub(super) fn evict_under(&mut self, dir: &Path) {
            let canonical_dir = canonical_key(dir);
            self.unregistered
                .retain(|path, _| !(path.starts_with(&canonical_dir) || path.starts_with(dir)));
        }
    }

    pub(super) static TRACKER: LazyLock<Mutex<UnregisteredBundles>> =
        LazyLock::new(Default::default);

    /// Invokes `unregister_fn` for `app_path` unless this exact bundle signature was already
    /// successfully unregistered (or another thread is currently unregistering it).
    pub(super) fn unregister_with_dedup(
        tracker: &Mutex<UnregisteredBundles>,
        app_path: &Path,
        force: bool,
        unregister_fn: impl FnOnce(&Path) -> bool,
    ) -> bool {
        let decision = {
            let mut guard = tracker
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.begin(app_path, force)
        };
        let BeginDecision::Run { key, signature } = decision else {
            return false;
        };
        struct InFlightGuard<'a> {
            tracker: &'a Mutex<UnregisteredBundles>,
            key: PathBuf,
            signature: BundleSignature,
            succeeded: bool,
        }
        impl Drop for InFlightGuard<'_> {
            fn drop(&mut self) {
                let mut guard = self
                    .tracker
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.finish(&self.key, self.signature, self.succeeded);
            }
        }
        let mut guard = InFlightGuard {
            tracker,
            key,
            signature,
            succeeded: false,
        };
        let succeeded = unregister_fn(app_path);
        guard.succeeded = succeeded;
        succeeded
    }

    /// Collects all `.app` bundles directly inside `folder`.
    pub(super) fn app_bundles_in(folder: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(folder) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "app"))
            .collect()
    }

    /// Where the app keeps the gxserver package (GhostexSessions.app and GhostexServer.app) inside itself.
    pub(super) const GXSERVER_PACKAGE_IN_APP: &str = "Contents/Resources/Web/gxserver";

    /// Sweeps `root`, evicting deleted bundle entries from `tracker` and calling `unregister_fn`
    /// only for bundles not yet successfully unregistered at their current metadata signature.
    pub(super) fn sweep_existing_with_dedup(
        tracker: &Mutex<UnregisteredBundles>,
        root: &Path,
        mut unregister_fn: impl FnMut(&Path) -> bool,
    ) -> usize {
        let Ok(entries) = fs::read_dir(root) else {
            if !root.exists() {
                tracker
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .evict_under(root);
            }
            return 0;
        };
        let mut bundles = Vec::new();
        let mut existing_keys = HashSet::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let host_dir = canonical_key(&entry.path());
            for app in app_bundles_in(&host_dir) {
                for nested in app_bundles_in(&app.join(GXSERVER_PACKAGE_IN_APP)) {
                    existing_keys.insert(canonical_key(&nested));
                    bundles.push(nested);
                }
                existing_keys.insert(canonical_key(&app));
                bundles.push(app);
            }
        }
        tracker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain_existing_under(root, &existing_keys);
        let mut ran = 0usize;
        for bundle in bundles {
            if unregister_with_dedup(tracker, &bundle, false, &mut unregister_fn) {
                ran += 1;
            }
        }
        ran
    }
}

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
        /// zmx inside that app, relative to it.
        relative_zmx: PathBuf,
        /// Names the installed zmx file: it changes whenever an install replaces zmx.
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
            let relative_zmx = zmx.strip_prefix(&app).ok()?.to_path_buf();
            let metadata = fs::metadata(&zmx).ok()?;
            let identity = format!(
                "{}:{}:{}:{}:{}:{}",
                app.display(),
                metadata.dev(),
                metadata.ino(),
                metadata.size(),
                metadata.mtime(),
                metadata.mtime_nsec()
            );
            Some(Self {
                app,
                relative_zmx,
                key: fnv1a_hex(identity.as_bytes()),
                root,
            })
        }

        fn host_dir(&self) -> PathBuf {
            self.root.join(&self.key)
        }

        pub(super) fn host_app(&self) -> PathBuf {
            let app_name = self.app.file_name().unwrap_or_default();
            self.host_dir().join(app_name)
        }

        fn host_zmx(&self) -> PathBuf {
            self.host_app().join(&self.relative_zmx)
        }

        /// The cloned zmx (and whether this call created the clone), cloning the app first when this zmx has no copy yet.
        pub(super) fn ensure(&self) -> io::Result<(PathBuf, bool)> {
            let host_zmx = self.host_zmx();
            let _guard = CLONE_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if host_zmx.is_file() {
                note_issued(&self.key);
                return Ok((host_zmx, false));
            }
            fs::create_dir_all(&self.root)?;
            let partial = self
                .root
                .join(format!(".{}.partial-{}", self.key, std::process::id()));
            let _ = fs::remove_dir_all(&partial);
            fs::create_dir(&partial)?;
            let made = clone_tree(
                &self.app,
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
            Ok((host_zmx, true))
        }

        /// CDXC:Zmx 2026-11-14 WHY: macOS can refuse to run zmx from the clone while it runs the same bytes from the app: on 2026-11-14 a source build signed with an Apple Development certificate (not notarized) ran from /Applications, but from the clone the kernel logged "ASP: Security policy would not allow process" and the process waited in dyld forever, so every new session's launchd job hung, never registered, and the app showed "Couldn't open this terminal". Only running it tells, so the clone's `zmx version` must finish once per installed zmx before daemons run from it; one that macOS holds is killed and daemons run from the app as before this clone existed.
        pub(super) fn runs(&self, host_zmx: &Path) -> bool {
            let mut verdicts = RUN_CHECKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *verdicts.entry(self.key.clone()).or_insert_with(|| {
                let runs = runs_within(host_zmx, RUN_CHECK_TIMEOUT);
                if !runs {
                    eprintln!(
                        "[gxserver] session daemons run from {} because macOS did not let its copy's zmx run within {} s",
                        self.app.display(),
                        RUN_CHECK_TIMEOUT.as_secs()
                    );
                }
                runs
            })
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

    /// Returns `<root>/<key>/<App>.app` when `zmx_executable` sits inside a session-host copy.
    pub(super) fn session_host_app_for_zmx(root: &Path, zmx_executable: &Path) -> Option<PathBuf> {
        let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let canonical_zmx =
            fs::canonicalize(zmx_executable).unwrap_or_else(|_| zmx_executable.to_path_buf());
        let relative = canonical_zmx.strip_prefix(&canonical_root).ok()?;
        let mut components = relative.components();
        let key = components.next()?;
        let app = components.next()?;
        let app_path = canonical_root.join(key).join(app);
        (app_path.extension().is_some_and(|ext| ext == "app") && app_path.is_dir())
            .then_some(app_path)
    }

    /// Best-effort `lsregister -u` so macOS stops offering a session-host copy in Finder's Open
    /// With menu (GitHub #738). Does not edit Info.plist (preserves the code signature) and does
    /// not affect running processes. Returns `true` when LaunchServices succeeded or reported
    /// `-10814` (`kLSApplicationNotFoundErr`, already absent).
    pub(super) fn unregister_bundle(app_path: &Path) -> bool {
        match Command::new(LSREGISTER)
            .arg("-u")
            .arg(app_path)
            .stdin(Stdio::null())
            .output()
        {
            Ok(output) if output.status.success() => true,
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                // -10814 (kLSApplicationNotFoundErr): bundle is already absent from LaunchServices.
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
                    "[gxserver] failed to run lsregister -u {}: {error}",
                    app_path.display()
                );
                false
            }
        }
    }

    fn unregister_bundle_if_needed(app_path: &Path) {
        let _ = super::dedup::unregister_with_dedup(
            &super::dedup::TRACKER,
            app_path,
            false,
            unregister_bundle,
        );
    }

    /// Spawns a background thread to unregister `app_path` from LaunchServices without blocking
    /// when not already unregistered at its current metadata signature.
    pub(super) fn unregister_bundle_async(app_path: PathBuf) {
        let _ = thread::Builder::new()
            .name("session-host-lsregister".to_string())
            .spawn(move || unregister_bundle_if_needed(&app_path));
    }

    /// Spawns a background thread to force-unregister `app_path` (used right after launching a
    /// session daemon from the clone) and records its signature on success.
    pub(super) fn unregister_bundle_async_force(app_path: PathBuf) {
        let _ = thread::Builder::new()
            .name("session-host-lsregister".to_string())
            .spawn(move || {
                let _ = super::dedup::unregister_with_dedup(
                    &super::dedup::TRACKER,
                    &app_path,
                    true,
                    unregister_bundle,
                );
            });
    }

    /// Unregisters every `.app` bundle directly inside a session-host entry directory, and the
    /// bundles of the gxserver package inside it (the GhostexSessions.app daemons run from),
    /// unconditionally before deleting that unused copy.
    fn unregister_host_dir_bundles_force(host_dir: &Path) {
        for app in super::dedup::app_bundles_in(host_dir) {
            for nested in
                super::dedup::app_bundles_in(&app.join(super::dedup::GXSERVER_PACKAGE_IN_APP))
            {
                let _ = unregister_bundle(&nested);
            }
            let _ = unregister_bundle(&app);
        }
    }

    #[allow(non_camel_case_types)]
    type notify_status = u32;

    extern "C" {
        /// libnotify (part of libSystem): writes the token to `notify_fd` each time `name` is posted.
        fn notify_register_file_descriptor(
            name: *const libc::c_char,
            notify_fd: *mut libc::c_int,
            flags: libc::c_int,
            out_token: *mut libc::c_int,
        ) -> notify_status;
    }

    /// How long LaunchServices must stay quiet before the copies are unregistered again: a new
    /// session registers both bundles of its copy within a few milliseconds of each other.
    const REGISTRATION_SETTLE: Duration = Duration::from_secs(1);

    /// Whether `fd` has data within `timeout` (`None` waits forever).
    fn wait_readable(fd: libc::c_int, timeout: Option<Duration>) -> bool {
        let mut poll_fd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout_ms = timeout.map_or(-1, |timeout| {
            libc::c_int::try_from(timeout.as_millis()).unwrap_or(libc::c_int::MAX)
        });
        loop {
            let ready = unsafe { libc::poll(&mut poll_fd, 1, timeout_ms) };
            if ready >= 0 {
                return ready > 0 && poll_fd.revents & libc::POLLIN != 0;
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return false;
            }
        }
    }

    /// Unregisters the copies under `root` again after every change to the user's LaunchServices
    /// database, which is how a copy tccd registered gets out of Open With within a second or two.
    /// An unregister that finds nothing registered posts no change, so this settles after one extra
    /// pass. `first` runs once the notification is registered, so no change made meanwhile is
    /// missed. Returns only if the notification cannot be registered or read.
    pub(super) fn watch_registrations(root: &Path, first: impl FnOnce()) {
        let uid = unsafe { libc::getuid() };
        let Ok(name) = CString::new(format!("user.uid.{uid}.com.apple.LaunchServices.database"))
        else {
            return;
        };
        let mut fd: libc::c_int = -1;
        let mut token: libc::c_int = 0;
        let status =
            unsafe { notify_register_file_descriptor(name.as_ptr(), &mut fd, 0, &mut token) };
        if status != 0 || fd < 0 {
            eprintln!(
                "[gxserver] session-host copies are unregistered only at start and launch: LaunchServices change notifications are unavailable (notify status {status})"
            );
            return;
        }
        first();
        let mut buffer = [0u8; 256];
        loop {
            if !wait_readable(fd, None) {
                return;
            }
            // Read what arrived, and keep reading until LaunchServices stays quiet for a moment.
            loop {
                if unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) } <= 0 {
                    return;
                }
                if !wait_readable(fd, Some(REGISTRATION_SETTLE)) {
                    break;
                }
            }
            unregister_existing(root);
        }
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
        let Ok(output) = Command::new(LSREGISTER)
            .args(["-dump", "Bundle"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return;
        };
        if !output.status.success() {
            return;
        }
        let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let text = String::from_utf8_lossy(&output.stdout);
        for path in registered_paths_under(&text, &[root, &canonical_root]) {
            if !path.exists() {
                let _ = unregister_bundle(&path);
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

    /// Unregisters every existing session-host app copy under `root` (skipping in-progress partial
    /// clones and any bundle already successfully unregistered with an unchanged metadata
    /// signature), evicting deleted paths from the in-memory tracker.
    pub(super) fn unregister_existing(root: &Path) {
        let _ = super::dedup::sweep_existing_with_dedup(
            &super::dedup::TRACKER,
            root,
            unregister_bundle,
        );
    }

    /// Removes every copy but `current` that no running program was started from, and partial copies left by an ended gxserver.
    /// Unregisters each copy (both of its bundles) from LaunchServices before deleting it, so no entry outlives its folder.
    pub(super) fn remove_unused(root: &Path, current: Option<&str>) {
        let _guard = CLONE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        let running: Vec<PathBuf> = crate::setup::running_executable_paths()
            .into_iter()
            .map(|exe| fs::canonicalize(&exe).unwrap_or(exe))
            .collect();
        let own_partial_suffix = format!(".partial-{}", std::process::id());
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if Some(name.as_str()) == current
                || name.ends_with(&own_partial_suffix)
                || is_recently_issued(&name)
            {
                continue;
            }
            let path = fs::canonicalize(entry.path()).unwrap_or_else(|_| entry.path());
            if running.iter().any(|exe| exe.starts_with(&path)) {
                continue;
            }
            unregister_host_dir_bundles_force(&path);
            let _ = fs::remove_dir_all(&path);
            super::dedup::TRACKER
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .evict_under(&path);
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
