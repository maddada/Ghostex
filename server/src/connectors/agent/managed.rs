//! Whether an administrator has a say in Claude's or Codex's connectors on this computer.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! An administrator allows and denies connectors by the command that starts them, and with "Start connectors only when used" the agent sees Ghostex's relay instead of that command. Both agents take such rules from more places than Ghostex could judge the way they do (files, folders of files, macOS and Windows policies, the organization's server), so one that exists at all, or can't be read, leaves every connector of that agent to the agent itself.
//! Codex keeps the answer of OpenAI's server for every ChatGPT sign-in, so only one that holds a rule counts. Inside WSL, Claude may take the rules of the Windows around it, which can't be read from there: it is always left alone.
//! SEE-ALSO: server/src/connectors/agent/own_connectors.rs, which asks before it answers.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// `config_dir` is the account's `CLAUDE_CONFIG_DIR`, or `~/.claude`.
pub(super) fn claude(config_dir: &Path) -> bool {
    let system = if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/ClaudeCode")
    } else if cfg!(windows) {
        std::env::var_os("ProgramFiles")
            .map_or_else(|| PathBuf::from("C:\\Program Files"), PathBuf::from)
            .join("ClaudeCode")
    } else {
        PathBuf::from("/etc/claude-code")
    };
    crate::managed_tools::platform::is_wsl()
        || in_preferences("com.anthropic.claudecode")
        || in_registry("SOFTWARE\\Policies\\ClaudeCode")
        || claude_at(&system, config_dir)
}

pub(super) fn codex(codex_home: &Path) -> bool {
    let system = if cfg!(windows) {
        std::env::var_os("ProgramData")
            .map_or_else(|| PathBuf::from("C:\\ProgramData"), PathBuf::from)
            .join("OpenAI")
            .join("Codex")
    } else {
        PathBuf::from("/etc/codex")
    };
    in_preferences("com.openai.codex") || codex_at(&system, codex_home)
}

fn claude_at(system: &Path, config_dir: &Path) -> bool {
    [
        "managed-mcp.json",
        "managed-settings.json",
        "managed-settings.d",
    ]
    .iter()
    .any(|name| is_there(&system.join(name)))
        // What the organization's server last answered.
        || holds(&config_dir.join("remote-settings.json"), |settings| {
            settings.as_object().is_none_or(|settings| !settings.is_empty())
        })
}

fn codex_at(system: &Path, codex_home: &Path) -> bool {
    let rules = |bundle: &Value| {
        ["config_toml", "requirements_toml"].iter().any(|part| {
            let rules = &bundle[*part]["enterprise_managed"];
            rules
                .as_array()
                .map_or(!rules.is_null(), |rules| !rules.is_empty())
        })
    };
    is_there(&system.join("requirements.toml"))
        || is_there(&system.join("managed_config.toml"))
        || is_there(&codex_home.join("managed_config.toml"))
        || holds(
            &codex_home.join("cloud-config-bundle-cache.json"),
            |saved| {
                let payload = &saved["signed_payload"];
                !payload.is_object() || rules(&payload["bundle"])
            },
        )
        // Before Codex had the bundle.
        || holds(&codex_home.join("cloud-requirements-cache.json"), |saved| {
            !saved["signed_payload"]["contents"].is_null()
        })
        || std::fs::read_dir(codex_home)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                // One for each configuration server.
                let name = entry.file_name();
                let name = name.to_string_lossy();
                name.starts_with("managed-config-") && name.ends_with(".json")
            })
}

/// Anything but a plain "there is no such file" says yes.
fn is_there(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ),
    }
}

/// Whether the JSON file `path` is there and says something by `rules`, or can't be read.
fn holds(path: &Path, rules: impl Fn(&Value) -> bool) -> bool {
    is_there(path)
        && std::fs::read(path)
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .is_none_or(|value| rules(&value))
}

/// A profile a company put on this Mac.
#[cfg(target_os = "macos")]
fn in_preferences(domain: &str) -> bool {
    let folder = Path::new("/Library/Managed Preferences");
    let file = format!("{domain}.plist");
    is_there(&folder.join(&file))
        || std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .any(|user| is_there(&user.path().join(&file)))
}

#[cfg(not(target_os = "macos"))]
fn in_preferences(_domain: &str) -> bool {
    false
}

#[cfg(windows)]
fn in_registry(key: &str) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    };
    let name: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .any(|root| {
            let mut opened: HKEY = std::ptr::null_mut();
            // SAFETY: `name` ends with a zero, and the key is closed when it was opened.
            unsafe {
                match RegOpenKeyExW(root, name.as_ptr(), 0, KEY_READ, &mut opened) {
                    0 => {
                        RegCloseKey(opened);
                        true
                    }
                    error => !matches!(error, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND),
                }
            }
        })
}

#[cfg(not(windows))]
fn in_registry(_key: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn any_rule_of_an_administrator_for_claude_counts() {
        let root = tempfile::tempdir().unwrap();
        let (system, home) = (root.path().join("system"), root.path().join("home"));
        assert!(!claude_at(&system, &home));
        write(&home.join("remote-settings.json"), "{}");
        assert!(!claude_at(&system, &home));
        for (file, text) in [
            (system.join("managed-mcp.json"), "{}"),
            (system.join("managed-settings.json"), "{}"),
            (
                system.join("managed-settings.d").join("10-mcp.json"),
                r#"{"allowedMcpServers":[]}"#,
            ),
            (
                home.join("remote-settings.json"),
                r#"{"deniedMcpServers":[{"serverName":"x"}]}"#,
            ),
            // One that can't be read says nothing about what is in it.
            (home.join("remote-settings.json"), "{"),
        ] {
            write(&file, text);
            assert!(claude_at(&system, &home), "{}", file.display());
            let _ = std::fs::remove_dir_all(&system);
            let _ = std::fs::remove_file(home.join("remote-settings.json"));
        }
        assert!(!claude_at(&system, &home));
    }

    #[test]
    fn any_rule_of_an_administrator_for_codex_counts() {
        let root = tempfile::tempdir().unwrap();
        let (system, home) = (root.path().join("system"), root.path().join("home"));
        let bundle = "cloud-config-bundle-cache.json";
        let answer = |rules: &str| {
            format!(
                r#"{{"signed_payload":{{"bundle":{{"config_toml":{{"enterprise_managed":[]}},"requirements_toml":{{"enterprise_managed":{rules}}}}}}},"signature":"x"}}"#
            )
        };
        // Every ChatGPT sign-in has one of these.
        write(&home.join(bundle), &answer("[]"));
        assert!(!codex_at(&system, &home));
        for (file, text) in [
            (system.join("requirements.toml"), String::new()),
            (system.join("managed_config.toml"), String::new()),
            (home.join("managed_config.toml"), String::new()),
            (
                home.join(bundle),
                answer(r#"[{"id":"1","contents":"[mcp_servers]"}]"#),
            ),
            (home.join(bundle), "not json".to_string()),
            (home.join("managed-config-abc.json"), String::new()),
        ] {
            write(&file, &text);
            assert!(codex_at(&system, &home), "{}", file.display());
            let _ = std::fs::remove_dir_all(&system);
            let _ = std::fs::remove_dir_all(&home);
        }
    }
}
