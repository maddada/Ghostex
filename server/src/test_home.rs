//! Every gxserver lib test runs with Ghostex's folders, `HOME`/`USERPROFILE`, and all
//! XDG/AppData/agent folder overrides isolated in a fresh temporary directory.
//!
//! CDXC:Tests 2026-11-09 WHY: about sixty places resolve Ghostex's folders on their own
//! (`get_gxserver_paths(None)`, `GhostexPaths::resolve()`), so a test that reached one read or
//! wrote this Mac's real state: the user's saved Autopilot (answering approvals) wrote every
//! approval row already read and failed the OMP wait and push tests, and test runs left files in
//! the real `gxserver/open-questions` folder. Before any test starts, this now delegates to
//! `ghostex_paths::test_isolation::activate`, which strips all user-folder environment variables
//! (`XDG_*`, `APPDATA`, `LOCALAPPDATA`, `XSWAP_HOME`, `CODEX_HOME`, `CLAUDE_CONFIG_DIR`, etc.),
//! points `HOME` and `USERPROFILE` at a fresh temporary home, points `GHOSTEX_HOME` at a sibling
//! directory inside the same temporary root, registers exit cleanup, and arms the loud path guard.

use std::path::Path;

/// This test process's temporary Ghostex home (`GHOSTEX_HOME`), removed when the process exits.
pub(crate) fn path() -> &'static Path {
    let _ = ghostex_paths::test_isolation::activate("gxserver-lib", true);
    ghostex_paths::test_isolation::ghostex_home_dir().expect("gxserver test GHOSTEX_HOME")
}

extern "C" fn isolate_ghostex_home() {
    let _ = path();
    install_pretend_tailcat();
}

/// What the pretend Easy Connect helper answers to `tailcat version`.
#[cfg(unix)]
pub(crate) const PRETEND_TAILCAT_VERSION: &str = "v0.6.0-pretend";

/// Puts a pretend `tailcat` where Ghostex's own install goes in the temporary home.
///
/// CDXC:Tests 2026-12-24 WHY: with none there, the lookup went on to PATH, `~/go/bin` and Homebrew
/// and ran the real Easy Connect helper of the computer running the tests: reading the status ran
/// `tailcat version` (one run never got past that test), and two pairing tests ran `genkey` and
/// a real `tailcat serve` of this computer's SSH and Ghostex ports. Both lookups try this place
/// before those; only an inherited `GHOSTEX_TAILCAT_BIN` or a test's own recorded helper comes
/// earlier, so the variable is dropped. Not on Windows, where a helper must be a real `.exe`.
/// SEE-ALSO: `tailcat/binary.rs` (`select_host_tailcat_binary`, `resolve_client_tailcat_binary`).
#[cfg(unix)]
fn install_pretend_tailcat() {
    use std::os::unix::fs::PermissionsExt;
    std::env::remove_var("GHOSTEX_TAILCAT_BIN");
    let binary = crate::tailcat::managed_tailcat_binary();
    let script = format!(
        r#"#!/bin/sh
for arg in "$@"; do
  case "$arg" in
    version) echo "{PRETEND_TAILCAT_VERSION}"; exit 0 ;;
    --key=*) key="${{arg#--key=}}" ;;
    genkey) makes_key=1 ;;
    serve) exec sleep 60 ;;
  esac
done
[ -n "$makes_key" ] && [ -n "$key" ] && echo '{{}}' > "$key"
"#
    );
    let installed = std::fs::create_dir_all(binary.parent().unwrap_or(path()))
        .and_then(|()| std::fs::write(&binary, script))
        .and_then(|()| std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)));
    if let Err(error) = installed {
        // A panic can't unwind out of a constructor; without the helper the real one would run.
        eprintln!("could not install the tests' pretend tailcat: {error}");
        std::process::abort();
    }
}

#[cfg(not(unix))]
fn install_pretend_tailcat() {}

/// Run by the loader before main, as a C++ static constructor would be.
#[used]
#[cfg_attr(
    target_vendor = "apple",
    unsafe(link_section = "__DATA,__mod_init_func")
)]
#[cfg_attr(
    any(target_os = "linux", target_os = "android", target_os = "freebsd"),
    unsafe(link_section = ".init_array")
)]
#[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
static ISOLATE_GHOSTEX_HOME: extern "C" fn() = isolate_ghostex_home;
