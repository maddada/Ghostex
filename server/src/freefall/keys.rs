//! Freefall's API keys: Anthropic, Gemini and OpenRouter keys sealed in gxserver's vault (or a
//! 1Password `op://` reference, read each time the brain starts), never in the settings file. The
//! OpenAI key is the Voice agent's (server/src/voice_agent/keys.rs), so a key saved there works
//! here too; a Voice agent that uses the ChatGPT sign-in gives Freefall no OpenAI key.
//!
//! CDXC:Freefall 2026-12-15 DECISION: User (W517 brief): anything that needs a key goes through Ghostex's existing secrets, never plain text in settings.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::paths::GxserverPaths;
use crate::secret_providers::SecretReference;
use crate::vault::{self, UnsealError};

/// A key Freefall keeps itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Vendor {
    Anthropic,
    Gemini,
    OpenRouter,
}

impl Vendor {
    pub(super) const ALL: [Vendor; 3] = [Vendor::Anthropic, Vendor::Gemini, Vendor::OpenRouter];

    pub(super) fn id(self) -> &'static str {
        match self {
            Vendor::Anthropic => "anthropic",
            Vendor::Gemini => "gemini",
            Vendor::OpenRouter => "openrouter",
        }
    }

    pub(super) fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|vendor| vendor.id() == id)
    }

    /// The variable the brain reads the key from (Freefall's `.env.example`).
    pub(super) fn env_name(self) -> &'static str {
        match self {
            Vendor::Anthropic => "ANTHROPIC_API_KEY",
            Vendor::Gemini => "GEMINI_API_KEY",
            Vendor::OpenRouter => "OPENROUTER_API_KEY",
        }
    }
}

fn folder(paths: &GxserverPaths) -> PathBuf {
    paths.auth_dir.join("freefall")
}

fn sealed_path(paths: &GxserverPaths, vendor: Vendor) -> PathBuf {
    folder(paths).join(format!("{}.sealed", vendor.id()))
}

fn reference_path(paths: &GxserverPaths, vendor: Vendor) -> PathBuf {
    folder(paths).join(format!("{}.ref.json", vendor.id()))
}

fn remove_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("Couldn't remove the old key: {error}"))
        }
        _ => Ok(()),
    }
}

/// Writes `body` to `path` through an owner-only temporary file renamed over it.
fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("tmp");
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
        file.write_all(body)?;
        file.sync_all()?;
    }
    fs::rename(&temp, path)
}

fn reference(paths: &GxserverPaths, vendor: Vendor) -> Option<SecretReference> {
    let text = fs::read_to_string(reference_path(paths, vendor)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Seals and saves `key`, or removes the key when `None`.
pub(super) fn write_key(
    paths: &GxserverPaths,
    vendor: Vendor,
    key: Option<&str>,
) -> Result<(), String> {
    remove_if_present(&reference_path(paths, vendor))?;
    let path = sealed_path(paths, vendor);
    let Some(key) = key else {
        return remove_if_present(&path);
    };
    let sealed = vault::seal(paths, key)?;
    write_private(&path, sealed.as_bytes())
        .map_err(|error| format!("Couldn't save the key: {error}"))
}

/// Points the key at a 1Password reference, dropping any sealed copy.
pub(super) fn write_reference(
    paths: &GxserverPaths,
    vendor: Vendor,
    reference: &SecretReference,
) -> Result<(), String> {
    let body = serde_json::to_vec(reference)
        .map_err(|_| "Couldn't save the 1Password reference.".to_string())?;
    write_private(&reference_path(paths, vendor), &body)
        .map_err(|error| format!("Couldn't save the 1Password reference: {error}"))?;
    remove_if_present(&sealed_path(paths, vendor))
}

/// The saved key, unsealed or read through 1Password; `None` when none is saved. Blocking.
pub(super) fn read_key(paths: &GxserverPaths, vendor: Vendor) -> Result<Option<String>, String> {
    if let Some(reference) = reference(paths, vendor) {
        return crate::secret_providers::resolve(paths, &reference)
            .map(|key| Some(key.trim().to_string()));
    }
    match fs::read_to_string(sealed_path(paths, vendor)) {
        Ok(sealed) => match vault::unseal(paths, sealed.trim()) {
            Ok(key) => Ok(Some(key)),
            Err(UnsealError::Unreadable) => Err(
                "A saved Freefall key can't be read anymore. Paste it again in Settings > Extensions > Freefall."
                    .to_string(),
            ),
            Err(UnsealError::Vault(message)) => Err(message),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Couldn't read a saved Freefall key: {error}")),
    }
}

/// What Settings shows about one key: saved or not, and the 1Password reference when it is one.
/// Never the key, and never a 1Password read (that may ask to unlock).
pub(super) fn key_view(paths: &GxserverPaths, vendor: Vendor) -> Value {
    if let Some(reference) = reference(paths, vendor) {
        return json!({"configured": true, "reference": reference.reference});
    }
    let configured = sealed_path(paths, vendor).is_file();
    json!({"configured": configured, "reference": Value::Null})
}

/// Every key the brain gets as its environment: the vendor keys that are saved, and the Voice
/// agent's OpenAI key. Keys that can't be read are left out and their errors returned, so a
/// broken Gemini key doesn't keep an OpenRouter model from working.
pub(super) fn brain_keys(paths: &GxserverPaths) -> (Vec<(&'static str, String)>, Vec<String>) {
    let mut keys = Vec::new();
    let mut problems = Vec::new();
    for vendor in Vendor::ALL {
        match read_key(paths, vendor) {
            Ok(Some(key)) if !key.is_empty() => keys.push((vendor.env_name(), key)),
            Ok(_) => {}
            Err(message) => problems.push(message),
        }
    }
    match crate::voice_agent::openai_api_key(paths) {
        Ok(Some(key)) if !key.is_empty() => keys.push(("OPENAI_API_KEY", key)),
        Ok(_) => {}
        Err(message) => problems.push(message),
    }
    (keys, problems)
}
