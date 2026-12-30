//! Windows Velopack feed, checksum, `.nuspec`, and zip-entry verification (W1559).
//!
//! Compiled on all platforms so unit tests run in Linux CI as well.

#![allow(dead_code)] // Used on Windows at runtime and on all platforms in unit tests.

use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest as _, Sha256};

/// Hard upper bound for a Ghostex Windows full `.nupkg` (real packages are ~120–200 MB).
pub(crate) const MAX_NUPKG_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Exact Common Name (`CN=`) of Ghostex's Certum code-signing certificate (`docs/code-signing.md`),
/// checked alongside Authenticode `Status == Valid` and a valid RFC 3161 timestamp.
pub(crate) const WINDOWS_PUBLISHER_CN: &str = "Open Source Developer Mohamad Yahia Youssef";

/// Core binaries inside `lib/app/` that must exist in the verified set (in addition, every `.exe`,
/// `.dll`, and `.node` outside `code-server/` is Authenticode-verified, matching
/// `tooling/release-gpui/certum-verify-package.ps1`).
pub(crate) const WINDOWS_REQUIRED_SIGNED_BINARIES: &[&str] = &[
    "Ghostex.exe",
    "ghostex-gpui-runtime.exe",
    "ghostex-gpui-cef-helper.exe",
    "resources/native/gxserver.exe",
    "resources/native/wmx.exe",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowsReleaseAsset {
    pub(crate) version: String,
    pub(crate) file_name: String,
    pub(crate) sha256: String,
    pub(crate) sha1: String,
    pub(crate) size: u64,
}

/// Velopack channel for a Windows Rust target architecture.
pub(crate) fn windows_channel(rust_arch: &str) -> Option<&'static str> {
    match rust_arch {
        "x86_64" => Some("win-x64-stable"),
        "aarch64" => Some("win-arm64-stable"),
        _ => None,
    }
}

/// Official full `.nupkg` asset filename for `version` and `channel`.
pub(crate) fn windows_full_nupkg_name(version: &str, channel: &str) -> Option<String> {
    super::parse_plain_version(version)?;
    Some(format!("Ghostex-{version}-{channel}-full.nupkg"))
}

/// Parses a Velopack `releases.<channel>.json` feed and extracts the strictly validated `Full`
/// package entry for `target_version`.
pub(crate) fn parse_windows_feed_asset(
    feed_text: &str,
    target_version: &str,
    channel: &str,
) -> Result<WindowsReleaseAsset, String> {
    let expected_name = windows_full_nupkg_name(target_version, channel)
        .ok_or_else(|| format!("Invalid target version {target_version}."))?;
    let feed: serde_json::Value = serde_json::from_str(feed_text)
        .map_err(|error| format!("Windows release feed is unreadable: {error}"))?;
    let assets = feed
        .get("Assets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Windows release feed has no Assets array.".to_string())?;
    let entry = assets
        .iter()
        .find(|asset| {
            asset
                .get("PackageId")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| id == "Ghostex")
                && asset
                    .get("Version")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|ver| ver == target_version)
                && asset
                    .get("Type")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("full"))
                && asset
                    .get("FileName")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|name| name == expected_name)
        })
        .ok_or_else(|| {
            format!("Windows release feed has no full package entry for {target_version}.")
        })?;
    let sha256 = entry
        .get("SHA256")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|hash| is_hex_of_len(hash, 64))
        .ok_or_else(|| format!("Windows release feed has invalid SHA256 for {target_version}."))?
        .to_ascii_lowercase();
    let sha1 = entry
        .get("SHA1")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|hash| is_hex_of_len(hash, 40))
        .ok_or_else(|| format!("Windows release feed has invalid SHA1 for {target_version}."))?
        .to_ascii_lowercase();
    let size = entry
        .get("Size")
        .and_then(serde_json::Value::as_u64)
        .filter(|size| *size > 0 && *size <= MAX_NUPKG_BYTES)
        .ok_or_else(|| format!("Windows release feed has invalid size for {target_version}."))?;
    Ok(WindowsReleaseAsset {
        version: target_version.to_string(),
        file_name: expected_name,
        sha256,
        sha1,
        size,
    })
}

/// Parses all valid `Full` entries from a Velopack feed (used to populate sizes in the catalog).
pub(crate) fn parse_all_windows_feed_assets(
    feed_text: &str,
    channel: &str,
) -> Vec<WindowsReleaseAsset> {
    let Ok(feed) = serde_json::from_str::<serde_json::Value>(feed_text) else {
        return Vec::new();
    };
    let Some(assets) = feed.get("Assets").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for asset in assets {
        let Some(version) = asset.get("Version").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if super::parse_plain_version(version).is_none() {
            continue;
        }
        let Some(expected_name) = windows_full_nupkg_name(version, channel) else {
            continue;
        };
        let is_match = asset
            .get("PackageId")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| id == "Ghostex")
            && asset
                .get("Type")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|kind| kind.eq_ignore_ascii_case("full"))
            && asset
                .get("FileName")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|name| name == expected_name);
        if !is_match {
            continue;
        }
        let Some(sha256) = asset
            .get("SHA256")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|hash| is_hex_of_len(hash, 64))
        else {
            continue;
        };
        let Some(sha1) = asset
            .get("SHA1")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|hash| is_hex_of_len(hash, 40))
        else {
            continue;
        };
        let Some(size) = asset
            .get("Size")
            .and_then(serde_json::Value::as_u64)
            .filter(|size| *size > 0 && *size <= MAX_NUPKG_BYTES)
        else {
            continue;
        };
        out.push(WindowsReleaseAsset {
            version: version.to_string(),
            file_name: expected_name,
            sha256: sha256.to_ascii_lowercase(),
            sha1: sha1.to_ascii_lowercase(),
            size,
        });
    }
    out
}

/// Streams `path` to verify exact byte length and SHA-256 digest against the release feed.
pub(crate) fn verify_nupkg_file_checksum(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<(), String> {
    if !is_hex_of_len(expected_sha256, 64) {
        return Err("Expected SHA-256 checksum is invalid.".to_string());
    }
    let mut file = File::open(path)
        .map_err(|error| format!("Could not open downloaded Windows package: {error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Could not read downloaded Windows package: {error}"))?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > MAX_NUPKG_BYTES {
            return Err("Downloaded Windows package exceeds maximum allowed size.".to_string());
        }
        hasher.update(&buffer[..read]);
    }
    if total != expected_size {
        return Err(format!(
            "Downloaded Windows package size mismatch (got {total} bytes, expected {expected_size})."
        ));
    }
    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(
            "Downloaded Windows package SHA-256 checksum does not match the release feed."
                .to_string(),
        );
    }
    Ok(())
}

/// Validates that a `.nuspec` or `sq.version` XML file inside the `.nupkg` identifies
/// `<id>Ghostex</id>` and `<version>{expected_version}</version>`.
pub(crate) fn validate_nuspec_xml(xml: &str, expected_version: &str) -> Result<(), String> {
    let id = extract_xml_tag(xml, "id")
        .ok_or_else(|| "Windows package manifest is missing <id>.".to_string())?;
    if id.trim() != "Ghostex" {
        return Err(format!(
            "Windows package manifest has unexpected id '{id}'."
        ));
    }
    let version = extract_xml_tag(xml, "version")
        .ok_or_else(|| "Windows package manifest is missing <version>.".to_string())?;
    if version.trim() != expected_version {
        return Err(format!(
            "Windows package version '{version}' does not match chosen version '{expected_version}'."
        ));
    }
    Ok(())
}

/// Maps a `.nupkg` ZIP entry name under `lib/app/` to a safe relative destination path inside
/// `current/`, rejecting traversal and skipping Velopack root-only stubs.
pub(crate) fn safe_nupkg_app_relative_path(entry_name: &str) -> Option<PathBuf> {
    if entry_name.contains('\0') || entry_name.contains('\\') {
        return None;
    }
    let rest = entry_name.strip_prefix("lib/app/")?;
    if rest.is_empty() || rest.ends_with('/') {
        return None;
    }
    let mut relative = PathBuf::new();
    for segment in rest.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." || segment.contains(':') {
            return None;
        }
        relative.push(segment);
    }
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    // Velopack places Squirrel.exe and *_ExecutionStub.exe in the parent folder, not inside current/.
    if relative.components().count() == 1
        && let Some(file_name) = relative.file_name().and_then(|name| name.to_str())
        && (file_name.eq_ignore_ascii_case("Squirrel.exe")
            || file_name
                .to_ascii_lowercase()
                .ends_with("_executionstub.exe"))
    {
        return None;
    }
    Some(relative)
}

fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

fn is_hex_of_len(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SHA256: &str = "a861897d5733d159b79adf3ea5cd674f9576675f54712e4972e45cd2dcce8c60";
    const SAMPLE_SHA1: &str = "d113b50d07e7002a9f25384d20f5037cb8de1948";

    #[test]
    fn parses_strict_windows_full_asset_and_rejects_mismatches() {
        let feed = serde_json::json!({
            "Assets": [
                {
                    "PackageId": "Ghostex",
                    "Version": "15.0.2",
                    "Type": "Delta",
                    "FileName": "Ghostex-15.0.2-win-x64-stable-delta.nupkg",
                    "SHA1": SAMPLE_SHA1,
                    "SHA256": SAMPLE_SHA256,
                    "Size": 75018704
                },
                {
                    "PackageId": "Ghostex",
                    "Version": "15.0.2",
                    "Type": "Full",
                    "FileName": "Ghostex-15.0.2-win-x64-stable-full.nupkg",
                    "SHA1": SAMPLE_SHA1.to_ascii_uppercase(),
                    "SHA256": SAMPLE_SHA256.to_ascii_uppercase(),
                    "Size": 148235646
                }
            ]
        })
        .to_string();

        let asset = parse_windows_feed_asset(&feed, "15.0.2", "win-x64-stable").unwrap();
        assert_eq!(asset.version, "15.0.2");
        assert_eq!(asset.size, 148235646);
        assert_eq!(asset.sha256, SAMPLE_SHA256);

        // Wrong channel / missing version is rejected.
        assert!(parse_windows_feed_asset(&feed, "15.0.2", "win-arm64-stable").is_err());
        assert!(parse_windows_feed_asset(&feed, "15.0.1", "win-x64-stable").is_err());

        // Bad SHA256 is rejected.
        let bad = feed.replace(&SAMPLE_SHA256.to_ascii_uppercase(), "not-a-hash");
        assert!(parse_windows_feed_asset(&bad, "15.0.2", "win-x64-stable").is_err());
    }

    #[test]
    fn checksum_verification_passes_exact_and_rejects_corruption() {
        let dir = std::env::temp_dir().join(format!("ghostex-win-verify-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("test.nupkg");
        let bytes = b"ghostex windows nupkg test bytes";
        std::fs::write(&file, bytes).unwrap();
        let expected_sha = hex::encode(Sha256::digest(bytes));

        verify_nupkg_file_checksum(&file, bytes.len() as u64, &expected_sha).unwrap();
        assert!(verify_nupkg_file_checksum(&file, bytes.len() as u64 + 1, &expected_sha).is_err());
        assert!(verify_nupkg_file_checksum(&file, bytes.len() as u64, SAMPLE_SHA256).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nuspec_and_zip_paths_reject_mismatches_and_traversal() {
        let nuspec = r#"<?xml version="1.0"?><package><metadata><id>Ghostex</id><version>15.0.2</version></metadata></package>"#;
        validate_nuspec_xml(nuspec, "15.0.2").unwrap();
        assert!(validate_nuspec_xml(nuspec, "14.3.0").is_err());
        assert!(validate_nuspec_xml(&nuspec.replace("Ghostex", "Evil"), "15.0.2").is_err());

        assert_eq!(
            safe_nupkg_app_relative_path("lib/app/Ghostex.exe"),
            Some(PathBuf::from("Ghostex.exe"))
        );
        assert_eq!(
            safe_nupkg_app_relative_path("lib/app/resources/native/gxserver.exe"),
            Some(PathBuf::from("resources/native/gxserver.exe"))
        );
        assert_eq!(safe_nupkg_app_relative_path("lib/app/Squirrel.exe"), None);
        assert_eq!(
            safe_nupkg_app_relative_path("lib/app/Ghostex_ExecutionStub.exe"),
            None
        );
        assert_eq!(safe_nupkg_app_relative_path("lib/app/../evil.exe"), None);
        assert_eq!(safe_nupkg_app_relative_path("lib/app/a\\b.exe"), None);
        assert_eq!(safe_nupkg_app_relative_path("lib/app/C:/evil.exe"), None);
        assert_eq!(safe_nupkg_app_relative_path("Ghostex.nuspec"), None);
    }
}
