//! Strips user-folder and live-server environment variables and redirects `HOME`/`USERPROFILE` to
//! a freshly created unique temporary folder for every test command `cargo xtask` launches
//! (`test`, `web-test`), as well as for `xtask`'s own unit tests.
//!
//! CDXC:Build 2026-12-29 WHY:
//! Second lock beside in-process path isolation (`packages/paths/src/test_isolation.rs`) so test
//! runners never pass host XDG/AppData/Ghostex/live-server/agent folder variables down to test
//! suites.
//! SEE-ALSO: `.cargo/config.toml`, `packages/paths/src/test_isolation.rs`, `tooling/run-clean-test-env.sh`, `tooling/test-env-guard.test.mjs`.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::util::Res;

/// Keep in sync with `packages/paths/src/test_isolation.rs::ISOLATED_FOLDER_ENV_VARS`.
const ISOLATED_FOLDER_ENV_VARS: &[&str] = &[
    "XDG_DATA_HOME",
    "XDG_CONFIG_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "APPDATA",
    "LOCALAPPDATA",
    "GHOSTEX_HOME",
    "ghostex_SETTINGS_PATH",
    "GHOSTEX_GPUI_CEF_CACHE_DIR",
    "GHOSTEX_COMPONENT_STORE_DIR",
    "GHOSTEX_ON_DEMAND_CACHE_DIR",
    "GHOSTEX_AGENT_HOOK_STATE_DIR",
    "GHOSTEX_LIVE_PAGES_DIR",
    "GHOSTEX_TAILCAT_BIN",
    "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE",
    "GHOSTEX_GXSERVER_BASE_URL",
    "GHOSTEX_GXSERVER_DEV_PORT",
    "GHOSTEX_SESSION_TOKEN",
    "GHOSTEX_SESSION_TOKEN_FILE",
    "GHOSTEX_GLOBAL_SESSION_REF",
    "GHOSTEX_SESSION_ID",
    "GHOSTEX_NATIVE_SESSION_ID",
    "GHOSTEX_SESSION_STATE_FILE",
    "GHOSTEX_PROMPT_HANDSHAKE_DIR",
    "GHOSTEX_QUICK_COMPACT_DIR",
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
    "ZMX_DIR",
    "ZMX_ROOT",
    "ZDOTDIR",
    "MISE_DATA_DIR",
    "ASDF_DATA_DIR",
    "ASDF_DIR",
    "UV_TOOL_DIR",
    "VOXL_TLS_DIR",
];

/// Keeps the temporary home alive while the spawned test command runs and deletes it on drop.
pub struct IsolatedTestHome {
    dir: PathBuf,
}

impl Drop for IsolatedTestHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn create_unique_temp_dir(prefix: &str) -> io::Result<PathBuf> {
    let temp_dir = env::temp_dir();
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let marker = 0_u8;
    let addr = (&marker as *const u8) as usize as u64;
    let mut seed =
        nanos ^ addr.rotate_left(17) ^ u64::from(pid).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for attempt in 0..64_u32 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let short_hex = (seed ^ u64::from(attempt)) & 0xffff_ffff_ffff;
        let candidate = temp_dir.join(format!("{prefix}-{short_hex:012x}"));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "exhausted unique test temp directory candidates",
    ))
}

/// Drops all user-folder and live-server variables from `command`, preserves existing toolchain
/// caches (`CARGO_HOME`, `RUSTUP_HOME`, `BUN_INSTALL`) if unset, and points `HOME` and
/// `USERPROFILE` at a fresh unique temporary directory owned by the returned guard.
pub fn isolate_command(command: &mut Command) -> Res<IsolatedTestHome> {
    let dir = create_unique_temp_dir("gxt-x")?;

    if let Some(orig_home) = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
    {
        for (var, sub) in [
            ("CARGO_HOME", ".cargo"),
            ("RUSTUP_HOME", ".rustup"),
            ("BUN_INSTALL", ".bun"),
        ] {
            if env::var_os(var).is_none() {
                let candidate = orig_home.join(sub);
                if candidate.is_dir() {
                    command.env(var, candidate);
                }
            }
        }
    }

    for variable in ISOLATED_FOLDER_ENV_VARS {
        command.env_remove(variable);
    }
    if let Some(path) = path_with_promoted_mise_installs() {
        command.env("PATH", path);
    }
    command.env("HOME", &dir);
    command.env("USERPROFILE", &dir);

    Ok(IsolatedTestHome { dir })
}

fn path_with_promoted_mise_installs() -> Option<std::ffi::OsString> {
    let raw_path = env::var_os("PATH")?;
    let entries: Vec<PathBuf> = env::split_paths(&raw_path).collect();
    let has_mise_shims = entries.iter().any(|dir| {
        dir.file_name().is_some_and(|n| n == "shims")
            && dir
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "mise")
    });
    if !has_mise_shims {
        return None;
    }
    let mut promoted: Vec<PathBuf> = Vec::new();
    let push_unique = |promoted: &mut Vec<PathBuf>, dir: PathBuf| {
        if dir.is_dir() && !promoted.contains(&dir) {
            promoted.push(dir);
        }
    };
    for dir in &entries {
        let s = dir.to_string_lossy();
        if s.contains("/mise/installs/") || s.contains("\\mise\\installs\\") {
            push_unique(&mut promoted, dir.clone());
        }
    }
    let has_tool = |promoted: &[PathBuf], tool: &str| {
        let unix = format!("/mise/installs/{tool}/");
        let win = format!("\\mise\\installs\\{tool}\\");
        promoted.iter().any(|dir| {
            let s = dir.to_string_lossy();
            s.contains(&unix) || s.contains(&win)
        })
    };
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
        for (tool, version_env) in [("bun", "MISE_BUN_VERSION"), ("node", "MISE_NODE_VERSION")] {
            if has_tool(&promoted, tool) {
                continue;
            }
            let tool_dir = data_dir.join("installs").join(tool);
            if let Some(pinned) = env::var_os(version_env).filter(|v| !v.is_empty()) {
                let pinned_bin = tool_dir.join(pinned).join("bin");
                if pinned_bin.is_dir() {
                    push_unique(&mut promoted, pinned_bin);
                    continue;
                }
            }
            let latest = tool_dir.join("latest").join("bin");
            if latest.is_dir() {
                push_unique(&mut promoted, latest);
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
                    push_unique(&mut promoted, newest);
                }
            }
        }
    }
    if promoted.is_empty() {
        return None;
    }
    let mut new_entries = promoted;
    for dir in entries {
        if !new_entries.contains(&dir) {
            new_entries.push(dir);
        }
    }
    env::join_paths(new_entries).ok()
}

#[cfg(test)]
mod xtask_self_isolation {
    use super::*;
    use std::sync::OnceLock;

    static TEST_HOME: OnceLock<PathBuf> = OnceLock::new();

    extern "C" fn isolate() {
        let home = create_unique_temp_dir("gxt-xt").unwrap_or_else(|error| {
            eprintln!("xtask test isolation could not create temporary home: {error}");
            std::process::abort();
        });
        let home = TEST_HOME.get_or_init(|| home);
        if let Some(path) = path_with_promoted_mise_installs() {
            env::set_var("PATH", path);
        }
        for variable in ISOLATED_FOLDER_ENV_VARS {
            env::remove_var(variable);
        }
        env::set_var("HOME", home);
        env::set_var("USERPROFILE", home);
        register_cleanup();
    }

    extern "C" fn cleanup() {
        if let Some(home) = TEST_HOME.get() {
            let _ = fs::remove_dir_all(home);
        }
    }

    #[cfg(unix)]
    fn register_cleanup() {
        unsafe {
            libc::atexit(cleanup);
        }
    }

    #[cfg(windows)]
    fn register_cleanup() {
        extern "C" {
            fn atexit(cb: extern "C" fn()) -> std::ffi::c_int;
        }
        unsafe {
            atexit(cleanup);
        }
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
