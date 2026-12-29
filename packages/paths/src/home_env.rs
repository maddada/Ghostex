//! Shared environment-variable folder lookups scoped to an explicit `home: &Path`.
//!
//! CDXC:Build 2026-12-29 WHY:
//! Multiple helpers took a `home: &Path` (so tests and isolated profiles could pass a temporary
//! folder) yet read process-level variables (`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `APPDATA`,
//! `LOCALAPPDATA`, `XSWAP_HOME`, `HERMES_HOME`, etc.) unconditionally. Whenever the parent
//! terminal set `XDG_DATA_HOME`, a test passing `tempfile::tempdir()` still read or overwrote the
//! user's real folders. Centralizing these lookups here ensures that an explicit `home` other than
//! the process's own user home never follows an environment variable outside `home`, and in
//! isolated test processes any env-resolved path outside the temporary folder fails loudly.
//! SEE-ALSO: `packages/paths/src/test_isolation.rs`, `server/src/accounts/test_server_home.rs`.

use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use crate::test_isolation::{
    assert_env_path_isolated, is_active as test_isolation_active, normalize_lexical,
    resolve_for_prefix_check,
};

/// True when `left` and `right` resolve to the same folder (canonicalizing existing ancestors).
pub fn same_path(left: &Path, right: &Path) -> bool {
    normalize_lexical(left) == normalize_lexical(right)
        || resolve_for_prefix_check(left) == resolve_for_prefix_check(right)
}

/// True when `candidate` stays inside `root` (including equality), resolving symlinks on existing
/// ancestors so macOS `/var` vs `/private/var` match and `..` cannot escape.
pub fn is_within(candidate: &Path, root: &Path) -> bool {
    let cand_lex = normalize_lexical(candidate);
    let root_lex = normalize_lexical(root);
    if cand_lex.starts_with(&root_lex) {
        return true;
    }
    let cand_res = resolve_for_prefix_check(candidate);
    let root_res = resolve_for_prefix_check(root);
    cand_res.starts_with(&root_res)
}

/// True when this process is a test-copy gxserver (`GHOSTEX_OWNER_KEYS_STORE=file` with an
/// absolute `GHOSTEX_HOME`), matching `accounts/test_server_home.rs` and `agent_homes.rs`.
pub(crate) fn is_test_copy() -> bool {
    env::var_os("GHOSTEX_OWNER_KEYS_STORE").is_some_and(|value| value == "file")
        && env::var_os("GHOSTEX_HOME")
            .and_then(|value| crate::absolute_nonempty_path(&value))
            .is_some()
}

/// Reads an absolute folder path from `variable` for an explicit `home: &Path`.
///
/// Rules:
/// 1. When `home` is the process's own `user_home_dir()` in a normal production process, the
///    absolute path in `variable` is honored.
/// 2. In a test-copy server (`GHOSTEX_OWNER_KEYS_STORE=file` + `GHOSTEX_HOME`), `variable` is
///    honored only if its path stays inside `home` or `GHOSTEX_HOME`.
/// 3. When `home` differs from `user_home_dir()` (e.g. a unit test passing `tempfile::tempdir()`
///    or an isolated profile passing its own home), `variable` is honored ONLY if its path stays
///    inside `home`; otherwise `None` is returned so callers fall back to `home.join(...)`.
/// 4. Whenever [`crate::test_isolation`] is active, any returned path must also lie inside the
///    test temporary folder (panicking loudly otherwise).
pub fn env_dir_for_home(home: &Path, variable: &str) -> Option<PathBuf> {
    resolve_env_dir(
        home,
        variable,
        env::var_os(variable).as_deref(),
        PathMode::AbsoluteOnly,
    )
}

/// Like [`env_dir_for_home`], expanding a leading `~` or `~/` against `home` first (matching
/// tools such as Claude Swap that accept tilde paths in environment variables).
pub fn env_dir_for_home_expanding_tilde(home: &Path, variable: &str) -> Option<PathBuf> {
    resolve_env_dir(
        home,
        variable,
        env::var_os(variable).as_deref(),
        PathMode::TildeOrAbsolute,
    )
}

/// Like [`env_dir_for_home_expanding_tilde`], also joining relative values onto `home`
/// (matching OMP's `PI_CONFIG_DIR` / `PI_CODING_AGENT_DIR`, e.g. `PI_CONFIG_DIR=.omp-work`),
/// while still applying the normal inside-home and test-isolation boundary checks.
pub fn env_dir_for_home_expanding_tilde_or_relative(
    home: &Path,
    variable: &str,
) -> Option<PathBuf> {
    resolve_env_dir(
        home,
        variable,
        env::var_os(variable).as_deref(),
        PathMode::TildeRelativeOrAbsolute,
    )
}

/// Platform XDG directory for `home`: `env_dir_for_home(home, variable)` else `home.join(fallback)`.
pub fn xdg_dir_for_home(home: &Path, variable: &str, fallback: &str) -> PathBuf {
    env_dir_for_home(home, variable).unwrap_or_else(|| home.join(fallback))
}

/// Windows `%APPDATA%` scoped to `home`, falling back to `home/AppData/Roaming`.
pub fn appdata_dir_for_home(home: &Path) -> PathBuf {
    env_dir_for_home(home, "APPDATA").unwrap_or_else(|| home.join("AppData").join("Roaming"))
}

/// Windows `%LOCALAPPDATA%` scoped to `home`, falling back to `home/AppData/Local`.
pub fn local_appdata_dir_for_home(home: &Path) -> PathBuf {
    env_dir_for_home(home, "LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local"))
}

#[derive(Clone, Copy)]
enum PathMode {
    AbsoluteOnly,
    TildeOrAbsolute,
    TildeRelativeOrAbsolute,
}

fn resolve_env_dir(
    home: &Path,
    variable: &str,
    raw: Option<&OsStr>,
    mode: PathMode,
) -> Option<PathBuf> {
    let value = raw?;
    if value.is_empty() {
        return None;
    }
    let path = parse_env_path(value, home, mode)?;
    resolve_env_dir_with(
        home,
        variable,
        &path,
        &crate::user_home_dir(),
        is_test_copy(),
        env::var_os("GHOSTEX_HOME")
            .and_then(|v| crate::absolute_nonempty_path(&v))
            .as_deref(),
    )
}

fn parse_env_path(value: &OsStr, home: &Path, mode: PathMode) -> Option<PathBuf> {
    if matches!(mode, PathMode::AbsoluteOnly) {
        return crate::absolute_nonempty_path(value);
    }
    let allow_relative = matches!(mode, PathMode::TildeRelativeOrAbsolute);
    if let Some(text) = value.to_str() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed == "~" {
            return Some(home.to_path_buf());
        }
        if let Some(rest) = trimmed
            .strip_prefix("~/")
            .or_else(|| trimmed.strip_prefix("~\\"))
        {
            return Some(home.join(rest));
        }
        let path = PathBuf::from(trimmed);
        return if path.is_absolute() {
            Some(path)
        } else if allow_relative {
            Some(home.join(path))
        } else {
            None
        };
    }
    let path = PathBuf::from(value);
    if let Ok(rest) = path.strip_prefix("~") {
        return Some(home.join(rest));
    }
    if path.is_absolute() {
        Some(path)
    } else if allow_relative {
        Some(home.join(path))
    } else {
        None
    }
}

fn resolve_env_dir_with(
    home: &Path,
    variable: &str,
    candidate: &Path,
    process_user_home: &Path,
    test_copy: bool,
    ghostex_home: Option<&Path>,
) -> Option<PathBuf> {
    let allowed = if is_within(candidate, home) {
        true
    } else if test_copy {
        ghostex_home.is_some_and(|gx_home| is_within(candidate, gx_home))
    } else if same_path(home, process_user_home) {
        true
    } else {
        false
    };

    if !allowed {
        return None;
    }

    if test_isolation_active() {
        assert_env_path_isolated(variable, candidate);
    }
    Some(candidate.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_temp_home_ignores_env_var_pointing_outside_home() {
        let temp_home = env::temp_dir().join("gx-home-env-explicit");
        let real_home = Path::new("/home/real-user");
        let real_xdg = Path::new("/home/real-user/.local/share");
        assert_eq!(
            resolve_env_dir_with(
                &temp_home,
                "XDG_DATA_HOME",
                real_xdg,
                real_home,
                false,
                None
            ),
            None
        );
    }

    #[test]
    fn explicit_home_allows_env_var_inside_same_home() {
        let temp_home = env::temp_dir().join("gx-home-env-inside");
        let inside_xdg = temp_home.join("custom-xdg");
        assert_eq!(
            resolve_env_dir_with(
                &temp_home,
                "XDG_DATA_HOME",
                &inside_xdg,
                Path::new("/home/real-user"),
                false,
                None
            ),
            Some(inside_xdg)
        );
    }

    #[test]
    fn test_copy_rejects_env_var_outside_its_homes() {
        let home = env::temp_dir().join("gx-test-copy-home");
        let gx_home = env::temp_dir().join("gx-test-copy-data");
        assert_eq!(
            resolve_env_dir_with(
                &home,
                "XDG_DATA_HOME",
                Path::new("/home/real-user/.local/share"),
                &home,
                true,
                Some(&gx_home)
            ),
            None
        );
        let inside_gx = gx_home.join("xdg");
        assert_eq!(
            resolve_env_dir_with(
                &home,
                "XDG_DATA_HOME",
                &inside_gx,
                &home,
                true,
                Some(&gx_home)
            ),
            Some(inside_gx)
        );
    }

    #[test]
    fn tilde_expansion_uses_explicit_home() {
        let home = env::temp_dir().join("gx-home-env-tilde");
        assert_eq!(
            parse_env_path(
                OsStr::new("~/.local/share"),
                &home,
                PathMode::TildeOrAbsolute
            ),
            Some(home.join(".local/share"))
        );
        assert_eq!(
            parse_env_path(OsStr::new("~"), &home, PathMode::TildeOrAbsolute),
            Some(home.clone())
        );
        assert_eq!(
            parse_env_path(OsStr::new("relative/dir"), &home, PathMode::TildeOrAbsolute),
            None
        );
    }

    #[test]
    fn relative_mode_joins_to_home_and_still_blocks_parent_escape() {
        let home = env::temp_dir().join("gx-home-env-relative");
        let joined = parse_env_path(
            OsStr::new(".omp-work"),
            &home,
            PathMode::TildeRelativeOrAbsolute,
        )
        .expect("relative path joins to home");
        assert_eq!(joined, home.join(".omp-work"));
        assert_eq!(
            resolve_env_dir_with(
                &home,
                "PI_CONFIG_DIR",
                &joined,
                Path::new("/home/real-user"),
                false,
                None
            ),
            Some(home.join(".omp-work"))
        );

        let escaped = parse_env_path(
            OsStr::new("../../etc/omp"),
            &home,
            PathMode::TildeRelativeOrAbsolute,
        )
        .expect("relative path parses before boundary check");
        assert_eq!(
            resolve_env_dir_with(
                &home,
                "PI_CONFIG_DIR",
                &escaped,
                Path::new("/home/real-user"),
                false,
                None
            ),
            None
        );
    }

    #[test]
    #[should_panic(expected = "test isolation violation")]
    fn matching_process_home_still_panics_when_env_points_outside_temp() {
        let process_home = crate::user_home_dir();
        let _ = resolve_env_dir_with(
            &process_home,
            "XDG_DATA_HOME",
            Path::new("/etc/real-user-xdg"),
            &process_home,
            false,
            None,
        );
    }
}
