//! Going back to the version this computer ran before an update, or choosing any of the five
//! released versions before the current one (W1559).
//!
//! CDXC:Release 2026-11-17 DECISION:
//! User, after 11.8.0 and 11.8.1 crashed on every launch for some and nobody could go back: "what
//! i really want is the ability to update but see a message on desktop if update fails so u can
//! revert to older version easily (we keep both versions basically there)", then "we need to work
//! on being able to go back to older version from settings -> updates without crashes (just
//! because something is buggy etc)". Picked on the design page (docs/2026-11-17/release-safety-simple):
//! Q3728 the message shows after 2 crashes in the first day after an update, Q3729 the whole old
//! app is kept, Q3730 an automatic release check keeps the database safe to go back to.
//!
//! How it works: every launch of a release install is recorded in `go-back.json` (state folder):
//! the version, when it first ran here, the version before it, and whether the last launch ended
//! cleanly. An update keeps the running app before it is replaced (keep.rs: Sparkle's
//! will-install on macOS, the finished download on Windows, the AppImage swap on Linux). Two
//! launches of a new version that end without a clean quit in its first day show the message
//! (window.rs) before any window opens; Settings > Updates and What's New offer Downgrade any
//! time (downgrade.rs). Going back (swap.rs) swaps the kept or newly verified older app in after
//! Ghostex quits and starts it; the version gone back from is skipped until a newer one comes.
//! Linux packages (deb, rpm, pacman cache) can't be swapped by Ghostex, so they get the one
//! command that installs the older package after backing up data; tarballs and installs without a
//! local package get the GitHub release page.
//!
//! A release that changes stored data in a way the version before can't read sets
//! `noGoBackBelow` in release-go-back.json to its own version (ai/database-rules.md; the release
//! check tooling/release-gpui/go-back-gate.mjs makes sure it does), and then no Go back is offered
//! to any version below it.
//! SEE-ALSO: backup.rs, downgrade.rs, keep.rs, releases.rs, swap.rs, window.rs,
//! app/window/settings_modal/tabs/updates/go_back.rs.

pub(crate) mod backup;
pub(crate) mod backup_wsl;
pub(crate) mod downgrade;
#[cfg(target_os = "linux")]
pub(crate) mod downgrade_linux;
#[cfg(target_os = "macos")]
pub(crate) mod downgrade_macos;
#[cfg(target_os = "windows")]
pub(crate) mod downgrade_windows;
pub(crate) mod keep;
pub(crate) mod releases;
pub(crate) mod swap;
pub(crate) mod verify_macos;
pub(crate) mod verify_windows;
pub(crate) mod window;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use downgrade::{DowngradeError, LaunchStory};

/// The version this build is.
pub(crate) const THIS_VERSION: &str = env!("GHOSTEX_BUILD_MARKETING_VERSION");

/// Where older versions can always be downloaded.
pub(crate) const RELEASES_URL: &str = "https://github.com/maddada/Ghostex/releases";

/// The message shows only in a new version's first day here.
const FIRST_DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Launches of a new version that ended without a clean quit before the message shows (Q3728).
const CRASHES_BEFORE_MESSAGE: u32 = 2;

const STATE_FILE: &str = "go-back.json";
/// Written by a detached swap script if the swap rolled back after Ghostex quit; consumed once on
/// the next launch to produce `LaunchStory::GoBackFailed`.
const FAILED_FILE: &str = "go-back-failed.json";
/// The kept app and what it is, in the data folder: `previous-version/app` (on macOS
/// `previous-version/<Name>.app`) and `previous-version/kept.json`.
const KEPT_DIR: &str = "previous-version";
const KEPT_FILE: &str = "kept.json";
/// Separate staging directory for downloaded older versions (never overwrites `previous-version/`).
const STAGE_DIR: &str = "downgrade-stage";

/// The release's "can't go back" mark (ai/database-rules.md).
const RELEASE_GO_BACK: &str = include_str!("../../../../release-go-back.json");

/// What `go-back.json` remembers between launches.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct GoBackState {
    /// The version that ran last.
    pub(crate) version: Option<String>,
    /// When that version first ran here.
    pub(crate) since_ms: i64,
    /// The version that ran here before it, when it was older (an update).
    pub(crate) previous_version: Option<String>,
    /// A launch is running; a clean quit clears it, so a launch that finds it set follows one that
    /// crashed.
    pub(crate) running: bool,
    /// Launches of `version` in its first day that ended without a clean quit.
    pub(crate) crashes: u32,
    /// Versions gone back from: not offered again as an update (a newer one is).
    pub(crate) skipped: Vec<String>,
    /// Set while going back, until the version gone back to starts.
    pub(crate) going_back_to: Option<String>,
    /// The version being left when `going_back_to` is set (additive field; older versions ignore).
    #[serde(default)]
    pub(crate) going_back_from: Option<String>,
}

/// Written by a swap script when it restores the original version after a failed swap.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SwapFailedMarker {
    to: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    detail: String,
}

/// The kept app.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeptApp {
    pub(crate) version: String,
    /// macOS only: the build number Sparkle compares (CFBundleVersion), to skip the version gone back from.
    #[serde(default)]
    pub(crate) build: Option<String>,
    pub(crate) kept_at_ms: i64,
}

/// How this computer can go back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GoBackHow {
    /// Swap the kept app in and start it.
    Swap,
    /// Run this command in a terminal (deb, rpm).
    Command(String),
    /// Download it from its GitHub release page.
    Download(String),
}

/// Going back from this version to an older one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GoBackOffer {
    pub(crate) current: String,
    pub(crate) previous: String,
    pub(crate) how: GoBackHow,
}

static STATE_LOCK: Mutex<()> = Mutex::new(());
static LAUNCH_STORY: OnceLock<LaunchStory> = OnceLock::new();

/// What happened at this launch, computed once by `note_launch()` and stable for the whole run.
#[allow(dead_code)] // Wired by What's New and downgrade UI (W1550).
pub(crate) fn launch_story() -> LaunchStory {
    LAUNCH_STORY
        .get()
        .cloned()
        .unwrap_or(LaunchStory::SameVersion)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

pub(crate) fn state_dir() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .clone()
}

fn state_path() -> PathBuf {
    state_dir().join(STATE_FILE)
}

pub(crate) fn failed_marker_path() -> PathBuf {
    state_dir().join(FAILED_FILE)
}

pub(crate) fn clear_failed_marker() {
    let _ = std::fs::remove_file(failed_marker_path());
}

pub(crate) fn kept_dir() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .data_dir
        .join(KEPT_DIR)
}

pub(crate) fn stage_dir() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .data_dir
        .join(STAGE_DIR)
}

pub(crate) fn read_state() -> GoBackState {
    std::fs::read(state_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_state(state: &GoBackState) {
    let path = state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(state) {
        let _ = ghostex_paths::durable_file::write_durably(&path, &bytes);
    }
}

fn update_state(change: impl FnOnce(&mut GoBackState)) -> GoBackState {
    let _guard = STATE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut state = read_state();
    change(&mut state);
    write_state(&state);
    state
}

pub(crate) fn read_kept() -> Option<KeptApp> {
    std::fs::read(kept_dir().join(KEPT_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

pub(crate) fn write_kept(kept: &KeptApp) {
    if let Ok(bytes) = serde_json::to_vec_pretty(kept) {
        let _ = ghostex_paths::durable_file::write_durably(&kept_dir().join(KEPT_FILE), &bytes);
    }
}

/// `11.8.2` as numbers (accepts optional leading `v` or prerelease suffix for legacy state);
/// `None` for anything else.
pub(crate) fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.trim().trim_start_matches('v').split('.');
    let parsed = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.split(['-', '+']).next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(parsed)
}

/// Strict plain stable `MAJOR.MINOR.PATCH` (ASCII digits only, no `v` prefix, no prerelease tag,
/// no whitespace). Used everywhere a version goes into a URL, filename, or shell command.
pub(crate) fn parse_plain_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.');
    let parse_part = |part: &str| -> Option<u64> {
        (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let parsed = (
        parse_part(parts.next()?)?,
        parse_part(parts.next()?)?,
        parse_part(parts.next()?)?,
    );
    parts.next().is_none().then_some(parsed)
}

pub(crate) fn older(a: &str, b: &str) -> bool {
    matches!((parse_version(a), parse_version(b)), (Some(a), Some(b)) if a < b)
}

/// The oldest version this release can go back to, from release-go-back.json.
fn no_go_back_below() -> Option<String> {
    serde_json::from_str::<serde_json::Value>(RELEASE_GO_BACK)
        .ok()?
        .get("noGoBackBelow")?
        .as_str()
        .map(str::to_string)
}

/// Whether this build may offer going back to `previous`.
fn allowed(previous: &str) -> bool {
    no_go_back_below().is_none_or(|floor| !older(previous, &floor))
}

/// Only a release install (Sparkle on macOS, Velopack on Windows, the AppImage or a package on
/// Linux) keeps versions; a development build would see the same version number come and go.
pub(crate) fn release_install() -> bool {
    #[cfg(target_os = "macos")]
    {
        keep::running_app_bundle().is_some_and(|bundle| {
            bundle
                .join("Contents/Frameworks/Sparkle.framework")
                .is_dir()
        })
    }
    #[cfg(target_os = "windows")]
    {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("sq.version").is_file()))
            .unwrap_or(false)
    }
    #[cfg(target_os = "linux")]
    {
        // A Linux `cargo xtask start` installs into the packaged path too (build-linux-rust.sh).
        !cfg!(feature = "local-start")
            && (crate::linux_updater::appimage_install().is_some()
                || crate::linux_updater::is_packaged_install())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        false
    }
}

/// Records this launch, first thing after the single-instance hand-off, caches `LaunchStory` for
/// the run, and says whether the "isn't working" message should show before any window opens.
pub(crate) fn note_launch() -> Option<GoBackOffer> {
    if !release_install() {
        let _ = LAUNCH_STORY.set(LaunchStory::SameVersion);
        return None;
    }
    let now = now_ms();
    let failed = consume_failed_marker(&failed_marker_path());
    let mut story = LaunchStory::SameVersion;
    let state = update_state(|state| {
        story = record_launch(state, THIS_VERSION, now, failed);
    });
    let _ = LAUNCH_STORY.set(story);
    crash_message_due(&state, now)
        .then(|| offer_from(&state))
        .flatten()
}

fn consume_failed_marker(path: &Path) -> Option<(String, DowngradeError)> {
    let bytes = std::fs::read(path).ok()?;
    let _ = std::fs::remove_file(path);
    parse_failed_marker(&bytes)
}

fn parse_failed_marker(bytes: &[u8]) -> Option<(String, DowngradeError)> {
    // PowerShell 5.1's `Set-Content -Encoding UTF8` prepends a UTF-8 BOM; strip it defensively.
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let marker: SwapFailedMarker = serde_json::from_slice(bytes).ok()?;
    if marker.to.trim().is_empty() {
        return None;
    }
    let detail = if marker.detail.trim().is_empty() {
        "Ghostex could not finish switching versions and restored the previous app.".to_string()
    } else {
        marker.detail
    };
    let error = match marker.code.as_str() {
        "permissionDenied" => DowngradeError::PermissionDenied {
            path: PathBuf::from(detail),
        },
        "diskFull" => DowngradeError::DiskFull {
            required_bytes: 0,
            available_bytes: 0,
            path: PathBuf::from(detail),
        },
        _ => DowngradeError::SwapRollback { detail },
    };
    Some((marker.to, error))
}

/// The bookkeeping of one launch of `version` at `now`, returning the `LaunchStory` for this run.
fn record_launch(
    state: &mut GoBackState,
    version: &str,
    now: i64,
    failed_swap: Option<(String, DowngradeError)>,
) -> LaunchStory {
    if let Some((to, error)) = failed_swap {
        // The swap helper rolled back to this version: undo the skip we wrote before quitting so
        // updates are left as they were. Also reconcile `state.version` if another version was
        // installed manually before this launch.
        let aborted_from = state.going_back_from.take();
        state.skipped.retain(|skipped| {
            skipped != version && aborted_from.as_deref() != Some(skipped.as_str())
        });
        state.going_back_to = None;
        if state.version.as_deref() != Some(version) {
            state.version = Some(version.to_string());
            state.since_ms = now;
            state.crashes = 0;
            state.previous_version = None;
            state.skipped.retain(|skipped| older(version, skipped));
        }
        state.running = true;
        return LaunchStory::GoBackFailed { to, error };
    }

    let story = if state.version.is_none() {
        state.version = Some(version.to_string());
        state.since_ms = now;
        state.crashes = 0;
        state.going_back_to = None;
        state.going_back_from = None;
        LaunchStory::FirstRun
    } else if state.version.as_deref() != Some(version) {
        let last = state.version.take();
        let was_going_back_here = state.going_back_to.as_deref() == Some(version);
        let going_back_from = state.going_back_from.take();
        let story = match &last {
            Some(last) if was_going_back_here || older(version, last) => LaunchStory::WentBack {
                from: going_back_from.unwrap_or_else(|| last.clone()),
            },
            Some(last) if older(last, version) => LaunchStory::Updated { from: last.clone() },
            _ => LaunchStory::SameVersion,
        };
        // An update: the version before is what going back returns to. Going back itself, or
        // installing an older copy by hand, leaves nothing to go back to.
        state.previous_version = last.filter(|last| older(last, version) && !was_going_back_here);
        state.version = Some(version.to_string());
        state.since_ms = now;
        state.crashes = 0;
        state.going_back_to = None;
        // A skipped version stays skipped only until a newer one runs.
        state.skipped.retain(|skipped| older(version, skipped));
        story
    } else {
        if state.running && now - state.since_ms < FIRST_DAY_MS {
            state.crashes = state.crashes.saturating_add(1);
        }
        // A normal relaunch of the same version clears any stale going_back_to (for example,
        // a package-command downgrade the user decided not to run).
        if state.going_back_to.is_some() {
            state.skipped.retain(|skipped| skipped != version);
            state.going_back_to = None;
            state.going_back_from = None;
        }
        LaunchStory::SameVersion
    };
    state.running = true;
    story
}

fn crash_message_due(state: &GoBackState, now: i64) -> bool {
    state.crashes >= CRASHES_BEFORE_MESSAGE
        && now - state.since_ms < FIRST_DAY_MS
        && state.previous_version.is_some()
}

/// A clean quit: the next launch doesn't count this one as a crash.
pub(crate) fn note_clean_quit() {
    if release_install() {
        update_state(|state| state.running = false);
    }
}

/// Try again on the message: count crashes from zero again.
pub(crate) fn note_try_again() {
    update_state(|state| state.crashes = 0);
}

/// Going back from this version: skip it as an update and remember where to.
/// Only called at `DowngradeStage::PreparingInstall` (or crash-recovery swap start), never before.
pub(crate) fn note_going_back(target: &str) {
    update_state(|state| {
        if !state.skipped.iter().any(|skipped| skipped == THIS_VERSION) {
            state.skipped.push(THIS_VERSION.to_string());
        }
        state.going_back_to = Some(target.to_string());
        state.going_back_from = Some(THIS_VERSION.to_string());
    });
}

/// Undoes `note_going_back` if launching the swap helper itself fails before Ghostex quits.
pub(crate) fn revert_going_back() {
    update_state(|state| {
        state.skipped.retain(|skipped| skipped != THIS_VERSION);
        state.going_back_to = None;
        state.going_back_from = None;
    });
}

/// Whether an update to `version` is one this computer went back from (Windows and Linux; macOS
/// skips it through Sparkle's own SUSkippedVersion, swap.rs).
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn skipped(version: &str) -> bool {
    read_state()
        .skipped
        .iter()
        .any(|skipped| skipped.trim_start_matches('v') == version.trim_start_matches('v'))
}

/// Going back as Settings > Updates offers it at any time: the version that ran here before this
/// one, when this release may go back to it.
pub(crate) fn offer() -> Option<GoBackOffer> {
    if !release_install() {
        return None;
    }
    offer_from(&read_state())
}

fn offer_from(state: &GoBackState) -> Option<GoBackOffer> {
    if state.version.as_deref() != Some(THIS_VERSION) {
        return None;
    }
    let previous = state.previous_version.clone()?;
    if !allowed(&previous) {
        return None;
    }
    let how = match read_kept() {
        Some(kept) if kept.version == previous && keep::kept_app_path().is_some() => {
            GoBackHow::Swap
        }
        _ => package_command(&previous)
            .map(GoBackHow::Command)
            .unwrap_or_else(|| GoBackHow::Download(release_page(&previous))),
    };
    Some(GoBackOffer {
        current: THIS_VERSION.to_string(),
        previous,
        how,
    })
}

pub(crate) fn release_page(version: &str) -> String {
    format!("{RELEASES_URL}/tag/v{}", version.trim_start_matches('v'))
}

/// The one command that installs `version` over a deb or rpm install.
fn package_command(version: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if !crate::linux_updater::is_packaged_install() {
            return None;
        }
        linux_package_command(version, std::env::consts::ARCH, Path::new("/"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = version;
        None
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn linux_package_command(version: &str, arch: &str, root: &Path) -> Option<String> {
    parse_plain_version(version)?;
    let download = format!("{RELEASES_URL}/download/v{version}");
    let restart = "/opt/ghostex/gxserver/bin/ghostex app-update restart";
    if root.join("var/lib/dpkg/info/ghostex.list").is_file() {
        let arch = match arch {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            _ => return None,
        };
        let file = format!("ghostex_{version}_{arch}.deb");
        return Some(format!(
            "cd \"$(mktemp -d)\" && curl -fLO {download}/{file} && sudo apt install --allow-downgrades -y ./{file} && {restart}"
        ));
    }
    if !matches!(arch, "x86_64" | "aarch64") {
        return None;
    }
    let file = format!("ghostex-{version}-1.{arch}.rpm");
    if root.join("usr/bin/dnf").exists() {
        return Some(format!(
            "cd \"$(mktemp -d)\" && curl -fLO {download}/{file} && sudo dnf downgrade -y ./{file} && {restart}"
        ));
    }
    if root.join("usr/bin/zypper").exists() {
        return Some(format!(
            "cd \"$(mktemp -d)\" && curl -fLO {download}/{file} && sudo zypper --non-interactive install --oldpackage --allow-unsigned-rpm ./{file} && {restart}"
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_story_tracks_first_run_update_went_back_same_and_failed_rollback() {
        let mut state = GoBackState::default();
        assert_eq!(
            record_launch(&mut state, "15.0.2", 1_000, None),
            LaunchStory::FirstRun
        );
        assert_eq!(state.version.as_deref(), Some("15.0.2"));
        assert_eq!(state.previous_version, None);

        // Relaunch same version cleanly.
        state.running = false;
        assert_eq!(
            record_launch(&mut state, "15.0.2", 2_000, None),
            LaunchStory::SameVersion
        );

        // Update 15.0.2 -> 15.1.0.
        state.running = false;
        assert_eq!(
            record_launch(&mut state, "15.1.0", 3_000, None),
            LaunchStory::Updated {
                from: "15.0.2".to_string()
            }
        );
        assert_eq!(state.previous_version.as_deref(), Some("15.0.2"));

        // Failed swap back to 14.3.0 puts 15.1.0 back and un-skips 15.1.0.
        state.skipped.push("15.1.0".to_string());
        state.going_back_to = Some("14.3.0".to_string());
        state.going_back_from = Some("15.1.0".to_string());
        let failed = Some((
            "14.3.0".to_string(),
            DowngradeError::SwapRollback {
                detail: "mv failed".to_string(),
            },
        ));
        assert_eq!(
            record_launch(&mut state, "15.1.0", 4_000, failed),
            LaunchStory::GoBackFailed {
                to: "14.3.0".to_string(),
                error: DowngradeError::SwapRollback {
                    detail: "mv failed".to_string(),
                },
            }
        );
        assert!(state.skipped.is_empty());
        assert_eq!(state.going_back_to, None);

        // Successful downgrade 15.1.0 -> 14.3.0 keeps 15.1.0 skipped!
        state.skipped.push("15.1.0".to_string());
        state.going_back_to = Some("14.3.0".to_string());
        state.going_back_from = Some("15.1.0".to_string());
        assert_eq!(
            record_launch(&mut state, "14.3.0", 5_000, None),
            LaunchStory::WentBack {
                from: "15.1.0".to_string()
            }
        );
        assert_eq!(state.skipped, vec!["15.1.0".to_string()]);
        assert_eq!(state.previous_version, None);

        // Updating forward to 15.1.1 clears 15.1.0 from skipped.
        assert_eq!(
            record_launch(&mut state, "15.1.1", 6_000, None),
            LaunchStory::Updated {
                from: "14.3.0".to_string()
            }
        );
        assert!(state.skipped.is_empty());
    }

    #[test]
    fn parse_plain_version_rejects_prefixes_suffixes_and_garbage() {
        assert_eq!(parse_plain_version("15.0.2"), Some((15, 0, 2)));
        assert_eq!(parse_plain_version("v15.0.2"), None);
        assert_eq!(parse_plain_version("15.0.2-beta.1"), None);
        assert_eq!(parse_plain_version("15.0.2 "), None);
        assert_eq!(parse_plain_version("../15.0.2"), None);
        assert_eq!(parse_plain_version("15.0"), None);
    }

    #[test]
    fn failed_marker_parses_with_utf8_bom_and_reconciles_manual_version_change() {
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(br#"{"to":"14.3.0","code":"swapRollback","detail":"locked"}"#);
        let (to, err) = parse_failed_marker(&with_bom).expect("BOM-prefixed marker must parse");
        assert_eq!(to, "14.3.0");
        assert_eq!(
            err,
            DowngradeError::SwapRollback {
                detail: "locked".to_string()
            }
        );

        let mut state = GoBackState {
            version: Some("15.1.0".to_string()),
            since_ms: 1_000,
            previous_version: Some("15.0.2".to_string()),
            running: true,
            crashes: 1,
            skipped: vec!["15.1.0".to_string()],
            going_back_to: Some("14.3.0".to_string()),
            going_back_from: Some("15.1.0".to_string()),
        };
        let story = record_launch(&mut state, "15.1.1", 5_000, Some((to, err)));
        assert!(matches!(story, LaunchStory::GoBackFailed { .. }));
        assert_eq!(state.version.as_deref(), Some("15.1.1"));
        assert_eq!(state.since_ms, 5_000);
        assert_eq!(state.crashes, 0);
        assert_eq!(state.previous_version, None);
        assert!(state.skipped.is_empty());
    }
}
