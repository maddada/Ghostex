//! Process-wide test isolation and loud path guard for Ghostex Rust tests.
//!
//! CDXC:Build 2026-12-29 WHY:
//! `server/src/accounts/restore.rs` (`the_newest_login_is_never_missed`) passed a temporary home
//! to `claude_resets::swap_root`, which read the host terminal's `XDG_DATA_HOME` and overwrote
//! the user's real `~/.local/share/claude-swap`. `server/src/test_home.rs` previously only moved
//! `GHOSTEX_HOME` for `gxserver-core` lib tests, leaving `HOME`, `XDG_*`, `APPDATA`,
//! `LOCALAPPDATA`, and agent-specific folder variables pointing at real folders across all crates.
//! Every test binary now activates this module before `main()` (via [`crate::isolate_test_process!`]),
//! drops every user-folder environment variable, redirects `HOME`/`USERPROFILE` into a fresh
//! temporary directory cleaned up on exit, and panics loudly if any guarded lookup resolves an
//! environment variable to a path outside the temporary folder.
//! SEE-ALSO: `.cargo/config.toml`, `tooling/run-clean-test-env.sh`, `tooling/test-env-guard.mjs`, `packages/paths/src/home_env.rs`.

use std::{
    env, fs,
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};

/// Environment variables that point at user-owned folders (platform XDG/AppData, Ghostex
/// profiles, agent configs, and tool data homes) and must never leak into unit/integration tests.
pub const ISOLATED_FOLDER_ENV_VARS: &[&str] = &[
    // Platform XDG and Windows profile folders
    "XDG_DATA_HOME",
    "XDG_CONFIG_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "APPDATA",
    "LOCALAPPDATA",
    // Ghostex profile and cache overrides
    "GHOSTEX_HOME",
    "ghostex_SETTINGS_PATH",
    "GHOSTEX_GPUI_CEF_CACHE_DIR",
    "GHOSTEX_COMPONENT_STORE_DIR",
    "GHOSTEX_ON_DEMAND_CACHE_DIR",
    "GHOSTEX_AGENT_HOOK_STATE_DIR",
    "GHOSTEX_LIVE_PAGES_DIR",
    "GHOSTEX_TAILCAT_BIN",
    // Agent and account-swap config/data folders
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_SECURESTORAGE_CONFIG_DIR",
    "CLAUDE_JOB_DIR",
    "XSWAP_HOME",
    "T3CODE_HOME",
    "HERMES_HOME",
    "GROK_HOME",
    "COPILOT_HOME",
    "CURSOR_CONFIG_DIR",
    "OPENCODE_CONFIG_DIR",
    "KIRO_HOME",
    "CODEBUDDY_CONFIG_DIR",
    "QODER_CONFIG_DIR",
    "PI_CONFIG_DIR",
    "PI_CODING_AGENT_DIR",
    "VIBE_HOME",
    "AUTOHAND_HOME",
    "SARVAM_HOME",
    "FREEBUFF_CONFIG_DIR",
    "DSH_HOME",
    "AMP_DATA_DIR",
    "AMP_CONFIG_DIR",
    "GOOSE_CONFIG_DIR",
    "MUX_ROOT",
    "HEX_APPLICATION_SUPPORT_DIR",
    "GOOGLE_WORKSPACE_CLI_CONFIG_DIR",
    // Shell, daemon, and toolchain data folders
    "ZMX_DIR",
    "ZMX_ROOT",
    "ZDOTDIR",
    "MISE_DATA_DIR",
    "ASDF_DATA_DIR",
    "ASDF_DIR",
    "UV_TOOL_DIR",
    "VOXL_TLS_DIR",
];

struct IsolationState {
    root: PathBuf,
    home: PathBuf,
    ghostex_home: Option<PathBuf>,
    temp_dir: PathBuf,
    temp_dir_canonical: PathBuf,
    root_canonical: PathBuf,
}

static STATE: OnceLock<IsolationState> = OnceLock::new();

/// Isolates this test process before `main()` runs (single-threaded): removes all user-folder
/// environment variables in [`ISOLATED_FOLDER_ENV_VARS`], points `HOME` and `USERPROFILE` at a
/// fresh temporary folder removed at process exit, optionally points `GHOSTEX_HOME` at a
/// subdirectory inside that temporary folder, and arms the loud path guard.
///
/// Idempotent: calling more than once returns the already-created root directory.
pub fn activate(tag: &str, set_ghostex_home: bool) -> &'static Path {
    let state = STATE.get_or_init(|| {
        let temp_dir = env::temp_dir();
        let safe_tag: String = tag
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        let root = temp_dir.join(format!("ghostex-tests-{safe_tag}-{}", std::process::id()));
        let home = root.join("home");
        let ghostex_home = set_ghostex_home.then(|| root.join("ghostex"));

        if let Err(error) = fs::create_dir_all(&home) {
            eprintln!(
                "ghostex test isolation could not create {}: {error}",
                home.display()
            );
            std::process::abort();
        }
        if let Some(dir) = &ghostex_home {
            if let Err(error) = fs::create_dir_all(dir) {
                eprintln!(
                    "ghostex test isolation could not create {}: {error}",
                    dir.display()
                );
                std::process::abort();
            }
        }

        // Preserve direct runtime binary paths ahead of mise shims before clearing
        // MISE_DATA_DIR/XDG_DATA_HOME/HOME so tests that spawn `bun` or `node` do not trigger
        // mise trying to re-install tools into the empty temporary HOME.
        prepend_real_mise_install_bins_to_path();

        // Runs before main() while the process is single-threaded.
        for variable in ISOLATED_FOLDER_ENV_VARS {
            env::remove_var(variable);
        }
        env::set_var("HOME", &home);
        env::set_var("USERPROFILE", &home);
        if let Some(dir) = &ghostex_home {
            env::set_var("GHOSTEX_HOME", dir);
        }

        register_cleanup();

        let temp_dir_canonical = resolve_for_prefix_check(&temp_dir);
        let root_canonical = resolve_for_prefix_check(&root);
        IsolationState {
            root,
            home,
            ghostex_home,
            temp_dir,
            temp_dir_canonical,
            root_canonical,
        }
    });
    &state.root
}

/// True once [`activate`] has armed test-process isolation in this process.
pub fn is_active() -> bool {
    STATE.get().is_some()
}

/// This test process's isolated temporary root directory, if active.
pub fn root_dir() -> Option<&'static Path> {
    STATE.get().map(|state| state.root.as_path())
}

/// This test process's isolated temporary `HOME` directory, if active.
pub fn home_dir() -> Option<&'static Path> {
    STATE.get().map(|state| state.home.as_path())
}

/// This test process's isolated temporary `GHOSTEX_HOME` directory, when requested.
pub fn ghostex_home_dir() -> Option<&'static Path> {
    STATE.get().and_then(|state| state.ghostex_home.as_deref())
}

/// True when `path` lies inside this test process's temporary folder or the OS temp directory.
pub fn is_path_in_temp(path: &Path) -> bool {
    let normalized = normalize_lexical(path);
    let resolved = resolve_for_prefix_check(path);
    if let Some(state) = STATE.get() {
        if starts_with_any(
            &normalized,
            &resolved,
            &[
                &state.root,
                &state.root_canonical,
                &state.temp_dir,
                &state.temp_dir_canonical,
            ],
        ) {
            return true;
        }
    }
    let current_temp = env::temp_dir();
    let current_temp_canonical = resolve_for_prefix_check(&current_temp);
    starts_with_any(
        &normalized,
        &resolved,
        &[&current_temp, &current_temp_canonical],
    )
}

/// Panics loudly in an isolated test process if `resolved` (obtained from environment variable
/// `variable`) lies outside the temporary folder.
pub fn assert_env_path_isolated(variable: &str, resolved: &Path) {
    if !is_active() {
        return;
    }
    if !is_path_in_temp(resolved) {
        let temp_root = root_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| env::temp_dir().display().to_string());
        panic!(
            "test isolation violation: environment variable {variable} resolved to {}, \
             which lies outside the test temporary folder ({temp_root})",
            resolved.display()
        );
    }
}

/// Panics loudly in an isolated test process if `user_home_dir()` resolved outside the temporary
/// folder.
pub fn assert_resolved_home_isolated(resolved: &Path) {
    if !is_active() {
        return;
    }
    if !is_path_in_temp(resolved) {
        let temp_root = root_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| env::temp_dir().display().to_string());
        panic!(
            "test isolation violation: user_home_dir() resolved to {}, \
             which lies outside the test temporary folder ({temp_root})",
            resolved.display()
        );
    }
}

fn starts_with_any(normalized: &Path, resolved: &Path, prefixes: &[&Path]) -> bool {
    prefixes.iter().any(|prefix| {
        let prefix_norm = normalize_lexical(prefix);
        normalized.starts_with(&prefix_norm) || resolved.starts_with(&prefix_norm)
    })
}

/// Resolves symlinks on the longest existing ancestor of `path`, preserving any trailing
/// non-existent components and folding `.` / `..` lexically.
pub(crate) fn resolve_for_prefix_check(path: &Path) -> PathBuf {
    let lex = normalize_lexical(path);
    if let Ok(canon) = fs::canonicalize(&lex) {
        return canon;
    }
    let mut missing = Vec::new();
    let mut cursor = lex.as_path();
    while let Some(parent) = cursor.parent() {
        if let Some(name) = cursor.file_name() {
            missing.push(name.to_os_string());
        }
        if let Ok(canon) = fs::canonicalize(parent) {
            let mut out = canon;
            for part in missing.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        cursor = parent;
    }
    lex
}

/// Purely lexical normalization so `..` segments cannot escape a prefix check.
pub(crate) fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// If `PATH` contains a `mise/shims` directory, moves any real `mise/installs/.../bin` directories
/// (already on `PATH`, or `bun`/`node` under the current mise data directory) ahead of
/// `mise/shims`. Must be called before `HOME`, `XDG_DATA_HOME`, and `MISE_DATA_DIR` are modified.
fn prepend_real_mise_install_bins_to_path() {
    let Some(raw_path) = env::var_os("PATH") else {
        return;
    };
    let entries: Vec<PathBuf> = env::split_paths(&raw_path).collect();
    let is_mise_shims = |dir: &Path| {
        dir.file_name().is_some_and(|n| n == "shims")
            && dir
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "mise")
    };
    if !entries.iter().any(|dir| is_mise_shims(dir)) {
        return;
    }

    let mut promoted: Vec<PathBuf> = Vec::new();
    let mut push_unique = |dir: PathBuf| {
        if dir.is_dir() && !promoted.contains(&dir) {
            promoted.push(dir);
        }
    };

    // Promote any mise/installs/<tool>/<ver>/bin entries already present on PATH.
    for dir in &entries {
        let s = dir.to_string_lossy();
        if s.contains("/mise/installs/") || s.contains("\\mise\\installs\\") {
            push_unique(dir.clone());
        }
    }

    // Also resolve installed bun/node binaries from the active mise data directory.
    let mise_data = env::var_os("MISE_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("XDG_DATA_HOME")
                .filter(|v| !v.is_empty())
                .map(|v| PathBuf::from(v).join("mise"))
        })
        .or_else(|| {
            env::var_os("HOME")
                .or_else(|| env::var_os("USERPROFILE"))
                .filter(|v| !v.is_empty())
                .map(|v| PathBuf::from(v).join(".local").join("share").join("mise"))
        });
    if let Some(data_dir) = mise_data {
        for tool in ["bun", "node"] {
            let tool_dir = data_dir.join("installs").join(tool);
            let latest = tool_dir.join("latest").join("bin");
            if latest.is_dir() {
                push_unique(latest);
                continue;
            }
            if let Ok(read) = fs::read_dir(&tool_dir) {
                let mut bins: Vec<PathBuf> = read
                    .flatten()
                    .map(|entry| entry.path().join("bin"))
                    .filter(|dir| dir.is_dir())
                    .collect();
                bins.sort();
                if let Some(newest) = bins.pop() {
                    push_unique(newest);
                }
            }
        }
    }

    if promoted.is_empty() {
        return;
    }
    let mut new_entries = promoted;
    for dir in entries {
        if !new_entries.contains(&dir) {
            new_entries.push(dir);
        }
    }
    if let Ok(joined) = env::join_paths(new_entries) {
        env::set_var("PATH", joined);
    }
}

extern "C" fn cleanup_root() {
    if let Some(state) = STATE.get() {
        let _ = fs::remove_dir_all(&state.root);
    }
}

#[cfg(unix)]
fn register_cleanup() {
    // SAFETY: `cleanup_root` is an `extern "C" fn()` taking no arguments, as `atexit` requires.
    unsafe {
        libc::atexit(cleanup_root);
    }
}

#[cfg(windows)]
fn register_cleanup() {
    extern "C" {
        fn atexit(cb: extern "C" fn()) -> std::ffi::c_int;
    }
    // SAFETY: `cleanup_root` is an `extern "C" fn()` taking no arguments, as CRT `atexit` requires.
    unsafe {
        atexit(cleanup_root);
    }
}

#[cfg(not(any(unix, windows)))]
fn register_cleanup() {}

/// Installs a pre-`main` static constructor that calls [`test_isolation::activate`] for this test
/// binary, scrubbing user-folder environment variables and isolating `HOME`/`USERPROFILE` to a
/// fresh temporary folder removed on exit.
#[macro_export]
macro_rules! isolate_test_process {
    ($tag:expr) => {
        $crate::isolate_test_process!($tag, ghostex_home = false);
    };
    ($tag:expr, ghostex_home = $set_ghostex_home:expr) => {
        #[cfg(not(target_family = "wasm"))]
        mod __ghostex_test_isolation {
            extern "C" fn isolate() {
                let _ = $crate::test_isolation::activate($tag, $set_ghostex_home);
            }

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
            static ISOLATE: extern "C" fn() = isolate;
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_process_is_isolated_inside_temp() {
        assert!(is_active());
        let home = home_dir().expect("isolated home");
        assert!(home.is_dir());
        assert!(is_path_in_temp(home));
        assert_eq!(crate::user_home_dir(), home);
        for var in [
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XSWAP_HOME",
            "HERMES_HOME",
        ] {
            assert!(
                env::var_os(var).is_none(),
                "{var} should be dropped during test startup"
            );
        }
    }

    #[test]
    #[should_panic(expected = "test isolation violation")]
    fn guard_panics_loudly_on_path_outside_temp() {
        assert_env_path_isolated("XDG_DATA_HOME", Path::new("/etc/ghostex-real-folder"));
    }

    #[test]
    #[should_panic(expected = "test isolation violation")]
    fn guard_catches_parent_traversal_out_of_temp() {
        let escaped = env::temp_dir().join("..").join("..").join("real-home");
        assert_env_path_isolated("XDG_DATA_HOME", &escaped);
    }

    #[test]
    fn guard_allows_paths_inside_temp() {
        let inside = env::temp_dir().join("ghostex-test-ok/sub");
        assert_env_path_isolated("XDG_DATA_HOME", &inside);
    }
}
