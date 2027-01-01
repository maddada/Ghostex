use std::{
    any::Any,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use serde::Deserialize;

use crate::paths::GxserverPaths;

use super::{
    binary::managed_tailcat_binary, read_tailcat_binary_version, resolve_host_tailcat_binary,
    start_tailcat_from_persisted_state, TailcatRuntime,
};

/// The tailcat version this gxserver installs, and the newest Settings > Updates offers.
///
/// CDXC:RemotePairing 2026-09-15 SEE-ALSO:
/// apps/mobile/tailcat-bridge/go.mod pins the tailcat library the phone app tunnels with; keep it at least as new as this helper.
/// v0.6.0 serves addresses with a WireGuard pre-shared key that clients v0.5.0 and older cannot complete a handshake with, which is exactly the skew that broke phone pairing on 2026-09-15.
/// Raising it offers every Mac and Windows computer an Update of its helper (server/src/updates/items.rs); check first that the new version serves the same address from the same key, or Update keeps the old helper (`update`).
macro_rules! tailcat_version {
    () => {
        "v0.6.0"
    };
}
pub(crate) const TAILCAT_VERSION: &str = tailcat_version!();
const TAILCAT_MODULE: &str = concat!(
    "github.com/tailscale/tailcat/cmd/tailcat@",
    tailcat_version!()
);

static INSTALLATION: Mutex<InstallationStatus> = Mutex::new(InstallationStatus {
    running: false,
    updating: false,
    progress: None,
    error: None,
});

#[derive(Clone)]
pub(crate) struct InstallationStatus {
    pub running: bool,
    /// The running job is an Update of a helper that is already installed.
    pub updating: bool,
    pub progress: Option<String>,
    /// What went wrong, in plain words (the detail goes to gxserver's log).
    pub error: Option<String>,
}

fn installation() -> MutexGuard<'static, InstallationStatus> {
    INSTALLATION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn installation_status() -> InstallationStatus {
    installation().clone()
}

/// A failure the user reads (`plain`) and the detail gxserver logs.
#[derive(Debug)]
struct Failure {
    plain: String,
    detail: String,
}

impl Failure {
    fn new(plain: impl Into<String>, detail: impl std::fmt::Display) -> Self {
        Self {
            plain: plain.into(),
            detail: detail.to_string(),
        }
    }
}

type Step<T> = Result<T, Failure>;

const NO_NETWORK: &str =
    "Ghostex couldn't reach the download server, so check that this computer is online and try again.";
const BUILD_FAILED: &str =
    "The Easy Connect helper didn't build on this computer, so try again or send feedback if it keeps happening.";
const INSTALL_STOPPED: &str =
    "The Easy Connect helper's install stopped unexpectedly before it finished, so try again.";
const DISK_FULL: &str =
    "There isn't enough free disk space to save the Easy Connect helper, so free some room and try again.";
const SAVE_FAILED: &str =
    "Ghostex couldn't save the Easy Connect helper on this computer, so check disk space and permissions and try again.";
#[cfg(target_os = "linux")]
const DOWNLOAD_REFUSED: &str =
    "The Easy Connect helper download didn't pass Ghostex's safety checks, so it wasn't installed.";
#[cfg(target_os = "linux")]
const DOWNLOAD_BLOCKED: &str =
    "Something on your network blocked the Easy Connect helper download, so check Download proxy in Settings > Updates and try again.";
#[cfg(target_os = "linux")]
const DOWNLOAD_SERVER: &str =
    "The download server couldn't finish sending the Easy Connect helper, so try again in a few minutes.";
#[cfg(target_os = "linux")]
const INVALID_PROXY: &str =
    "The Download proxy address in Settings > Updates isn't valid, so check it and try again.";
#[cfg(target_os = "linux")]
const DOWNLOAD_FAILED: &str =
    "Ghostex couldn't finish downloading the Easy Connect helper, so try again.";

/// The prebuilt helper a Linux release seals as an on-demand component (`components.tailcat` in
/// on-demand-resources.json, tooling/tailcat/build-component.sh).
#[cfg(target_os = "linux")]
const TAILCAT_COMPONENT: &str = "tailcat";
#[cfg(target_os = "linux")]
const TAILCAT_COMPONENT_TITLE: &str = "Easy Connect helper";

/// Whether the build's output says it couldn't reach the network (the Go module proxy).
fn looks_offline(output: &str) -> bool {
    let output = output.to_ascii_lowercase();
    [
        "dial tcp",
        "no such host",
        "i/o timeout",
        "connection refused",
        "network is unreachable",
        "tls handshake timeout",
        "proxy.golang.org",
    ]
    .iter()
    .any(|sign| output.contains(sign))
}

/*
CDXC:RemotePairing 2026-09-05 DECISION:
User: install the Tailcat CLI with one click instead of copying a command into a terminal.
The job belongs to the daemon so closing Settings does not cancel it; status polling reports progress and failures across reopened pages.

CDXC:RemotePairing 2026-11-11 DECISION:
GitHub #559: a Mac had Easy Connect on with no helper and no install running, and the only words were "Reinstall Ghostex", which cannot fix it (the Mac app does not carry the helper). The user: "please make this have good ux. i dont want to bundle tailcat tho since it'll increase size of app. also please add tailcat in updates system so we can click to update it when update comes". So the helper stays a separate install: Connect a phone and Settings > Devices say plainly that it isn't installed yet and offer Install, every step reports here (downloading with a percentage, building, done), a failure says in plain words what to do, and Settings > Updates lists the helper with Update when this gxserver pins a newer version than the one installed (`start_update`).
*/
/// Installs the helper when this computer has none Easy Connect can use; once it is in place,
/// Easy Connect starts on it if it is turned on.
pub(crate) fn start_installation(paths: GxserverPaths, runtime: TailcatRuntime) {
    start_job(paths, runtime, false);
}

/// At gxserver's start on Linux: Easy Connect is on and no helper is left, which is what a
/// computer that hosted with the copy an older Linux package carried finds after updating to a
/// package without it (CDXC:RemotePairing 2026-12-03 below), so the helper downloads again. The
/// same version from the same saved key serves the same address, so paired devices reconnect.
#[cfg(target_os = "linux")]
pub(crate) fn install_helper_missing_at_start(paths: &GxserverPaths, runtime: &TailcatRuntime) {
    if crate::components::sealed(TAILCAT_COMPONENT).is_none() {
        return;
    }
    let status = super::read_tailcat_status_payload_for_paths(paths, runtime);
    if status.enabled && !status.binary_found {
        start_installation(paths.clone(), runtime.clone());
    }
}

/// Builds (Linux: downloads) the pinned helper again over Ghostex's own install and, when Easy Connect hosts with
/// it, starts the helpers again on it (`update`). `false` when an install or update already runs.
pub(crate) fn start_update(paths: GxserverPaths, runtime: TailcatRuntime) -> bool {
    start_job(paths, runtime, true)
}

fn start_job(paths: GxserverPaths, runtime: TailcatRuntime, updating: bool) -> bool {
    start_job_with(updating, move || {
        if updating {
            update(&paths, &runtime)
        } else {
            install(&paths)?;
            runtime.forget_binary_version();
            progress("Starting Easy Connect…");
            start_tailcat_from_persisted_state(&paths, &runtime);
            Ok(())
        }
    })
}

fn finish_job(error: Option<String>) {
    let succeeded = error.is_none();
    *installation() = InstallationStatus {
        running: false,
        updating: false,
        progress: None,
        error,
    };
    // Settings > Updates reads the helper's new version (or its absence) on its next ask.
    crate::updates::items::changed(crate::updates::items::EASY_CONNECT_ITEM, succeeded);
}

/// Clears `INSTALLATION.running` if the worker thread unwinds before `finish`.
struct JobGuard {
    finished: bool,
}

impl JobGuard {
    fn finish(mut self, error: Option<String>) {
        self.finished = true;
        finish_job(error);
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if !self.finished {
            finish_job(Some(INSTALL_STOPPED.into()));
        }
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(text) = payload.downcast_ref::<&str>() {
        text
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.as_str()
    } else {
        "panicked"
    }
}

/// Runs `work` on its own OS thread without requiring a Tokio runtime context.
///
/// CDXC:RemotePairing 2026-12-30 WHY:
/// Linux startup checks for a missing helper on the `gx-tailcat-startup` OS thread (outside
/// Tokio). Calling `tokio::spawn` there panicked immediately after setting `running = true`,
/// leaving `INSTALLATION.running` stuck forever so Settings' Install did nothing until restart.
/// Everything in an install or update is blocking I/O, so a named OS thread with `catch_unwind`
/// and a drop guard works from any thread and always clears `running` after any failure, panic
/// or thread-spawn error.
fn start_job_with<F>(updating: bool, work: F) -> bool
where
    F: FnOnce() -> Step<()> + Send + 'static,
{
    {
        let mut status = installation();
        if status.running {
            return false;
        }
        *status = InstallationStatus {
            running: true,
            updating,
            progress: Some(if updating {
                "Getting ready to update the Easy Connect helper…".into()
            } else {
                "Getting ready to install the Easy Connect helper…".into()
            }),
            error: None,
        };
    }
    let spawned = std::thread::Builder::new()
        .name("gx-tailcat-install".to_string())
        .spawn(move || {
            let guard = JobGuard { finished: false };
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let error = match outcome {
                Ok(Ok(())) => None,
                Ok(Err(failure)) => {
                    eprintln!(
                        "[gxserver] Easy Connect helper {} failed: {}",
                        if updating { "update" } else { "install" },
                        failure.detail
                    );
                    Some(failure.plain)
                }
                Err(payload) => {
                    eprintln!(
                        "[gxserver] Easy Connect helper job stopped: {}",
                        panic_message(payload.as_ref())
                    );
                    Some(INSTALL_STOPPED.into())
                }
            };
            guard.finish(error);
        });
    if let Err(error) = spawned {
        eprintln!(
            "[gxserver] Easy Connect helper {} thread failed to start: {error}",
            if updating { "update" } else { "install" },
        );
        finish_job(Some(INSTALL_STOPPED.into()));
        return false;
    }
    true
}

fn progress(message: &str) {
    installation().progress = Some(message.into());
}

struct InstallDirectory(PathBuf);

impl Drop for InstallDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn install(paths: &GxserverPaths) -> Step<()> {
    // Only Ghostex's own install counts as installed: a `tailcat` elsewhere (PATH, `~/go/bin`) is
    // nothing Ghostex checked, so it never stands in for the download.
    if managed_helper_is_current() && resolve_host_tailcat_binary(paths).is_some() {
        return Ok(());
    }
    let directory = build_directory(paths)?;
    let built = obtain(&directory.0)?;
    progress("Finishing up…");
    let destination = managed_tailcat_binary();
    let parent = helper_directory(&destination)?;
    let staged = stage_beside(&built, &parent)?;
    let result = fs::rename(&staged, &destination);
    if result.is_err() {
        let _ = fs::remove_file(&staged);
    }
    result.map_err(|error| save_failure(&error))?;
    Ok(())
}

fn build_directory(paths: &GxserverPaths) -> Step<InstallDirectory> {
    let directory = InstallDirectory(
        paths
            .app_cache_dir
            .join("tailcat-install")
            .join(uuid::Uuid::new_v4().to_string()),
    );
    fs::create_dir_all(&directory.0).map_err(|error| save_failure(&error))?;
    Ok(directory)
}

fn looks_disk_full(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "no space left",
        "not enough space",
        "disk full",
        "enospc",
        "os error 28",
        "os error 112",
    ]
    .iter()
    .any(|sign| lower.contains(sign))
}

fn save_failure(error: &std::io::Error) -> Failure {
    let plain =
        if error.kind() == std::io::ErrorKind::StorageFull || looks_disk_full(&error.to_string()) {
            DISK_FULL
        } else {
            SAVE_FAILED
        };
    Failure::new(plain, error)
}

#[cfg(target_os = "linux")]
fn prebuilt_download_failure(error: crate::components::DownloadError) -> Failure {
    use crate::components::DownloadFailureReason;
    let plain = match error.reason {
        DownloadFailureReason::Offline => NO_NETWORK,
        DownloadFailureReason::Blocked => DOWNLOAD_BLOCKED,
        DownloadFailureReason::Server => DOWNLOAD_SERVER,
        DownloadFailureReason::Checksum => DOWNLOAD_REFUSED,
        DownloadFailureReason::Other => {
            if looks_disk_full(&error.message) {
                DISK_FULL
            } else if error.message.starts_with("Could not write ") {
                SAVE_FAILED
            } else if error.message.starts_with("The proxy address in Settings") {
                INVALID_PROXY
            } else {
                DOWNLOAD_FAILED
            }
        }
    };
    Failure::new(plain, error.message)
}

#[cfg(target_os = "linux")]
fn prebuilt_unpack_failure(error: String) -> Failure {
    let plain = if looks_disk_full(&error) {
        DISK_FULL
    } else if error.starts_with("Could not save ")
        || error.starts_with("Could not install ")
        || error.starts_with("Could not preserve ")
        || error.starts_with("Could not inspect ")
    {
        SAVE_FAILED
    } else {
        let lower = error.to_ascii_lowercase();
        if lower.contains("permission denied") || lower.contains("read-only file system") {
            SAVE_FAILED
        } else {
            DOWNLOAD_REFUSED
        }
    };
    Failure::new(plain, error)
}

/// The pinned helper in `directory`, ready to move into place: on Linux the prebuilt one the
/// release sealed (`download_prebuilt`), elsewhere (and in a Linux build that sealed none) built
/// with a private Go toolchain (`build`).
fn obtain(directory: &Path) -> Step<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        if let Some(sealed) = crate::components::sealed(TAILCAT_COMPONENT) {
            return download_prebuilt(&sealed, directory);
        }
        // A Linux desktop release always seals the helper; without a usable entry the package is
        // broken, and building an unchecked helper instead would hide that.
        if crate::components::manifest_is_linux_desktop_release() {
            return Err(Failure::new(
                DOWNLOAD_REFUSED,
                "this package's sealed manifest has no usable Easy Connect helper entry",
            ));
        }
    }
    build(directory)
}

/// Whether Ghostex's own install is in place (a regular file, not a link) and reports a version
/// that can dial a current server.
fn managed_helper_is_current() -> bool {
    let managed = managed_tailcat_binary();
    fs::symlink_metadata(&managed).is_ok_and(|metadata| metadata.is_file())
        && read_tailcat_binary_version(&managed)
            .is_some_and(|version| ghostex_paths::tailcat::tailcat_version_supported(&version))
}

/// The folders Ghostex's install lives in (`tailcat/` and `tailcat/bin/` in the data folder),
/// made when missing. A link in their place is refused: it would put the helper Ghostex runs
/// somewhere else.
fn helper_directory(destination: &Path) -> Step<PathBuf> {
    let parent = destination
        .parent()
        .ok_or_else(|| Failure::new(BUILD_FAILED, "missing helper directory"))?
        .to_path_buf();
    let grandparent = parent
        .parent()
        .ok_or_else(|| Failure::new(BUILD_FAILED, "missing helper directory"))?;
    // The data folder itself is gxserver's; the two levels below it are made one at a time, each
    // checked before and after, so nothing is ever created through a link.
    for directory in [grandparent, parent.as_path()] {
        match fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.is_dir() => continue,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(directory) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(save_failure(&error)),
                }
                if fs::symlink_metadata(directory).is_ok_and(|metadata| metadata.is_dir()) {
                    continue;
                }
            }
            Err(error) => return Err(save_failure(&error)),
        }
        return Err(Failure::new(
            format!(
                "Ghostex couldn't save Easy Connect on this computer, because {} isn't a folder. Remove it, then try again.",
                directory.display()
            ),
            format!("{} is not a folder", directory.display()),
        ));
    }
    Ok(parent)
}

/*
CDXC:RemotePairing 2026-12-03 DECISION:
User (Q5944, app-size page): "Linux packages: install the Easy Connect helper (tailcat) only when used?": "Do it". The Linux packages no longer carry the helper (about 7 MB of every download), so the first Easy Connect use downloads it like on Mac and Windows, but as the prebuilt helper the Linux release already builds, sealed as the `tailcat` component, instead of minutes of building with Go. The archive is checked against the size, SHA-256 and Ghostex's Ed25519 signature the release sealed before it is unpacked (crate::components), and the helper must report the pinned version before it is moved into place. The steps and plain failure words are the install's own (GitHub #559 above); Settings > Updates offers Update the same way.
SEE-ALSO: tooling/tailcat/build-component.sh (the archive), tooling/release-gpui/linux-stage.sh (drops the helper from the desktop packages), server/package-remote-linux.mjs (remote computers and Cloud Boxes keep it bundled).
*/
#[cfg(target_os = "linux")]
fn download_prebuilt(
    sealed: &crate::components::SealedComponent,
    directory: &Path,
) -> Step<PathBuf> {
    // The version is signed with the archive (`<pinned version>-<first 12 of the helper's
    // SHA-256>`, tooling/tailcat/build-component.sh): an entry for another tailcat version is
    // refused before anything is downloaded, and the unpacked helper must hash to it before it runs.
    let Some(helper_sha_prefix) = sealed
        .component_version
        .strip_prefix(&format!("{TAILCAT_VERSION}-"))
        .filter(|prefix| prefix.len() == 12 && prefix.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
    else {
        return Err(Failure::new(
            DOWNLOAD_REFUSED,
            format!(
                "the sealed helper is {}, not {TAILCAT_VERSION}",
                sealed.component_version
            ),
        ));
    };
    progress("Downloading the Easy Connect helper…");
    let archive = directory.join("tailcat-component.tar.gz");
    let shown = std::cell::Cell::new(None);
    crate::components::fetch_verified(sealed, TAILCAT_COMPONENT_TITLE, &archive, &|done, total| {
        let Some(percent) = (done * 100).checked_div(total) else {
            return;
        };
        if shown.replace(Some(percent)) != Some(percent) {
            progress(&format!(
                "Downloading the Easy Connect helper… {percent}% of {} MB",
                total.div_ceil(1024 * 1024)
            ));
        }
    })
    .map_err(prebuilt_download_failure)?;
    progress("Unpacking the Easy Connect helper…");
    let unpacked = directory.join("component");
    let name = managed_tailcat_binary()
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| "tailcat".into());
    crate::components::unpack_into_place(
        &archive,
        &directory.join("component-staging"),
        &unpacked,
        TAILCAT_COMPONENT_TITLE,
        &|staging| {
            fs::symlink_metadata(staging.join(&name))
                .is_ok_and(|metadata| metadata.is_file())
                .then_some(())
                .ok_or_else(|| "the download holds no tailcat".to_string())
        },
    )
    .map_err(prebuilt_unpack_failure)?;
    let helper = unpacked.join(&name);
    use sha2::Digest as _;
    let helper_sha = fs::read(&helper)
        .map(|bytes| hex::encode(sha2::Sha256::digest(&bytes)))
        .map_err(|error| save_failure(&error))?;
    if !helper_sha.starts_with(&helper_sha_prefix) {
        return Err(Failure::new(
            DOWNLOAD_REFUSED,
            format!("the unpacked helper hashes to {helper_sha}, not {helper_sha_prefix}…"),
        ));
    }
    let version = read_tailcat_binary_version(&helper);
    if version.as_deref() != Some(TAILCAT_VERSION) {
        return Err(Failure::new(
            DOWNLOAD_REFUSED,
            format!("the downloaded helper reports {version:?}, not {TAILCAT_VERSION}"),
        ));
    }
    Ok(helper)
}

/// Downloads a private Go toolchain and builds the pinned helper with it; returns the built file.
fn build(directory: &Path) -> Step<PathBuf> {
    let go = download_toolchain(directory)?;
    progress("Building the Easy Connect helper. This takes a few minutes…");
    let bin_dir = directory.join("bin");
    fs::create_dir_all(&bin_dir).map_err(|error| save_failure(&error))?;
    // CDXC:RemotePairing 2026-09-05 WHY: A private Go toolchain makes the install work without Homebrew, developer tools, or changes to the user's Go environment, including on macOS where upstream does not ship a binary archive.
    run_command(
        Command::new(go)
            .args(["install", TAILCAT_MODULE])
            .current_dir(directory)
            .env("GOENV", "off")
            .env("GOWORK", "off")
            .env("GOFLAGS", "-modcacherw")
            .env("GOMAXPROCS", "2")
            .env("GOOS", go_os())
            .env("GOARCH", go_arch()?)
            .env("GOROOT", directory.join("go"))
            .env("GOTOOLCHAIN", "local")
            .env("GOPATH", directory.join("gopath"))
            .env("GOCACHE", directory.join("go-cache"))
            .env("GOBIN", &bin_dir)
            .env("CGO_ENABLED", "0"),
        directory,
        Duration::from_secs(15 * 60),
    )?;
    let built = bin_dir.join(
        managed_tailcat_binary()
            .file_name()
            .unwrap_or_else(|| std::ffi::OsStr::new("tailcat")),
    );
    if read_tailcat_binary_version(&built).is_none() {
        return Err(Failure::new(
            BUILD_FAILED,
            "the built helper did not answer its version check",
        ));
    }
    Ok(built)
}

/// A copy of `built` in `parent` under a hidden name, flushed and ready to be renamed into place.
fn stage_beside(built: &Path, parent: &Path) -> Step<PathBuf> {
    fs::create_dir_all(parent).map_err(|error| save_failure(&error))?;
    let staged = parent.join(format!(".tailcat-{}", uuid::Uuid::new_v4()));
    let copied = (|| -> std::io::Result<()> {
        let mut src = File::open(built)?;
        let permissions = src.metadata()?.permissions();
        let mut dst = File::create(&staged)?;
        std::io::copy(&mut src, &mut dst)?;
        dst.sync_all()?;
        fs::set_permissions(&staged, permissions)?;
        Ok(())
    })();
    if let Err(error) = copied {
        let _ = fs::remove_file(&staged);
        return Err(save_failure(&error));
    }
    Ok(staged)
}

/// How long the new helper gets to come up and publish its addresses after an update.
const UPDATE_START_WAIT: Duration = Duration::from_secs(45);

/// The two addresses paired devices dial (the public relays' and the chosen relay's), as the
/// running helpers publish them; `None` for a lane that isn't serving.
fn published_addresses(runtime: &TailcatRuntime) -> (Option<String>, Option<String>) {
    let snapshot = runtime.snapshot();
    (snapshot.token, snapshot.relay.token)
}

/*
CDXC:RemotePairing 2026-11-11 DECISION:
User (GitHub #559): "add tailcat in updates system so we can click to update it when update comes". The brief adds: an update must not drop a connection for longer than a helper restart takes, and must never change pairing, approval or which devices are allowed in.
WHY: the new helper is built next to the running one first (minutes, while every link keeps working), then renamed over Ghostex's install, which a running helper doesn't notice, and the helpers start again once on the new file, with the saved state untouched: the same keys, the same allow-list, the same ports. A tailcat version that writes a different address from the same key would cut off every paired device (v0.6.0 did, with its pre-shared key), so the addresses the new helpers publish are compared with the ones before, and a different address, or a helper that doesn't come up, puts the old file back and starts the helpers on it again.
SEE-ALSO: server/src/tailcat/binary.rs (`select_host_tailcat_binary`: an update never moves hosting to another helper), server/src/updates/items.rs (the Updates row), supervisor.rs (`restart_helpers`).
*/
fn update(paths: &GxserverPaths, runtime: &TailcatRuntime) -> Step<()> {
    let destination = managed_tailcat_binary();
    let parent = helper_directory(&destination)?;
    let directory = build_directory(paths)?;
    let built = obtain(&directory.0)?;
    progress("Finishing up…");
    let hosts_with_managed = resolve_host_tailcat_binary(paths).as_deref() == Some(&*destination);
    let before = published_addresses(runtime);
    let staged = stage_beside(&built, &parent)?;
    let previous = parent.join(format!(".tailcat-previous-{}", uuid::Uuid::new_v4()));
    let had_previous = swap_in_helper(&staged, &destination, &previous)?;
    runtime.forget_binary_version();
    let serving = before.0.is_some() || before.1.is_some();
    if !hosts_with_managed || !serving {
        // Nothing runs on this file now: the next start uses it.
        let _ = fs::remove_file(&previous);
        return Ok(());
    }
    progress("Starting Easy Connect again on the new helper…");
    runtime.restart_helpers(paths, "helperUpdated");
    let after = wait_for_addresses(runtime, &before);
    if after.as_ref() == Some(&before) {
        let _ = fs::remove_file(&previous);
        return Ok(());
    }
    // Put the helper that served these addresses back, and serve them again.
    let plain = if after.is_none() {
        "The new Easy Connect helper didn't start, so Ghostex went back to the one you had. Your phones and computers connect as before."
    } else {
        "This Easy Connect helper version would give this computer a new address and cut off your paired phones and computers, so Ghostex kept the one you had."
    };
    if had_previous {
        let _ = fs::rename(&previous, &destination);
        runtime.forget_binary_version();
        runtime.restart_helpers(paths, "helperUpdateRolledBack");
    }
    Err(Failure::new(
        plain,
        format!("addresses before {before:?}, after {after:?}"),
    ))
}

/// Puts `staged` in place of `destination`, keeping the helper that was there at `previous` (a
/// name of its own) for going back. Returns whether there was one.
///
/// On Unix the helper in place stays there until one rename swaps the new one in, so a lookup
/// never finds the place empty; a hard link keeps the old one. Windows cannot rename over a
/// helper that is running, so there the old one is moved aside first, as before.
fn swap_in_helper(staged: &Path, destination: &Path, previous: &Path) -> Step<bool> {
    let had_previous = fs::symlink_metadata(destination).is_ok_and(|metadata| metadata.is_file());
    #[cfg(unix)]
    {
        if had_previous {
            if let Err(error) = fs::hard_link(destination, previous) {
                let _ = fs::remove_file(staged);
                return Err(save_failure(&error));
            }
        }
        if let Err(error) = fs::rename(staged, destination) {
            let _ = fs::remove_file(staged);
            let _ = fs::remove_file(previous);
            return Err(save_failure(&error));
        }
    }
    #[cfg(not(unix))]
    {
        if had_previous {
            if let Err(error) = fs::rename(destination, previous) {
                let _ = fs::remove_file(staged);
                return Err(save_failure(&error));
            }
        }
        if let Err(error) = fs::rename(staged, destination) {
            let _ = fs::remove_file(staged);
            if had_previous {
                let _ = fs::rename(previous, destination);
            }
            return Err(save_failure(&error));
        }
    }
    Ok(had_previous)
}

/// The addresses the helpers publish once every lane that served before serves again; `None`
/// when they didn't within [`UPDATE_START_WAIT`].
fn wait_for_addresses(
    runtime: &TailcatRuntime,
    before: &(Option<String>, Option<String>),
) -> Option<(Option<String>, Option<String>)> {
    let deadline = Instant::now() + UPDATE_START_WAIT;
    loop {
        let now = published_addresses(runtime);
        let ready =
            (before.0.is_none() || now.0.is_some()) && (before.1.is_none() || now.1.is_some());
        if ready {
            return Some(now);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[derive(Deserialize)]
struct GoRelease {
    stable: bool,
    files: Vec<GoArchive>,
}

#[derive(Deserialize)]
struct GoArchive {
    filename: String,
    os: String,
    arch: String,
    kind: String,
    sha256: String,
    #[serde(default)]
    size: u64,
}

fn go_os() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else {
        std::env::consts::OS
    }
}

fn go_arch() -> Step<&'static str> {
    match std::env::consts::ARCH {
        "aarch64" => Ok("arm64"),
        "x86_64" => Ok("amd64"),
        other => Err(Failure::new(
            format!("Easy Connect isn't available for this computer's processor ({other}). Use Tailscale or your own network to connect your phone."),
            other,
        )),
    }
}

fn download_toolchain(directory: &Path) -> Step<PathBuf> {
    progress("Downloading the build tools…");
    let agent: ureq::Agent = crate::http_agent::config()
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let catalog = agent
        .get("https://go.dev/dl/?mode=json")
        .call()
        .map_err(|error| {
            Failure::new(NO_NETWORK, format!("read the Go download catalog: {error}"))
        })?;
    let releases: Vec<GoRelease> = crate::http_agent::read_json(catalog).map_err(|error| {
        Failure::new(
            NO_NETWORK,
            format!("read the Go download catalog: {error:#}"),
        )
    })?;
    let arch = go_arch()?;
    let archive = releases
        .into_iter()
        .filter(|release| release.stable)
        .flat_map(|release| release.files)
        .find(|file| file.os == go_os() && file.arch == arch && file.kind == "archive")
        .ok_or_else(|| Failure::new(BUILD_FAILED, "no supported Go toolchain in the catalog"))?;
    if Path::new(&archive.filename)
        .file_name()
        .and_then(|name| name.to_str())
        != Some(&archive.filename)
    {
        return Err(Failure::new(BUILD_FAILED, "invalid Go archive filename"));
    }
    let archive_path = directory.join(&archive.filename);
    let response = agent
        .get(&format!("https://go.dev/dl/{}", archive.filename))
        .call()
        .map_err(|error| {
            Failure::new(NO_NETWORK, format!("download the Go build tools: {error}"))
        })?;
    let mut file = File::create(&archive_path).map_err(|error| save_failure(&error))?;
    let mut reader = response.into_body().into_reader().take(200 * 1024 * 1024);
    let mut buffer = vec![0u8; 256 * 1024];
    let mut done: u64 = 0;
    let mut shown = None;
    loop {
        let read = reader.read(&mut buffer).map_err(|error| {
            Failure::new(NO_NETWORK, format!("download the Go build tools: {error}"))
        })?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| save_failure(&error))?;
        done += read as u64;
        if let Some(percent) = (done * 100).checked_div(archive.size) {
            let percent = percent.min(100);
            if shown != Some(percent) {
                shown = Some(percent);
                progress(&format!(
                    "Downloading the build tools… {percent}% of {} MB",
                    archive.size.div_ceil(1024 * 1024)
                ));
            }
        }
    }
    drop(file);
    let digest = crate::managed_tools::download::sha256_file(&archive_path)
        .map_err(|error| Failure::new(BUILD_FAILED, error))?;
    if digest != archive.sha256 {
        return Err(Failure::new(
            "The build tools download arrived damaged. Try again.",
            "checksum mismatch",
        ));
    }
    progress("Unpacking the build tools…");
    if cfg!(windows) {
        File::open(&archive_path)
            .map_err(|error| error.to_string())
            .and_then(|archive| zip::ZipArchive::new(archive).map_err(|error| error.to_string()))
            .and_then(|mut archive| {
                // zip 9: refuse archives whose local headers disagree with the central directory (RUSTSEC-2026-0548).
                archive
                    .extract_with_options(
                        directory,
                        zip::read::ExtractOptions::default().enforce_header_consistency(true),
                    )
                    .map_err(|error| error.to_string())
            })
            .map_err(|error| Failure::new(BUILD_FAILED, format!("unpack Go: {error}")))?;
    } else {
        run_command(
            Command::new("/usr/bin/tar")
                .arg("-xzf")
                .arg(&archive_path)
                .arg("-C")
                .arg(directory),
            directory,
            Duration::from_secs(120),
        )?;
    }
    Ok(directory
        .join("go/bin")
        .join(if cfg!(windows) { "go.exe" } else { "go" }))
}

fn run_command(command: &mut Command, directory: &Path, timeout: Duration) -> Step<()> {
    let output_path = directory.join("build-output.txt");
    let output = File::create(&output_path).map_err(|error| save_failure(&error))?;
    let output_err = output.try_clone().map_err(|error| save_failure(&error))?;
    super::supervisor::configure_process_group(command);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(output_err)
        .stderr(output)
        .spawn()
        .map_err(|error| Failure::new(BUILD_FAILED, format!("start the build: {error}")))?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => (),
            Err(error) => {
                super::supervisor::terminate_process_group(&mut child);
                return Err(Failure::new(
                    BUILD_FAILED,
                    format!("wait for the build: {error}"),
                ));
            }
        }
        if Instant::now() >= deadline {
            super::supervisor::terminate_process_group(&mut child);
            return Err(Failure::new(
                "Building the Easy Connect helper took too long. Check that this computer is online, then try again.",
                "build timed out",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        let detail = read_tail(&output_path).unwrap_or_default();
        let plain = if looks_offline(&detail) {
            NO_NETWORK
        } else {
            BUILD_FAILED
        };
        return Err(Failure::new(
            plain,
            format!("exited with {status}: {detail}"),
        ));
    }
    Ok(())
}

/// The last 4000 bytes of the build's output.
fn read_tail(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(4000);
    file.seek(SeekFrom::Start(start))?;
    let mut detail = Vec::new();
    file.read_to_end(&mut detail)?;
    Ok(String::from_utf8_lossy(&detail).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    struct ResetInstallation;

    impl Drop for ResetInstallation {
        fn drop(&mut self) {
            *installation() = InstallationStatus {
                running: false,
                updating: false,
                progress: None,
                error: None,
            };
        }
    }

    fn wait_until_idle() -> InstallationStatus {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = installation_status();
            if !status.running {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "install job stayed marked running past deadline"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn start_job_runs_outside_tokio_blocks_duplicates_and_recovers_after_failure_or_panic() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _reset = ResetInstallation;

        // 1. Start from a plain OS thread with no Tokio runtime entered (the Linux startup path),
        //    hold the job open briefly to prove a second concurrent start is refused, then fail.
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let started = std::thread::spawn(move || {
            start_job_with(false, move || {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
                Err(Failure::new(NO_NETWORK, "simulated offline"))
            })
        })
        .join()
        .expect("starting outside Tokio must not panic");
        assert!(started);
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker started");
        assert!(installation_status().running);

        // Never two downloads at once.
        let duplicate = start_job_with(false, || Ok(()));
        assert!(!duplicate);

        let _ = release_tx.send(());
        let after_failure = wait_until_idle();
        assert!(!after_failure.running);
        assert_eq!(after_failure.error.as_deref(), Some(NO_NETWORK));

        // 2. A panic inside the worker clears `running` and surfaces a plain reason.
        let panicked = std::thread::spawn(|| {
            start_job_with(false, || -> Step<()> {
                panic!("simulated worker crash");
            })
        })
        .join()
        .expect("starting panicking job outside Tokio must not panic caller");
        assert!(panicked);
        let after_panic = wait_until_idle();
        assert!(!after_panic.running);
        assert_eq!(after_panic.error.as_deref(), Some(INSTALL_STOPPED));

        // 3. After both failure and crash, a retry works immediately without a restart.
        let retried = start_job_with(false, || Ok(()));
        assert!(retried);
        let after_retry = wait_until_idle();
        assert!(!after_retry.running);
        assert_eq!(after_retry.error, None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn prebuilt_download_verifies_valid_archive_and_refuses_bad_checksum_or_signature() {
        use sha2::Digest as _;
        use std::net::{TcpListener, TcpStream};
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _reset = ResetInstallation;

        let script = format!("#!/bin/sh\nif [ \"$1\" = \"version\" ]; then\n  echo \"{TAILCAT_VERSION}\"\n  exit 0\nfi\nexit 1\n");
        let helper_sha = hex::encode(sha2::Sha256::digest(script.as_bytes()));
        let component_version = format!("{TAILCAT_VERSION}-{}", &helper_sha[..12]);

        let mut tar_builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::default(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(script.len() as u64);
        header.set_mode(0o755);
        tar_builder
            .append_data(&mut header, "tailcat", script.as_bytes())
            .expect("append helper to tar");
        let archive_bytes = tar_builder
            .into_inner()
            .expect("finish tar")
            .finish()
            .expect("finish gzip");
        let archive_sha = hex::encode(sha2::Sha256::digest(&archive_bytes));
        let archive_len = archive_bytes.len() as u64;

        let mut corrupt_bytes = archive_bytes.clone();
        corrupt_bytes[0] ^= 0xff;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let port = listener.local_addr().expect("local addr").port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_server = Arc::clone(&stop);
        let good_payload = archive_bytes;
        let bad_payload = corrupt_bytes;

        let server = std::thread::spawn(move || {
            while !stop_server.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                if stop_server.load(Ordering::SeqCst) {
                    break;
                }
                let mut req = [0_u8; 2048];
                let Ok(read) = stream.read(&mut req) else {
                    continue;
                };
                let head = String::from_utf8_lossy(&req[..read]);
                let path = head
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                match path {
                    "/good.tar.gz" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            good_payload.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&good_payload);
                    }
                    "/bad-checksum.tar.gz" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bad_payload.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&bad_payload);
                    }
                    "/server-error.tar.gz" => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nboom",
                        );
                    }
                    _ => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });

        struct StopServer {
            stop: Arc<AtomicBool>,
            port: u16,
            thread: Option<std::thread::JoinHandle<()>>,
        }
        impl Drop for StopServer {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::SeqCst);
                let _ = TcpStream::connect(("127.0.0.1", self.port));
                if let Some(thread) = self.thread.take() {
                    let _ = thread.join();
                }
            }
        }
        let _stop_server = StopServer {
            stop,
            port,
            thread: Some(server),
        };

        let base = crate::components::SealedComponent {
            name: TAILCAT_COMPONENT.to_string(),
            component_version,
            platform: crate::components::platform_dir(),
            url: format!("http://127.0.0.1:{port}/good.tar.gz"),
            asset_name: "tailcat.tar.gz".to_string(),
            sha256: archive_sha,
            size_bytes: archive_len,
            signature: None,
        };

        // Valid archive downloads, verifies, unpacks and passes version check.
        let good_dir = tempfile::tempdir().expect("good tempdir");
        let helper = download_prebuilt(&base, good_dir.path()).expect("valid prebuilt download");
        assert_eq!(
            read_tailcat_binary_version(&helper).as_deref(),
            Some(TAILCAT_VERSION)
        );

        // Wrong checksum is refused with the safety-checks message.
        let bad_dir = tempfile::tempdir().expect("bad checksum tempdir");
        let mut bad_checksum = base.clone();
        bad_checksum.url = format!("http://127.0.0.1:{port}/bad-checksum.tar.gz");
        let err = download_prebuilt(&bad_checksum, bad_dir.path())
            .expect_err("wrong checksum must be refused");
        assert_eq!(err.plain, DOWNLOAD_REFUSED);

        // Wrong signature is refused even in debug builds.
        let bad_sig_dir = tempfile::tempdir().expect("bad signature tempdir");
        let mut bad_sig = base.clone();
        bad_sig.signature = Some("invalid-signature".to_string());
        let err =
            download_prebuilt(&bad_sig, bad_sig_dir.path()).expect_err("wrong signature refused");
        assert_eq!(err.plain, DOWNLOAD_REFUSED);

        // HTTP 500 surfaces a server-error message instead of a checksum refusal.
        let server_err_dir = tempfile::tempdir().expect("server error tempdir");
        let mut server_err = base;
        server_err.url = format!("http://127.0.0.1:{port}/server-error.tar.gz");
        let err =
            download_prebuilt(&server_err, server_err_dir.path()).expect_err("HTTP 500 must fail");
        assert_eq!(err.plain, DOWNLOAD_SERVER);
    }
}
