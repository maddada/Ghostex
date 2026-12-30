//! Vault-sealed provider API keys, 1Password `op://` references, free zero-spend key checks,
//! and official CLI worker detection (`agy`, `codex`) for Media Gen.
//!
//! Keys live strictly on the main computer in `<auth_dir>/media/<provider>.sealed` (or
//! `<provider>.ref.json` for 1Password references), never in `settings.json`, never printed back
//! to clients, and never readable by agents. Subscription workers (`agy`, `codex`) invoke the
//! official unmodified CLI and NEVER read or export OAuth tokens.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{json, Value};

use crate::paths::GxserverPaths;
use crate::vault::{self, UnsealError};

use super::types::{MediaConfig, MediaProviderId};

const KEY_CHECK_TIMEOUT: Duration = Duration::from_secs(15);

fn sealed_path(paths: &GxserverPaths, provider: MediaProviderId) -> PathBuf {
    paths
        .auth_dir
        .join("media")
        .join(format!("{}.sealed", provider.id()))
}

fn reference_path(paths: &GxserverPaths, provider: MediaProviderId) -> PathBuf {
    paths
        .auth_dir
        .join("media")
        .join(format!("{}.ref.json", provider.id()))
}

fn remove_if_present(path: &Path, what: &str) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("Couldn't remove {what}: {error}"))
        }
        _ => Ok(()),
    }
}

pub fn key_reference(
    paths: &GxserverPaths,
    provider: MediaProviderId,
) -> Option<crate::secret_providers::SecretReference> {
    if !provider.is_direct_api() {
        return None;
    }
    let text = fs::read_to_string(reference_path(paths, provider)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_key(
    paths: &GxserverPaths,
    provider: MediaProviderId,
    raw_key: &str,
) -> Result<(), String> {
    if !provider.is_direct_api() {
        return Err(format!(
            "{} uses its official CLI subscription, not an API key.",
            provider.label()
        ));
    }
    let key = raw_key.trim();
    if key.is_empty() {
        return Err("API key can't be empty.".to_string());
    }
    let sealed = vault::seal(paths, key)
        .map_err(|error| format!("Couldn't protect the API key in the vault: {error}"))?;
    let path = sealed_path(paths, provider);
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("sealed.tmp");
        let _ = fs::remove_file(&temp);
        {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp)?;
            crate::platform::owner_only::restrict_file(&temp);
            file.write_all(sealed.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&temp, &path)
    };
    write().map_err(|error| format!("Couldn't save the API key: {error}"))?;
    remove_if_present(
        &reference_path(paths, provider),
        "the old 1Password reference",
    )
}

pub fn write_key_reference(
    paths: &GxserverPaths,
    provider: MediaProviderId,
    reference: &crate::secret_providers::SecretReference,
) -> Result<(), String> {
    if !provider.is_direct_api() {
        return Err(format!(
            "{} uses its official CLI subscription, not an API key.",
            provider.label()
        ));
    }
    let path = reference_path(paths, provider);
    let body = serde_json::to_string(reference)
        .map_err(|_| "Couldn't save the 1Password reference.".to_string())?;
    let write = || -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        let _ = fs::remove_file(&temp);
        {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp)?;
            crate::platform::owner_only::restrict_file(&temp);
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&temp, &path)
    };
    write().map_err(|error| format!("Couldn't save the 1Password reference: {error}"))?;
    remove_if_present(&sealed_path(paths, provider), "the old API key")
}

pub fn delete_key(paths: &GxserverPaths, provider: MediaProviderId) -> Result<(), String> {
    remove_if_present(&sealed_path(paths, provider), "the API key")?;
    remove_if_present(&reference_path(paths, provider), "the 1Password reference")
}

/// Unseals the provider's API key (or resolves its 1Password reference). Blocking.
pub fn read_key(
    paths: &GxserverPaths,
    provider: MediaProviderId,
) -> Result<Option<String>, String> {
    if !provider.is_direct_api() {
        return Ok(None);
    }
    if let Some(reference) = key_reference(paths, provider) {
        return crate::secret_providers::resolve(paths, &reference)
            .map(|key| Some(key.trim().to_string()))
            .map_err(|message| {
                format!(
                    "Couldn't read the {} API key from 1Password: {message}",
                    provider.label()
                )
            });
    }
    match fs::read_to_string(sealed_path(paths, provider)) {
        Ok(sealed) => match vault::unseal(paths, sealed.trim()) {
            Ok(key) => Ok(Some(key)),
            Err(UnsealError::Unreadable) => Err(format!(
                "The saved {} API key can't be read anymore. Paste it again in Settings > Media Gen.",
                provider.label()
            )),
            Err(UnsealError::Vault(error)) => Err(format!(
                "Couldn't unlock Ghostex Vault for {}: {error}",
                provider.label()
            )),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "Couldn't read the saved {} API key: {error}",
            provider.label()
        )),
    }
}

pub async fn read_key_async(
    paths: &GxserverPaths,
    provider: MediaProviderId,
) -> Result<Option<String>, String> {
    let paths = paths.clone();
    tokio::task::spawn_blocking(move || read_key(&paths, provider))
        .await
        .map_err(|_| "Couldn't read the API key.".to_string())?
}

/// Quick check whether a key is stored (without hitting 1Password or unsealing).
pub fn has_saved_key(paths: &GxserverPaths, provider: MediaProviderId) -> bool {
    if !provider.is_direct_api() {
        return false;
    }
    reference_path(paths, provider).is_file() || sealed_path(paths, provider).is_file()
}

/// Whether the user set Media Gen up here: a key saved, a setting changed, or a picture, video or sound
/// made. An agent CLI that could make pictures is not a setup.
pub(crate) fn set_up(paths: &GxserverPaths) -> bool {
    MediaProviderId::ALL
        .into_iter()
        .any(|provider| has_saved_key(paths, provider))
        || super::store::config_path(paths).is_file()
        || (super::store::gallery_db_path(paths).is_file() && super::store::total_count(paths) > 0)
}

/// Result of a free zero-spend key validation check.
#[derive(Clone, Debug, Default)]
pub struct KeyCheckInfo {
    pub detail: String,
    pub limit_remaining_usd: Option<f64>,
    pub balance_usd: Option<f64>,
}

/// Checks an API key against a free read-only provider endpoint (zero spend).
pub fn test_api_key(provider: MediaProviderId, raw_key: &str) -> Result<KeyCheckInfo, String> {
    let key = raw_key.trim();
    if key.is_empty() {
        return Err("API key is empty.".to_string());
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(KEY_CHECK_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .new_agent();

    use super::providers::endpoint;
    match provider {
        MediaProviderId::Openrouter => {
            let mut resp = agent
                .get(endpoint::openrouter("/api/v1/key"))
                .header("Authorization", &format!("Bearer {key}"))
                .call()
                .map_err(|e| format!("Couldn't reach OpenRouter: {e}"))?;
            let status = resp.status().as_u16();
            let body: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
            if status == 401 || status == 403 {
                return Err(
                    "OpenRouter rejected that API key. Double-check it and try again.".to_string(),
                );
            }
            if !(200..300).contains(&status) {
                let msg = body
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Unexpected response from OpenRouter");
                return Err(format!("OpenRouter returned HTTP {status}: {msg}"));
            }
            let limit_remaining = body
                .pointer("/data/limit_remaining")
                .and_then(Value::as_f64);
            let usage = body.pointer("/data/usage").and_then(Value::as_f64);
            let is_free = body
                .pointer("/data/is_free_tier")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let detail = match (limit_remaining, usage) {
                (Some(rem), _) => format!("Key verified · ${rem:.2} remaining on key cap"),
                (None, Some(u)) => format!("Key verified · ${u:.2} spent so far"),
                _ if is_free => "Key verified (free tier)".to_string(),
                _ => "Key verified".to_string(),
            };
            Ok(KeyCheckInfo {
                detail,
                limit_remaining_usd: limit_remaining,
                balance_usd: None,
            })
        }
        MediaProviderId::Gemini => {
            let mut resp = agent
                .get(endpoint::gemini("/v1beta/models?pageSize=1"))
                .header("x-goog-api-key", key)
                .call()
                .map_err(|e| format!("Couldn't reach Google AI Studio: {e}"))?;
            let status = resp.status().as_u16();
            let body: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
            if status == 400 || status == 401 || status == 403 {
                let msg = body
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("Google AI Studio rejected that API key.");
                return Err(format!("Google AI Studio rejected that key: {msg}"));
            }
            if !(200..300).contains(&status) {
                return Err(format!("Google AI Studio returned HTTP {status}."));
            }
            Ok(KeyCheckInfo {
                detail: "Key verified · Nano Banana 3, Veo 3.1, voices & music ready".to_string(),
                limit_remaining_usd: None,
                balance_usd: None,
            })
        }
        MediaProviderId::Fal => {
            // Free read-only model list check; never creates a paid job.
            let resp = agent
                .get(endpoint::fal_api("/v1/models?limit=1"))
                .header("Authorization", &format!("Key {key}"))
                .call()
                .map_err(|e| format!("Couldn't reach fal.ai: {e}"))?;
            let status = resp.status().as_u16();
            if status == 401 || status == 403 {
                return Err(
                    "fal.ai rejected that API key. Double-check it and try again.".to_string(),
                );
            }
            if (200..300).contains(&status) {
                return Ok(KeyCheckInfo {
                    detail: "Key verified · FLUX, Kling, Wan, Veo & ElevenLabs ready".to_string(),
                    limit_remaining_usd: None,
                    balance_usd: None,
                });
            }
            // Fallback format sanity check if fal's catalog endpoint returns 404/405 in future.
            if key.contains(':') && key.len() >= 20 {
                Ok(KeyCheckInfo {
                    detail: "Key saved (fal.ai catalog check unavailable)".to_string(),
                    limit_remaining_usd: None,
                    balance_usd: None,
                })
            } else {
                Err(format!(
                    "fal.ai returned HTTP {status}. Expected a fal.ai key (key_id:key_secret)."
                ))
            }
        }
        MediaProviderId::Antigravity | MediaProviderId::Codex => {
            Err(format!("{} does not use an API key.", provider.label()))
        }
    }
}

/// Detection state for an official subscription CLI worker (`agy` or `codex`).
#[derive(Clone, Debug)]
pub struct WorkerProbe {
    pub binary_path: Option<PathBuf>,
    pub version: Option<String>,
    pub signed_in_hint: bool,
    pub detail: String,
}

fn find_binary(names: &[&str], extra_paths: &[PathBuf]) -> Option<PathBuf> {
    for candidate in extra_paths {
        if candidate.is_file() {
            return Some(candidate.clone());
        }
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let full = dir.join(name);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// What a worker prints for `--version`, within the time a probe gets.
fn worker_version(binary: &Path) -> Option<String> {
    let mut command = Command::new(binary);
    command.arg("--version");
    let finished =
        crate::managed_tools::run::output_within(command, crate::managed_tools::run::PROBE_TIMEOUT)
            .ok()
            .filter(|finished| finished.status.success())?;
    let text = finished.stdout.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The program a debug build runs in Codex's place (`providers/endpoint.rs`).
fn stand_in_codex() -> WorkerProbe {
    let binary_path = std::env::var_os("GHOSTEX_MEDIA_STAND_IN_CODEX")
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    WorkerProbe {
        detail: if binary_path.is_some() {
            "codex-cli installed · ready for pictures and sound".to_string()
        } else {
            "codex CLI not found on this computer".to_string()
        },
        signed_in_hint: binary_path.is_some(),
        binary_path,
        version: None,
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Where the program of a plan is installed. It isn't started.
fn worker_binary(provider: MediaProviderId) -> Option<PathBuf> {
    let home = home_dir();
    match provider {
        MediaProviderId::Antigravity => {
            let mut extra = Vec::new();
            if let Some(h) = &home {
                extra.push(h.join(".local/bin/agy"));
                extra.push(h.join(".antigravity/bin/agy"));
            }
            extra.push(PathBuf::from("/usr/local/bin/agy"));
            extra.push(PathBuf::from("/opt/homebrew/bin/agy"));
            find_binary(&["agy", "agy.exe"], &extra)
        }
        MediaProviderId::Codex => {
            // Beside a stand-in for the paid APIs, the user's own Codex must not run either.
            if super::providers::endpoint::stand_in().is_some() {
                return stand_in_codex().binary_path;
            }
            let mut extra = Vec::new();
            if let Some(h) = &home {
                extra.push(h.join(".local/bin/codex"));
                extra.push(h.join(".npm-global/bin/codex"));
            }
            extra.push(PathBuf::from("/usr/bin/codex"));
            extra.push(PathBuf::from("/usr/local/bin/codex"));
            extra.push(PathBuf::from("/opt/homebrew/bin/codex"));
            find_binary(&["codex", "codex.exe"], &extra)
        }
        _ => None,
    }
}

pub fn probe_worker(provider: MediaProviderId) -> WorkerProbe {
    let home = home_dir();
    match provider {
        MediaProviderId::Antigravity => {
            let binary_path = worker_binary(provider);
            let version = binary_path.as_ref().and_then(|bin| worker_version(bin));
            let signed_in_hint = home.as_ref().is_some_and(|h| {
                h.join(".gemini/antigravity-cli").exists() || h.join(".antigravity").exists()
            });
            let detail = match (&binary_path, &version, signed_in_hint) {
                (Some(_), Some(ver), true) => {
                    format!("{ver} installed · ready via built-in Nano Banana")
                }
                (Some(_), None, true) => {
                    "agy installed · ready via built-in Nano Banana".to_string()
                }
                (Some(_), _, false) => {
                    "agy installed · run `agy login` if not yet signed in".to_string()
                }
                (None, _, _) => "agy CLI not found on this computer".to_string(),
            };
            WorkerProbe {
                binary_path,
                version,
                signed_in_hint,
                detail,
            }
        }
        MediaProviderId::Codex => {
            // Beside a stand-in for the paid APIs, the user's own Codex must not run either.
            if super::providers::endpoint::stand_in().is_some() {
                return stand_in_codex();
            }
            let binary_path = worker_binary(provider);
            let version = binary_path.as_ref().and_then(|bin| worker_version(bin));
            let signed_in_hint = home.as_ref().is_some_and(|h| {
                h.join(".codex/auth.json").is_file() || h.join(".codex/config.toml").is_file()
            });
            let detail = match (&binary_path, &version, signed_in_hint) {
                (Some(_), Some(ver), true) => {
                    format!("{ver} installed · ready for pictures and sound")
                }
                (Some(_), None, true) => {
                    "codex installed · ready for pictures and sound".to_string()
                }
                (Some(_), _, false) => {
                    "codex installed · sign in with `codex login` first".to_string()
                }
                (None, _, _) => "codex CLI not found on this computer".to_string(),
            };
            WorkerProbe {
                binary_path,
                version,
                signed_in_hint,
                detail,
            }
        }
        _ => WorkerProbe {
            binary_path: None,
            version: None,
            signed_in_hint: false,
            detail: String::new(),
        },
    }
}

/// Whether `provider` can actually run on this computer right now.
pub fn provider_ready(
    paths: &GxserverPaths,
    config: &MediaConfig,
    provider: MediaProviderId,
) -> bool {
    if provider.is_direct_api() {
        has_saved_key(paths, provider)
    } else {
        config.worker_enabled(provider) && probe_worker(provider).binary_path.is_some()
    }
}

/// Which services have a key saved and which plans are installed, and nothing else about them: no key
/// is opened, so one that can't be read any more counts as saved, and no program is started.
pub(super) fn saved_list(paths: &GxserverPaths, config: &MediaConfig) -> Vec<Value> {
    MediaProviderId::ALL
        .into_iter()
        .map(|provider| {
            let api = provider.is_direct_api();
            json!({
                "id": provider.id(),
                "mode": if api { "api" } else { "worker" },
                "configured": if api {
                    has_saved_key(paths, provider)
                } else {
                    worker_binary(provider).is_some()
                },
                "enabled": api || config.worker_enabled(provider),
            })
        })
        .collect()
}

/// Summary JSON for Settings & CLI (`providers` array in `/api/readMediaGen`).
pub fn provider_status_list(paths: &GxserverPaths, config: &MediaConfig) -> Vec<Value> {
    MediaProviderId::ALL
        .into_iter()
        .map(|provider| {
            let kinds: Vec<&str> = super::types::MediaKind::ALL
                .into_iter()
                .filter(|k| provider.supports(*k))
                .map(|k| k.id())
                .collect();
            if provider.is_direct_api() {
                let reference = key_reference(paths, provider);
                let has_sealed = sealed_path(paths, provider).is_file();
                let configured = reference.is_some() || has_sealed;
                let unreadable = if reference.is_none() && has_sealed {
                    matches!(
                        fs::read_to_string(sealed_path(paths, provider))
                            .ok()
                            .map(|s| vault::unseal(paths, s.trim())),
                        Some(Err(UnsealError::Unreadable))
                    )
                } else {
                    false
                };
                let status = if unreadable {
                    "unreadable"
                } else if configured {
                    "connected"
                } else {
                    "notConfigured"
                };
                let detail = if unreadable {
                    "Saved key can't be read anymore. Paste it again.".to_string()
                } else if let Some(ref r) = reference {
                    format!("1Password reference ({})", r.reference)
                } else if configured {
                    "API key saved in Ghostex Vault".to_string()
                } else if provider == MediaProviderId::Gemini {
                    "Not set · Paste an AI Studio key (uses monthly Google AI Pro/Ultra credits or paid tier)".to_string()
                } else {
                    "Not set · Paste an API key or 1Password op:// reference".to_string()
                };
                json!({
                    "id": provider.id(),
                    "label": provider.label(),
                    "mode": "api",
                    "modeLabel": provider.mode_label(),
                    "costBadge": provider.cost_badge(),
                    "summary": provider.summary(),
                    "kinds": kinds,
                    "configured": configured && !unreadable,
                    "ready": configured && !unreadable,
                    "unreadable": unreadable,
                    "reference": reference.map(|r| r.reference),
                    "status": status,
                    "detail": detail,
                    "enabled": true,
                })
            } else {
                let probe = probe_worker(provider);
                let enabled = config.worker_enabled(provider);
                let installed = probe.binary_path.is_some();
                let ready = enabled && installed;
                let status = if !installed {
                    "notInstalled"
                } else if !enabled {
                    "disabled"
                } else {
                    "connected"
                };
                json!({
                    "id": provider.id(),
                    "label": provider.label(),
                    "mode": "worker",
                    "modeLabel": provider.mode_label(),
                    "costBadge": provider.cost_badge(),
                    "summary": provider.summary(),
                    "kinds": kinds,
                    "configured": installed,
                    "ready": ready,
                    "unreadable": false,
                    "status": status,
                    "detail": probe.detail,
                    "version": probe.version,
                    "enabled": enabled,
                })
            }
        })
        .collect()
}
