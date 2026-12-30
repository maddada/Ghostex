//! Pre-switch data backup inside a Windows WSL2 distribution (W1559).
//!
//! When Ghostex on Windows runs with the WSL terminal backend, `gxserver` keeps `state.db`,
//! `config.json`, `identity.json`, `auth/`, `pairing/`, and `tailcat/` inside the selected Linux
//! distribution. This module backs them up into an owner-only folder inside that distribution
//! (`<ghostex_data_dir>/downgrade-backups/<folder>/`), verifies every copied file byte-for-byte
//! with `cmp`, writes a manifest there, and returns the exact path and file records for the
//! Windows-side manifest. Pure POSIX `sh` so it works without `sqlite3` inside WSL and is unit
//! tested directly on Linux.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::path::PathBuf;

use super::backup::BackupFileRecord;
use super::downgrade::DowngradeError;

/// Result of a verified backup made inside the selected WSL2 distribution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WslBackupResult {
    pub(crate) distribution: String,
    pub(crate) backup_path: String,
    pub(crate) files: Vec<BackupFileRecord>,
    pub(crate) skipped_large_files: Vec<String>,
}

/// Builds the POSIX `sh` script that backs up `gxserver`'s state and config inside WSL into an
/// owner-only `downgrade-backups/<folder_name>` directory, checking free space and verifying
/// every file byte-for-byte with `cmp -s`.
pub(crate) fn wsl_backup_script(
    from_version: &str,
    to_version: &str,
    folder_name: &str,
    now_ms: i64,
    space_margin_bytes: u64,
) -> String {
    format!(
        r#"set -eu
umask 077

from_ver={from_ver}
to_ver={to_ver}
folder_name={folder_name}
created_at_ms={now_ms}
margin_bytes={space_margin_bytes}
max_cfg_bytes=52428800

case "${{GHOSTEX_HOME:-}}" in
    /*)
        ghostex_data_dir="$GHOSTEX_HOME"
        ghostex_state_dir="$GHOSTEX_HOME/state"
        ghostex_config_dir="$GHOSTEX_HOME"
        ;;
    *)
        case "${{XDG_DATA_HOME:-}}" in
            /*) ghostex_data_dir="${{XDG_DATA_HOME%/}}/ghostex" ;;
            *) ghostex_data_dir="$HOME/.local/share/ghostex" ;;
        esac
        case "${{XDG_STATE_HOME:-}}" in
            /*) ghostex_state_dir="${{XDG_STATE_HOME%/}}/ghostex" ;;
            *) ghostex_state_dir="$HOME/.local/state/ghostex" ;;
        esac
        case "${{XDG_CONFIG_HOME:-}}" in
            /*) ghostex_config_dir="${{XDG_CONFIG_HOME%/}}/ghostex" ;;
            *) ghostex_config_dir="$HOME/.config/ghostex" ;;
        esac
        ;;
esac

state_db="$ghostex_state_dir/gxserver/state.db"
if [ ! -f "$state_db" ]; then
    printf 'ERR:MISSING_STATE_DB\n'
    exit 11
fi

backup_root="$ghostex_data_dir/downgrade-backups"
if [ -L "$backup_root" ]; then
    printf 'ERR:BACKUP_ROOT_SYMLINK\n'
    exit 12
fi

runtime_file="$ghostex_state_dir/gxserver/runtime/server.json"
if [ -r "$runtime_file" ]; then
    srv_pid="$(sed -n 's/.*"pid"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$runtime_file" | head -n 1)"
    case "$srv_pid" in
        ''|*[!0-9]*) ;;
        *)
            if [ -d "/proc/$srv_pid" ] && kill -0 "$srv_pid" 2>/dev/null; then
                comm="$(cat "/proc/$srv_pid/comm" 2>/dev/null || true)"
                if [ "$comm" = "gxserver" ]; then
                    printf 'ERR:SERVER_RUNNING\t%s\n' "$srv_pid"
                    exit 14
                fi
            fi
            ;;
    esac
fi

total_bytes=0
add_size() {{
    if [ -f "$1" ]; then
        sz="$(wc -c < "$1" | tr -d '[:space:]')"
        case "$sz" in ''|*[!0-9]*) sz=0 ;; esac
        total_bytes=$((total_bytes + sz))
    fi
}}

add_size "$state_db"
add_size "${{state_db}}-wal"
add_size "${{state_db}}-shm"
if [ -f "$ghostex_config_dir/gxserver/config.json" ] && [ ! -L "$ghostex_config_dir/gxserver/config.json" ]; then
    add_size "$ghostex_config_dir/gxserver/config.json"
fi
if [ -f "$ghostex_state_dir/gxserver/identity.json" ] && [ ! -L "$ghostex_state_dir/gxserver/identity.json" ]; then
    add_size "$ghostex_state_dir/gxserver/identity.json"
fi
if [ -d "$ghostex_config_dir" ] && [ ! -L "$ghostex_config_dir" ]; then
    for f in "$ghostex_config_dir"/* "$ghostex_config_dir"/.[!.]* "$ghostex_config_dir"/..?*; do
        [ -f "$f" ] || continue
        [ -L "$f" ] && continue
        case "$f" in *.lock) continue ;; esac
        sz="$(wc -c < "$f" | tr -d '[:space:]')"
        case "$sz" in ''|*[!0-9]*) continue ;; esac
        [ "$sz" -le "$max_cfg_bytes" ] || continue
        total_bytes=$((total_bytes + sz))
    done
fi
sum_recursive_dir() {{
    root="$1"
    [ -d "$root" ] && [ ! -L "$root" ] || return 0
    dir_sum="$(find "$root" -type f ! -name '*.lock' 2>/dev/null | while IFS= read -r f; do
        [ -f "$f" ] && [ ! -L "$f" ] || continue
        sz="$(wc -c < "$f" | tr -d '[:space:]')"
        case "$sz" in ''|*[!0-9]*) continue ;; esac
        [ "$sz" -le "$max_cfg_bytes" ] || continue
        printf '%s\n' "$sz"
    done | awk '{{s += $1}} END {{print s + 0}}')"
    case "$dir_sum" in ''|*[!0-9]*) dir_sum=0 ;; esac
    total_bytes=$((total_bytes + dir_sum))
}}
sum_recursive_dir "$ghostex_state_dir/gxserver/auth"
sum_recursive_dir "$ghostex_state_dir/gxserver/pairing"
sum_recursive_dir "$ghostex_state_dir/gxserver/tailcat"

mkdir -p "$backup_root"
chmod 700 "$backup_root"

avail_kb="$(df -Pk "$backup_root" | awk 'NR==2 {{print $4}}')"
case "$avail_kb" in
    ''|*[!0-9]*) ;;
    *)
        avail_bytes=$((avail_kb * 1024))
        req_bytes=$((total_bytes + 4194304 + margin_bytes))
        if [ "$avail_bytes" -lt "$req_bytes" ]; then
            printf 'ERR:DISK_FULL\t%s\t%s\t%s\n' "$req_bytes" "$avail_bytes" "$backup_root"
            exit 13
        fi
        ;;
esac

final_dir="$backup_root/$folder_name"
if [ -e "$final_dir" ]; then
    n=2
    while [ -e "$backup_root/$folder_name-$n" ] && [ "$n" -le 1000 ]; do
        n=$((n + 1))
    done
    if [ -e "$backup_root/$folder_name-$n" ]; then
        final_dir="$backup_root/$folder_name-$$"
    else
        final_dir="$backup_root/$folder_name-$n"
    fi
fi

partial_dir="${{final_dir}}.partial"
rm -rf "$partial_dir"
mkdir -p "$partial_dir"
chmod 700 "$partial_dir"
trap 'rm -rf "$partial_dir"' EXIT HUP INT TERM

records_tmp="$partial_dir/.records.tsv"
: > "$records_tmp"
chmod 600 "$records_tmp"
skipped_tmp="$partial_dir/.skipped.list"
: > "$skipped_tmp"
chmod 600 "$skipped_tmp"

ensure_owner_dirs() {{
    dir="$1"
    mkdir -p "$dir"
    cur="$dir"
    while [ "$cur" != "$partial_dir" ] && [ "$cur" != "/" ]; do
        chmod 700 "$cur"
        cur="${{cur%/*}}"
        [ -n "$cur" ] || break
    done
}}

json_escape() {{
    printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'
}}

has_sha256=0
if command -v sha256sum >/dev/null 2>&1; then
    has_sha256=1
fi

copy_exact() {{
    src="$1"
    rel="$2"
    dst="$partial_dir/$rel"
    ensure_owner_dirs "${{dst%/*}}"
    if ! cp -- "$src" "$dst"; then
        printf 'ERR:COPY_FAILED\t%s\n' "$rel"
        exit 16
    fi
    chmod 600 "$dst"
    if ! cmp -s -- "$src" "$dst"; then
        rm -f "$dst"
        printf 'ERR:CMP_MISMATCH\t%s\n' "$rel"
        exit 15
    fi
    bytes="$(wc -c < "$dst" | tr -d '[:space:]')"
    sha=""
    if [ "$has_sha256" -eq 1 ]; then
        sha="$(sha256sum "$dst" | awk '{{print $1}}')"
    fi
    printf '%s\t%s\t%s\n' "$rel" "$bytes" "$sha" >> "$records_tmp"
}}

copy_exact "$state_db" "state/gxserver/state.db"
if [ -f "${{state_db}}-wal" ]; then
    copy_exact "${{state_db}}-wal" "state/gxserver/state.db-wal"
fi
if [ -f "${{state_db}}-shm" ]; then
    copy_exact "${{state_db}}-shm" "state/gxserver/state.db-shm"
fi
if [ -f "$ghostex_config_dir/gxserver/config.json" ] && [ ! -L "$ghostex_config_dir/gxserver/config.json" ]; then
    copy_exact "$ghostex_config_dir/gxserver/config.json" "config/gxserver/config.json"
fi
if [ -f "$ghostex_state_dir/gxserver/identity.json" ] && [ ! -L "$ghostex_state_dir/gxserver/identity.json" ]; then
    copy_exact "$ghostex_state_dir/gxserver/identity.json" "state/gxserver/identity.json"
fi

copy_shallow_dir() {{
    src_dir="$1"
    rel_prefix="$2"
    [ -d "$src_dir" ] || return 0
    for f in "$src_dir"/* "$src_dir"/.[!.]* "$src_dir"/..?*; do
        [ -f "$f" ] || continue
        [ -L "$f" ] && continue
        case "$f" in *.lock) continue ;; esac
        sz="$(wc -c < "$f" | tr -d '[:space:]')"
        case "$sz" in ''|*[!0-9]*) continue ;; esac
        base="${{f##*/}}"
        if [ "$sz" -gt "$max_cfg_bytes" ]; then
            printf '%s\n' "$rel_prefix/$base" >> "$skipped_tmp"
            continue
        fi
        copy_exact "$f" "$rel_prefix/$base"
    done
}}

copy_recursive_dir() {{
    src_dir="$1"
    rel_prefix="$2"
    [ -d "$src_dir" ] && [ ! -L "$src_dir" ] || return 0
    list_tmp="$partial_dir/.walk.list"
    find "$src_dir" -type f ! -name '*.lock' 2>/dev/null > "$list_tmp" || true
    while IFS= read -r f; do
        [ -f "$f" ] && [ ! -L "$f" ] || continue
        sz="$(wc -c < "$f" | tr -d '[:space:]')"
        case "$sz" in ''|*[!0-9]*) continue ;; esac
        sub="${{f#"$src_dir"/}}"
        [ -n "$sub" ] && [ "$sub" != "$f" ] || continue
        if [ "$sz" -gt "$max_cfg_bytes" ]; then
            printf '%s\n' "$rel_prefix/$sub" >> "$skipped_tmp"
            continue
        fi
        copy_exact "$f" "$rel_prefix/$sub"
    done < "$list_tmp"
    rm -f "$list_tmp"
}}

copy_shallow_dir "$ghostex_config_dir" "config"
copy_recursive_dir "$ghostex_state_dir/gxserver/auth" "state/gxserver/auth"
copy_recursive_dir "$ghostex_state_dir/gxserver/pairing" "state/gxserver/pairing"
copy_recursive_dir "$ghostex_state_dir/gxserver/tailcat" "state/gxserver/tailcat"

manifest="$partial_dir/backup-manifest.json"
{{
    printf '{{\n'
    printf '  "fromVersion": "%s",\n' "$(json_escape "$from_ver")"
    printf '  "toVersion": "%s",\n' "$(json_escape "$to_ver")"
    printf '  "createdAtMs": %s,\n' "$created_at_ms"
    printf '  "files": [\n'
    first=1
    while IFS='	' read -r rel bytes sha; do
        [ -n "$rel" ] || continue
        if [ "$first" -eq 0 ]; then
            printf ',\n'
        fi
        first=0
        printf '    {{"relativePath": "%s", "bytes": %s, "sha256": "%s"}}' \
            "$(json_escape "$rel")" "$bytes" "$(json_escape "$sha")"
    done < "$records_tmp"
    if [ -s "$skipped_tmp" ]; then
        printf '\n  ],\n  "skippedLargeFiles": [\n'
        first_skip=1
        while IFS= read -r srel; do
            [ -n "$srel" ] || continue
            if [ "$first_skip" -eq 0 ]; then
                printf ',\n'
            fi
            first_skip=0
            printf '    "%s"' "$(json_escape "$srel")"
        done < "$skipped_tmp"
        printf '\n  ]\n}}\n'
    else
        printf '\n  ]\n}}\n'
    fi
}} > "$manifest"
chmod 600 "$manifest"
records_out="$(cat "$records_tmp")"
skipped_out="$(cat "$skipped_tmp")"
rm -f "$records_tmp" "$skipped_tmp"

mv -- "$partial_dir" "$final_dir"
trap - EXIT HUP INT TERM

printf 'OK:BACKUP_DIR\t%s\n' "$final_dir"
printf '%s\n' "$records_out" | while IFS='	' read -r rel bytes sha; do
    [ -n "$rel" ] || continue
    printf 'OK:FILE\t%s\t%s\t%s\n' "$rel" "$bytes" "$sha"
done
printf '%s\n' "$skipped_out" | while IFS= read -r srel; do
    [ -n "$srel" ] || continue
    printf 'OK:SKIPPED_LARGE\t%s\n' "$srel"
done
"#,
        from_ver = posix_single_quote(from_version),
        to_ver = posix_single_quote(to_version),
        folder_name = posix_single_quote(folder_name),
    )
}

/// Parses structured output from `wsl_backup_script` into a verified `WslBackupResult` or a
/// structured `DowngradeError` (`DiskFull` / `BackupFailed`).
pub(crate) fn parse_wsl_backup_output(
    distribution: &str,
    success: bool,
    stdout: &str,
    stderr: &str,
) -> Result<WslBackupResult, DowngradeError> {
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("ERR:") {
            let parts: Vec<&str> = rest.split('\t').collect();
            return match parts.first().copied().unwrap_or("") {
                "MISSING_STATE_DB" => Err(DowngradeError::BackupFailed {
                    detail: format!(
                        "Could not back up Ghostex's main database inside WSL ({distribution}) because state/gxserver/state.db was not found. Downgrade stopped before changing anything."
                    ),
                }),
                "BACKUP_ROOT_SYMLINK" => Err(DowngradeError::BackupFailed {
                    detail: format!(
                        "Could not create backup directory inside WSL ({distribution}) because downgrade-backups is a symbolic link."
                    ),
                }),
                "SERVER_RUNNING" => {
                    let pid = parts.get(1).copied().unwrap_or("unknown");
                    Err(DowngradeError::BackupFailed {
                        detail: format!(
                            "Ghostex's background server inside WSL ({distribution}, pid {pid}) was still running; downgrade stopped before changing anything."
                        ),
                    })
                }
                "DISK_FULL" => {
                    let required_bytes = parts
                        .get(1)
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    let available_bytes = parts
                        .get(2)
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    let path = parts.get(3).copied().unwrap_or("downgrade-backups");
                    Err(DowngradeError::DiskFull {
                        required_bytes,
                        available_bytes,
                        path: PathBuf::from(format!("wsl://{distribution}{path}")),
                    })
                }
                "CMP_MISMATCH" => {
                    let rel = parts.get(1).copied().unwrap_or("state/gxserver/state.db");
                    Err(DowngradeError::BackupFailed {
                        detail: format!(
                            "The WSL backup copy of {rel} in '{distribution}' did not match the original byte for byte; downgrade stopped before changing anything."
                        ),
                    })
                }
                "COPY_FAILED" => {
                    let rel = parts.get(1).copied().unwrap_or("database");
                    Err(DowngradeError::BackupFailed {
                        detail: format!(
                            "Could not copy {rel} inside WSL ({distribution}): {}",
                            stderr.trim()
                        ),
                    })
                }
                other => Err(DowngradeError::BackupFailed {
                    detail: format!(
                        "WSL backup inside '{distribution}' failed ({other}): {}",
                        stderr.trim()
                    ),
                }),
            };
        }
    }

    if !success {
        let detail = stderr.trim();
        return Err(DowngradeError::BackupFailed {
            detail: if detail.is_empty() {
                format!(
                    "Could not back up Ghostex's data inside WSL ({distribution}). Downgrade stopped before changing anything."
                )
            } else {
                format!("Could not back up Ghostex's data inside WSL ({distribution}): {detail}")
            },
        });
    }

    let mut backup_path: Option<String> = None;
    let mut files = Vec::new();
    let mut skipped_large_files = Vec::new();
    for line in stdout.lines() {
        if let Some(dir) = line.strip_prefix("OK:BACKUP_DIR\t") {
            let trimmed = dir.trim();
            if trimmed.starts_with('/') {
                backup_path = Some(trimmed.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("OK:FILE\t") {
            let mut parts = rest.split('\t');
            let Some(rel) = parts.next().filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(bytes) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            let sha256 = parts.next().unwrap_or("").to_string();
            files.push(BackupFileRecord {
                relative_path: rel.to_string(),
                bytes,
                sha256,
                damaged: false,
            });
        } else if let Some(rel) = line.strip_prefix("OK:SKIPPED_LARGE\t") {
            let trimmed = rel.trim();
            if !trimmed.is_empty() {
                skipped_large_files.push(trimmed.to_string());
            }
        }
    }

    let Some(backup_path) = backup_path else {
        return Err(DowngradeError::BackupFailed {
            detail: format!("WSL backup inside '{distribution}' did not report its backup folder."),
        });
    };
    if !files
        .iter()
        .any(|record| record.relative_path == "state/gxserver/state.db")
    {
        return Err(DowngradeError::BackupFailed {
            detail: format!(
                "WSL backup inside '{distribution}' did not include state/gxserver/state.db."
            ),
        });
    }

    Ok(WslBackupResult {
        distribution: distribution.to_string(),
        backup_path,
        files,
        skipped_large_files,
    })
}

/// Runs the pre-downgrade backup inside the active WSL2 distribution on Windows:
/// resolves the distribution (failing with a plain sentence if it cannot be started), sleeps
/// running Native chats and stops WSL `gxserver`, copies `state.db` (+ `-wal` / `-shm`),
/// `config.json`, `identity.json`, `auth/`, `pairing/`, and `tailcat/` into an owner-only folder
/// inside the distribution, and verifies every file byte-for-byte with `cmp -s`.
#[cfg(target_os = "windows")]
pub(crate) fn run_wsl_data_backup(
    from_version: &str,
    to_version: &str,
    folder_name: &str,
    now_ms: i64,
    cancel: &std::sync::atomic::AtomicBool,
    server_stopped: &std::sync::atomic::AtomicBool,
) -> Result<WslBackupResult, DowngradeError> {
    use std::sync::atomic::Ordering;

    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }
    let distribution = match crate::windows_terminal_backend::resolve_current() {
        Ok(crate::windows_terminal_backend::ResolvedWindowsTerminalBackend::Wsl {
            distribution,
        }) => distribution,
        Ok(crate::windows_terminal_backend::ResolvedWindowsTerminalBackend::PowerShell) => {
            return Err(DowngradeError::BackupFailed {
                detail: "WSL terminal backend is not active on this computer.".to_string(),
            });
        }
        Err(error) => {
            return Err(DowngradeError::BackupFailed {
                detail: format!(
                    "Could not back up Ghostex's data inside WSL because the WSL distribution could not be started: {error}"
                ),
            });
        }
    };

    super::backup::stop_local_gxserver_for_backup(to_version, server_stopped).map_err(
        |detail| DowngradeError::BackupFailed {
            detail: format!(
                "Could not stop Ghostex's background server inside WSL ({distribution}) before backing up data: {detail}"
            ),
        },
    )?;

    if cancel.load(Ordering::Acquire) {
        return Err(DowngradeError::Cancelled);
    }

    let script = wsl_backup_script(
        from_version,
        to_version,
        folder_name,
        now_ms,
        super::backup::SPACE_MARGIN_BYTES,
    );
    match crate::windows_terminal_backend::run_wsl_script_cancellable(
        &distribution,
        &script,
        cancel,
    ) {
        Ok(crate::windows_terminal_backend::WslScriptOutcome::Cancelled) => {
            Err(DowngradeError::Cancelled)
        }
        Ok(crate::windows_terminal_backend::WslScriptOutcome::Success(stdout)) => {
            parse_wsl_backup_output(&distribution, true, &stdout, "")
        }
        Ok(crate::windows_terminal_backend::WslScriptOutcome::Failed {
            stdout, stderr, ..
        }) => parse_wsl_backup_output(&distribution, false, &stdout, &stderr),
        Err(error) => Err(DowngradeError::BackupFailed {
            detail: format!(
                "Could not start WSL distribution '{distribution}' to back up Ghostex's data: {error}"
            ),
        }),
    }
}

fn posix_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ghostex-wsl-backup-test-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run_script_in_home(home: &PathBuf, margin: u64) -> Result<WslBackupResult, DowngradeError> {
        let script = wsl_backup_script(
            "15.1.0",
            "15.0.2",
            "1767091200-from-15.1.0-to-15.0.2",
            1_767_091_200_000,
            margin,
        );
        let output = Command::new("/bin/sh")
            .args(["-c", &script])
            .env("GHOSTEX_HOME", home)
            .env("HOME", home)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        parse_wsl_backup_output("Ubuntu", output.status.success(), &stdout, &stderr)
    }

    #[test]
    fn wsl_backup_script_copies_verifies_permissions_and_manifest() {
        let home = temp_home("happy");
        let gxs = home.join("state/gxserver");
        fs::create_dir_all(gxs.join("auth/voice-agent")).unwrap();
        fs::create_dir_all(gxs.join("auth/connectors")).unwrap();
        fs::create_dir_all(gxs.join("pairing")).unwrap();
        fs::create_dir_all(gxs.join("tailcat/nested")).unwrap();
        fs::create_dir_all(home.join("gxserver")).unwrap();

        fs::write(gxs.join("state.db"), b"SQLite format 3\0raw-db-bytes").unwrap();
        fs::write(gxs.join("state.db-wal"), b"wal-bytes").unwrap();
        fs::write(gxs.join("state.db-shm"), b"shm-bytes").unwrap();
        fs::write(gxs.join("identity.json"), br#"{"serverId":"S01"}"#).unwrap();
        fs::write(gxs.join("auth/token"), b"secret-token").unwrap();
        fs::write(gxs.join("auth/voice-agent/key.json"), b"voice-key").unwrap();
        fs::write(gxs.join("auth/connectors/oauth.json"), b"oauth-key").unwrap();
        fs::write(gxs.join("pairing/computer-ssh-key"), b"private-key").unwrap();
        fs::write(gxs.join("tailcat/node.key"), b"tailcat-key").unwrap();
        fs::write(gxs.join("tailcat/nested/peer.json"), b"peer-state").unwrap();
        let outside = home.join("outside-link-target");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("ignored.txt"), b"must-not-copy").unwrap();
        symlink(&outside, gxs.join("auth/symlinked-subdir")).unwrap();
        fs::write(home.join("gxserver/config.json"), br#"{"port":58744}"#).unwrap();
        fs::write(
            home.join("native-sidebar-settings.json"),
            br#"{"theme":"dark"}"#,
        )
        .unwrap();
        fs::write(home.join("native-sidebar-settings.json.lock"), b"").unwrap();
        let huge = home.join("huge-wsl-config.bin");
        fs::File::create(&huge)
            .unwrap()
            .set_len(52_428_801)
            .unwrap();

        let result = run_script_in_home(&home, 1024).unwrap();
        assert_eq!(result.distribution, "Ubuntu");
        assert_eq!(
            result.skipped_large_files,
            vec!["config/huge-wsl-config.bin".to_string()]
        );
        let bdir = PathBuf::from(&result.backup_path);
        assert!(bdir.is_dir());

        // Exact byte-for-byte contents preserved and lock files skipped.
        assert_eq!(
            fs::read(bdir.join("state/gxserver/state.db")).unwrap(),
            b"SQLite format 3\0raw-db-bytes"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/state.db-wal")).unwrap(),
            b"wal-bytes"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/state.db-shm")).unwrap(),
            b"shm-bytes"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/auth/token")).unwrap(),
            b"secret-token"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/pairing/computer-ssh-key")).unwrap(),
            b"private-key"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/tailcat/node.key")).unwrap(),
            b"tailcat-key"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/auth/voice-agent/key.json")).unwrap(),
            b"voice-key"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/auth/connectors/oauth.json")).unwrap(),
            b"oauth-key"
        );
        assert_eq!(
            fs::read(bdir.join("state/gxserver/tailcat/nested/peer.json")).unwrap(),
            b"peer-state"
        );
        assert!(!bdir.join("state/gxserver/auth/symlinked-subdir").exists());
        assert_eq!(
            fs::read(bdir.join("config/gxserver/config.json")).unwrap(),
            br#"{"port":58744}"#
        );
        assert!(
            !bdir
                .join("config/native-sidebar-settings.json.lock")
                .exists()
        );

        // Owner-only permissions on directories (0700) and files (0600).
        for dir in [
            bdir.as_path(),
            &bdir.join("state/gxserver"),
            &bdir.join("state/gxserver/auth"),
            &bdir.join("state/gxserver/auth/voice-agent"),
            &bdir.join("state/gxserver/tailcat/nested"),
        ] {
            let mode = fs::metadata(dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "dir {dir:?} must be 0700");
        }
        for file in [
            bdir.join("state/gxserver/state.db"),
            bdir.join("state/gxserver/auth/token"),
            bdir.join("state/gxserver/auth/voice-agent/key.json"),
            bdir.join("state/gxserver/tailcat/nested/peer.json"),
            bdir.join("backup-manifest.json"),
        ] {
            let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "file {file:?} must be 0600");
        }

        // Manifest inside WSL folder parses as valid JSON.
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(bdir.join("backup-manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["fromVersion"], "15.1.0");
        assert_eq!(manifest["toVersion"], "15.0.2");
        assert_eq!(
            manifest["skippedLargeFiles"],
            serde_json::json!(["config/huge-wsl-config.bin"])
        );
        assert!(!bdir.join("config/huge-wsl-config.bin").exists());
        assert!(manifest["files"].as_array().unwrap().len() >= 9);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn wsl_backup_script_handles_missing_db_symlink_db_symlink_root_and_disk_full() {
        // 1. Missing state.db fails cleanly with zero leftover folders.
        let missing = temp_home("missing");
        fs::create_dir_all(missing.join("state/gxserver")).unwrap();
        let err = run_script_in_home(&missing, 1024).unwrap_err();
        assert!(
            matches!(err, DowngradeError::BackupFailed { ref detail } if detail.contains("state.db"))
        );
        assert!(!missing.join("downgrade-backups").exists());
        let _ = fs::remove_dir_all(&missing);

        // 2. Symlinked state.db is followed cleanly.
        let sym_db = temp_home("sym-db");
        fs::create_dir_all(sym_db.join("state/gxserver")).unwrap();
        let real_db = sym_db.join("real-state.db");
        fs::write(&real_db, b"symlinked-db-payload").unwrap();
        symlink(&real_db, sym_db.join("state/gxserver/state.db")).unwrap();
        let ok = run_script_in_home(&sym_db, 1024).unwrap();
        assert_eq!(
            fs::read(PathBuf::from(&ok.backup_path).join("state/gxserver/state.db")).unwrap(),
            b"symlinked-db-payload"
        );
        let _ = fs::remove_dir_all(&sym_db);

        // 3. Symlinked downgrade-backups root is refused.
        let sym_root = temp_home("sym-root");
        fs::create_dir_all(sym_root.join("state/gxserver")).unwrap();
        fs::write(sym_root.join("state/gxserver/state.db"), b"db").unwrap();
        let target = sym_root.join("elsewhere");
        fs::create_dir_all(&target).unwrap();
        symlink(&target, sym_root.join("downgrade-backups")).unwrap();
        let err = run_script_in_home(&sym_root, 1024).unwrap_err();
        assert!(
            matches!(err, DowngradeError::BackupFailed { ref detail } if detail.contains("symbolic link"))
        );
        let _ = fs::remove_dir_all(&sym_root);

        // 4. Insufficient free space returns DiskFull before writing anything.
        let full = temp_home("disk-full");
        fs::create_dir_all(full.join("state/gxserver")).unwrap();
        fs::write(full.join("state/gxserver/state.db"), b"db").unwrap();
        let err = run_script_in_home(&full, u64::MAX / 8).unwrap_err();
        assert!(matches!(err, DowngradeError::DiskFull { .. }));
        let _ = fs::remove_dir_all(&full);
    }
}
