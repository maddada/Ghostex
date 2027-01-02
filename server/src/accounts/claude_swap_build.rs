//! Where Claude Swap comes from: Ghostex's own build of it while upstream lacks required fixes, else PyPI.

use std::path::PathBuf;

use crate::managed_tools::{self, Log};

/// CDXC:AgentProviders 2026-12-18 DECISION:
/// User (Q1680, Q1681): "Our build on top of 1.0.0" for Windows, and for macOS and Linux "use the one we are doing for windows above also for mac/linux for now"; "please send those 2 fixes to cswap saying why we need them and issues we found without them. i dont want to fork cswap." Upstream claude-swap 1.0.0 shares history on Windows itself (realiti4/claude-swap#559), which ends the Windows-only build of 2026-10-16 (#429 and #430 are dropped: Ghostex trusts session folders itself, agent_folder_trust/stores.rs). On every OS Ghostex installs, updates and reinstalls this wheel: upstream 1.0.0 plus realiti4/claude-swap#448 (no suspended git.exe left by the auth-status probe on Windows, about 11 in 20 runs), realiti4/claude-swap#563 (`cswap run N` uses the slot's profile when the default login names N but holds no usable token; since 0.30.0 a preset CLAUDE_CONFIG_DIR no longer gets past cswap's default-login shortcut, so default_login.rs's route stopped working and every new session on that account hit "Login expired") and, since 1.0.0.post2 (user, Q1863 on #1772: "Publish + upstream PR"), realiti4/claude-swap#711 (the same shortcut steps aside when the default login has expired and the slot holds a newer one: signing in again while a running claude holds the default profile updates only the slot, so new threads kept failing with "OAuth session expired" until that claude exited, on Windows until a restart). Built from the `ghostex` branch of maddada/claude-swap (`.dependencies/claude-swap`) and published on that fork's GitHub releases. TEMPORARY: once an upstream release carries these PRs, set `GHOSTEX_BUILD` to false (Ghostex then installs PyPI's claude-swap everywhere and moves this build's installs to it), then remove the constants below, the submodule and its .gitmodules entry.
/// CDXC:AgentProviders 2027-01-02 DECISION:
/// User (Q4285) "Put the newer version into Claude Swap 1.9, then close this one". The user superseded the December 28 ten-day wait for this update. Publication still needs separate approval.
/// Build `ghostex-1.9.0` from upstream 1.9.0 without the optional `[pin]` extra. It already includes #563 and #802. Keep realiti4/claude-swap #448 (Windows probe cleanup) and #711 (newer saved login), then #762 (unreadable recovery copy), #733 (failed save after refresh), #773 (save a newer profile login), #838 (preserve a running profile) and #865 (release the account lock during probes and sharing so switches and additions can proceed).
/// Drop each patch when the selected upstream release includes it. Retire the Ghostex build when upstream covers them all.
/// WHY: `uv tool install` ignores a `#sha256=` fragment on a wheel URL (a wrong hash installed fine on 2026-10-16), so Ghostex downloads the wheel itself, checks it against `SHA256` and installs the checked file.
const GHOSTEX_BUILD: bool = true;
const VERSION: &str = "1.9.0.post1+ghostex";
/// Oldest upstream `claude-swap` release whose `cswap-pin` install the hourly check leaves alone
/// (`helper_tools.rs`). Raise this when Ghostex starts to need a newer `claude-swap` release.
const MIN_PIN_KEEP_VERSION: (u64, u64, u64) = (1, 9, 0);
const WHEEL: &str = "claude_swap-1.9.0.post1+ghostex-py3-none-any.whl";
const URL: &str = "https://github.com/maddada/claude-swap/releases/download/v1.9.0.post1%2Bghostex/claude_swap-1.9.0.post1%2Bghostex-py3-none-any.whl";
const SHA256: &str = "34c4b4442ffc20ea730548c7e05c57bec2945528a605dc03613a091158293b88";

/// The version Ghostex keeps installed, or `None` when it follows PyPI's latest release.
pub(crate) fn pinned() -> Option<&'static str> {
    GHOSTEX_BUILD.then_some(VERSION)
}

/// What `uv tool install` / `pipx install` installs, for the Accounts page's copyable command.
pub(crate) fn install_command() -> String {
    match pinned() {
        Some(_) => format!("uv tool install --force {URL}"),
        None => "uv tool install claude-swap".to_string(),
    }
}

/// The argument that installs the wanted Claude Swap: the checked wheel (downloaded first when
/// missing or changed), or PyPI's `claude-swap`.
pub(crate) fn install_spec(log: &Log) -> Result<String, String> {
    if pinned().is_none() {
        return Ok("claude-swap".to_string());
    }
    Ok(wheel(log)?.to_string_lossy().into_owned())
}

/// `uv` arguments that install `spec` over whatever Claude Swap is installed. Following PyPI,
/// `--upgrade` takes its latest release even over a tool uv first installed from this wheel.
pub(crate) fn uv_install_args(spec: &str) -> Vec<&str> {
    let mut args = vec!["tool", "install", "--force"];
    if pinned().is_none() {
        args.push("--upgrade");
    }
    args.push(spec);
    args
}

/// Whether Settings offers an update for the installed `version`: any version but the pinned
/// build (they differ only in their `.postN+ghostex` part), else an older one than PyPI's or one
/// of Ghostex's builds.
pub(crate) fn outdated(installed: &str, latest: &str) -> bool {
    match pinned() {
        Some(version) => installed != version,
        None => installed.contains("+ghostex") || managed_tools::tools::newer(latest, installed),
    }
}

/// Whether Ghostex replaces the installed `version` on its own (the hourly check in
/// claude_swap_switch.rs): any version but the pinned build, or, following PyPI, one of Ghostex's
/// builds. A PyPI install that is merely behind waits for the user's Update, as before.
pub(crate) fn must_replace(installed: &str) -> bool {
    match pinned() {
        Some(version) => installed != version,
        None => installed.contains("+ghostex"),
    }
}

/// Whether `installed` is a parseable version at least [`MIN_PIN_KEEP_VERSION`] (comparing numeric
/// version parts, so `1.10.0 > 1.9.0`, `1.9.0.post1+ghostex` counts as `1.9.0`, and pre-releases
/// such as `1.9.0rc1` or unparseable strings return `false`).
pub(crate) fn meets_pin_keep_floor(installed: &str) -> bool {
    let Some((release, prerelease)) = parse_release(installed) else {
        return false;
    };
    release > MIN_PIN_KEEP_VERSION || (release == MIN_PIN_KEEP_VERSION && !prerelease)
}

/// Parses a PEP 440 / dotted release version into `((major, minor, patch), is_prerelease)`.
fn parse_release(version: &str) -> Option<((u64, u64, u64), bool)> {
    let trimmed = version.trim();
    let base = trimmed
        .strip_prefix(['v', 'V'])
        .unwrap_or(trimmed)
        .split('+')
        .next()?;
    if base.is_empty() {
        return None;
    }
    let mut nums = Vec::with_capacity(3);
    let mut prerelease = false;
    for part in base.split('.') {
        if let Ok(n) = part.parse::<u64>() {
            nums.push(n);
            continue;
        }
        let digit_len = part.bytes().take_while(u8::is_ascii_digit).count();
        if digit_len > 0 {
            if let Ok(n) = part[..digit_len].parse::<u64>() {
                nums.push(n);
            }
            let suffix = part[digit_len..].to_ascii_lowercase();
            prerelease = !suffix.starts_with("post") && !suffix.starts_with("-post");
        } else {
            let lower = part.to_ascii_lowercase();
            prerelease = !lower.starts_with("post");
        }
        break;
    }
    if nums.len() < 2 {
        return None;
    }
    let release = (nums[0], nums[1], nums.get(2).copied().unwrap_or(0));
    Some((release, prerelease))
}

fn wheel(log: &Log) -> Result<PathBuf, String> {
    let dir = managed_tools::paths::tools_root().join("claude-swap");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    let path = dir.join(WHEEL);
    if managed_tools::download::sha256_file(&path).is_ok_and(|hash| hash == SHA256) {
        return Ok(path);
    }
    let partial = dir.join(format!("{WHEEL}.part"));
    managed_tools::download::download(URL, &partial, "Ghostex's build of Claude Swap", log)?;
    managed_tools::download::verify(&partial, SHA256, "Claude Swap", log)?;
    std::fs::rename(&partial, &path)
        .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pinned_build_replaces_every_other_version() {
        assert_eq!(pinned(), Some("1.9.0.post1+ghostex"));
        // PyPI's release, Ghostex's earlier builds and a newer upstream all move to it.
        assert!(outdated("1.9.0", "1.9.0"));
        assert!(outdated("1.0.0.post2+ghostex", "1.9.0"));
        assert!(outdated("1.9.1", "1.9.1"));
        assert!(outdated("1.8.0.post1+ghostex", "1.9.0"));
        assert!(!outdated("1.9.0.post1+ghostex", "1.9.0"));
        // An existing install of the 1.0.0 build, or PyPI's 1.9.0 on macOS and Linux,
        // is moved by the hourly check without a click.
        assert!(must_replace("1.0.0.post2+ghostex"));
        assert!(must_replace("1.9.0"));
        assert!(must_replace("1.8.0.post1+ghostex"));
        assert!(!must_replace("1.9.0.post1+ghostex"));
        assert_eq!(
            uv_install_args("w.whl"),
            ["tool", "install", "--force", "w.whl"]
        );
    }

    #[test]
    fn the_wheel_constants_name_one_release() {
        assert!(WHEEL.contains(VERSION));
        assert!(URL.ends_with(&WHEEL.replace('+', "%2B")));
        assert!(URL.contains(&format!("/v{}/", VERSION.replace('+', "%2B"))));
        assert_eq!(SHA256.len(), 64);
        assert!(install_command().ends_with(URL));
    }

    #[test]
    fn pin_keep_floor_compares_versions_numerically() {
        assert!(!meets_pin_keep_floor("1.0.0.post2+ghostex"));
        assert!(!meets_pin_keep_floor("1.8.0"));
        assert!(!meets_pin_keep_floor("1.8.9"));
        assert!(!meets_pin_keep_floor("1.9.0rc1"));
        assert!(!meets_pin_keep_floor("1.9.0.dev1"));
        assert!(!meets_pin_keep_floor(""));
        assert!(!meets_pin_keep_floor("unknown"));
        assert!(meets_pin_keep_floor("1.9.0"));
        assert!(meets_pin_keep_floor("1.9.0.post1+ghostex"));
        assert!(meets_pin_keep_floor("1.9.1"));
        assert!(meets_pin_keep_floor("1.10.0"));
        assert!(meets_pin_keep_floor("2.0.0"));
    }
}
