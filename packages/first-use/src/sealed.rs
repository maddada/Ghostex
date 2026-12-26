//! A part's record in the app's sealed `on-demand-resources.json`.

use std::path::Path;

use serde_json::Value;

use crate::signature::{self, Refused, Signed};
use crate::Part;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedPart {
    pub name: String,
    pub version: String,
    pub platform: String,
    pub url: String,
    pub asset_name: String,
    pub sha256: String,
    pub size_bytes: u64,
    signature: Option<String>,
}

/// One path segment that can't leave its folder.
fn plain(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('.')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

impl SealedPart {
    /// What the release sealed for `part` here, or `None` when it sealed none.
    pub(crate) fn read(manifest: &Path, part: &Part) -> Option<Self> {
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(manifest).ok()?).ok()?;
        let platform = part.platform();
        let component = manifest.get("components")?.get(&part.name)?;
        let text = |value: &Value, key: &str| Some(value.get(key)?.as_str()?.to_string());
        let version = text(component, "componentVersion")?;
        let tag = text(component, "downloadTag")?;
        let repo = text(component, "githubRepo").or_else(|| text(&manifest, "githubRepo"))?;
        let asset = component.get("platforms")?.get(&platform)?;
        let asset_name = text(asset, "assetName")?;
        let sha256 = text(asset, "sha256")?.to_ascii_lowercase();
        let (owner, repo_name) = repo.split_once('/')?;
        if ![&version, &tag, &asset_name]
            .into_iter()
            .all(|value| plain(value))
            || !plain(owner)
            || !plain(repo_name)
            || sha256.len() != 64
        {
            return None;
        }
        let base =
            base_url().unwrap_or_else(|| format!("https://github.com/{repo}/releases/download"));
        Some(Self {
            name: part.name.clone(),
            url: format!("{}/{tag}/{asset_name}", base.trim_end_matches('/')),
            size_bytes: asset.get("sizeBytes")?.as_u64()?,
            signature: text(asset, "signature"),
            version,
            platform,
            asset_name,
            sha256,
        })
    }

    /// Ghostex's signature on this archive. A release build refuses an unsigned one; a development
    /// build lets one through (local test manifests carry none), but never a wrong signature.
    pub(crate) fn check_signature(&self) -> Result<(), Refused> {
        let result = signature::check(&Signed {
            name: &self.name,
            version: &self.version,
            platform: &self.platform,
            asset_name: &self.asset_name,
            sha256: &self.sha256,
            size_bytes: self.size_bytes,
            signature: self.signature.as_deref(),
        });
        match result {
            Err(Refused::Unsigned) if cfg!(debug_assertions) => Ok(()),
            other => other,
        }
    }
}

/// `GHOSTEX_ON_DEMAND_BASE_URL`, where a tester serves a build-only release's archives: any address
/// in a debug build, only an https one in a release build. What it serves is still checked.
fn base_url() -> Option<String> {
    let base = std::env::var("GHOSTEX_ON_DEMAND_BASE_URL").ok()?;
    (cfg!(debug_assertions) || base.starts_with("https://")).then_some(base)
}
