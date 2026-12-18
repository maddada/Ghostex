//! The on-demand components gxserver downloads itself (Collab, and the Easy Connect helper on
//! Linux): where the release sealed them, where they are installed, and the checked download.
//!
//! The release seals each component's version and per-platform archive (name, SHA-256, size)
//! into the app's `on-demand-resources.json` (`components.<name>`, written by
//! tooling/release-gpui/on-demand-manifest.mjs) and publishes the archive to the components
//! repository. A component is downloaded only when the owner turns it on here, into
//! `<components>/<name>/<component version>/<platform>/`. The archive is checked against the size
//! and SHA-256 the release sealed before anything is unpacked, unpacked into a staging folder,
//! checked by its caller to hold what it should, and only then moved into place, so a broken
//! download never leaves a half-installed component.
//!
//! Then Ghostex's Ed25519 signature on the archive, sealed beside its SHA-256
//! (packages/gx-protocol/src/component_signing.rs), is checked against the public key built into
//! gxserver before anything is unpacked; a release build refuses an unsigned archive.
//!
//! The desktop's component store (apps/desktop/src/component_store/) does the same for the Code
//! editor's code-server and CEF, which the desktop app runs.

mod failure;
pub(crate) mod proxy;

pub(crate) use failure::{reason_for_request, DownloadError, DownloadFailureReason};

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// One sealed component for this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SealedComponent {
    pub(crate) name: String,
    pub(crate) component_version: String,
    /// `<os>-<arch>`, as the manifest names it.
    pub(crate) platform: String,
    pub(crate) url: String,
    pub(crate) asset_name: String,
    pub(crate) sha256: String,
    pub(crate) size_bytes: u64,
    /// Ghostex's signature (base64 Ed25519) over the archive's statement; `None` when the release
    /// sealed none (refused by a release build).
    pub(crate) signature: Option<String>,
}

/// The component store: `GHOSTEX_COMPONENT_STORE_DIR` when set (as the desktop's component store
/// reads it), else the data folder's `components`.
pub(crate) fn store_root() -> PathBuf {
    std::env::var_os("GHOSTEX_COMPONENT_STORE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            ghostex_paths::GhostexPaths::resolve()
                .data_dir
                .join("components")
        })
}

/// One component's folder in the store.
pub(crate) fn component_root(name: &str) -> PathBuf {
    store_root().join(name)
}

/// `<os>-<arch>`, the platform folder and asset suffix the component store names.
pub(crate) fn platform_dir() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    format!("{os}-{arch}")
}

/// The first of `names` beside or above gxserver's own executable (macOS keeps the app's files in
/// `Contents/Resources/Web/`, above `Web/gxserver/GhostexServer.app`; Linux and Windows beside the
/// app under `resources/`).
fn find_above_executable(name: &str) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let executable = std::fs::canonicalize(&executable).unwrap_or(executable);
    executable.ancestors().skip(1).take(7).find_map(|dir| {
        [
            name.to_string(),
            format!("Web/{name}"),
            format!("resources/{name}"),
            format!("resources/Web/{name}"),
        ]
        .iter()
        .map(|candidate| dir.join(candidate))
        .find(|candidate| candidate.is_file())
    })
}

/// The app's sealed `on-demand-resources.json`: the first one beside or above gxserver's own
/// executable, or (debug builds only, for tests) `GHOSTEX_ON_DEMAND_MANIFEST`.
///
/// CDXC:RemotePairing 2026-12-03 WHY: a release build reads only the manifest its package
/// sealed. Pointing it at another manifest could pick an older archive Ghostex once signed.
pub(crate) fn manifest_path() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        if let Some(path) = std::env::var_os("GHOSTEX_ON_DEMAND_MANIFEST") {
            let path = PathBuf::from(path);
            return path.is_file().then_some(path);
        }
    }
    find_above_executable("on-demand-resources.json")
}

/// Whether this package's sealed manifest is a Linux desktop release's: it seals the desktop's
/// CEF for this platform. Such a release always seals the Easy Connect helper too, so a missing or
/// unreadable `tailcat` entry there is a broken package, never a reason to build the helper.
pub(crate) fn manifest_is_linux_desktop_release() -> bool {
    let Some(path) = manifest_path() else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return true;
    };
    let Ok(manifest) = serde_json::from_str::<Value>(&text) else {
        return true;
    };
    manifest
        .pointer(&format!("/components/cef/platforms/{}", platform_dir()))
        .is_some()
}

/// CDXC:Collab 2026-11-09 DECISION:
/// User, on a local build's Collab card ("This build of Ghostex has no Collab component."): "can't
/// install this?". A local build (`cargo xtask rebuild`) seals no `on-demand-resources.json` (one
/// would turn the desktop's bundled code-server into a download), so it carries the components
/// the latest release sealed instead: `released-components.json`, copied from
/// tooling/collab/released-components.json by apps/desktop/scripts/build-macos-app.sh. Its entries
/// are the release's own (download tag, size, SHA-256 and Ghostex's signature), so the download is
/// checked exactly as a release build checks it. A release build never carries the file and reads
/// its sealed manifest first.
///
/// CDXC:Storage 2026-12-19 WHY: the user could not find Storage on a local build: with no sealed
/// scanner, Settings and the rail had nothing to install. The file carries the released `storage`
/// scanner too, and apps/desktop/scripts/build-linux-app.sh stages it in Linux local builds.
fn released_manifest_path() -> Option<PathBuf> {
    find_above_executable("released-components.json")
}

fn sealed_from(path: Option<PathBuf>, name: &str, platform: &str) -> Option<SealedComponent> {
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(path?).ok()?).ok()?;
    sealed_in(&manifest, name, platform)
}

/// The sealed component `name` for this platform: the app's sealed manifest, else (a local build)
/// the released component it carries, or `None` when it has neither (an app released before it).
pub(crate) fn sealed(name: &str) -> Option<SealedComponent> {
    sealed_on(name, &platform_dir())
}

/// The platform of a component that is the same everywhere (a language file).
pub(crate) const ANY_PLATFORM: &str = "any";

/// [`sealed`] for `platform` (`<os>-<arch>`, or [`ANY_PLATFORM`]).
pub(crate) fn sealed_on(name: &str, platform: &str) -> Option<SealedComponent> {
    sealed_from(manifest_path(), name, platform)
        .or_else(|| sealed_from(released_manifest_path(), name, platform))
}

/// The first `name` beside or above gxserver's own executable (see [`manifest_path`]).
pub(crate) fn file_above_executable(name: &str) -> Option<PathBuf> {
    find_above_executable(name)
}

pub(crate) fn sealed_in(manifest: &Value, name: &str, platform: &str) -> Option<SealedComponent> {
    let component = manifest.pointer(&format!("/components/{name}"))?;
    let component_version = component.get("componentVersion")?.as_str()?.to_string();
    let tag = component.get("downloadTag")?.as_str()?.to_string();
    let repo = component
        .get("githubRepo")
        .or_else(|| manifest.get("githubRepo"))?
        .as_str()?
        .to_string();
    let platform_name = platform.to_string();
    let platform = component.pointer(&format!("/platforms/{platform}"))?;
    let asset_name = platform.get("assetName")?.as_str()?.to_string();
    let sha256 = platform.get("sha256")?.as_str()?.to_ascii_lowercase();
    let size_bytes = platform.get("sizeBytes")?.as_u64()?;
    let signature = platform
        .get("signature")
        .and_then(Value::as_str)
        .map(str::to_string);
    let safe = |text: &str| !text.is_empty() && !text.contains(['/', '\\']) && !text.contains("..");
    if !safe(&component_version) || !safe(&asset_name) || !safe(&tag) || sha256.len() != 64 {
        return None;
    }
    let repo_part = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
            })
    };
    if !repo
        .split_once('/')
        .is_some_and(|(owner, name)| repo_part(owner) && repo_part(name))
    {
        return None;
    }
    let base = download_base_url()
        .unwrap_or_else(|| format!("https://github.com/{repo}/releases/download"));
    Some(SealedComponent {
        name: name.to_string(),
        platform: platform_name,
        url: format!("{}/{tag}/{asset_name}", base.trim_end_matches('/')),
        component_version,
        asset_name,
        sha256,
        size_bytes,
        signature,
    })
}

/// `GHOSTEX_ON_DEMAND_BASE_URL`, where a tester serves a build-only release's archives: any URL in
/// a debug build, only an `https://` one in a release build.
fn download_base_url() -> Option<String> {
    let base = std::env::var("GHOSTEX_ON_DEMAND_BASE_URL").ok()?;
    (cfg!(debug_assertions) || base.starts_with("https://")).then_some(base)
}

/// The public key component signatures are checked with: Ghostex's, or (debug builds only, for
/// tests) `GHOSTEX_COMPONENT_SIGNING_PUBLIC_KEY`.
pub(crate) fn signing_public_key() -> Option<[u8; 32]> {
    use ghostex_gx_protocol::component_signing::{
        decode_public_key, COMPONENT_SIGNING_PUBLIC_KEY_HEX,
    };
    if cfg!(debug_assertions) {
        if let Ok(hex) = std::env::var("GHOSTEX_COMPONENT_SIGNING_PUBLIC_KEY") {
            return decode_public_key(&hex);
        }
    }
    decode_public_key(COMPONENT_SIGNING_PUBLIC_KEY_HEX)
}

/// Checks Ghostex's signature on the archive the release sealed. A release build refuses an
/// unsigned archive; a development build lets one through with a warning (local dev manifests
/// carry none), but never a wrong signature.
pub(crate) fn verify_signature(component: &SealedComponent, title: &str) -> Result<(), String> {
    verify_signature_allowing_unsigned(component, title, cfg!(debug_assertions))
}

fn verify_signature_allowing_unsigned(
    component: &SealedComponent,
    title: &str,
    allow_unsigned: bool,
) -> Result<(), String> {
    use base64::Engine as _;
    let Some(signature) = component.signature.as_deref() else {
        if allow_unsigned {
            eprintln!(
                "[components] {} {} is unsigned; a release build would refuse it",
                component.name, component.component_version
            );
            return Ok(());
        }
        return Err(format!(
            "The {title} download isn't signed by Ghostex, so it wasn't installed."
        ));
    };
    let key =
        signing_public_key().ok_or_else(|| "Ghostex's signing key is unreadable.".to_string())?;
    let signature = base64::engine::general_purpose::STANDARD
        .decode(signature.trim())
        .map_err(|_| {
            format!("The {title} download's signature is unreadable, so it wasn't installed.")
        })?;
    let statement = ghostex_gx_protocol::component_signing::component_signing_statement(
        &component.name,
        &component.component_version,
        &component.platform,
        &component.asset_name,
        &component.sha256,
        component.size_bytes,
    );
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(statement.as_bytes(), &signature)
        .map_err(|_| {
            format!(
                "The {title} download's signature doesn't match Ghostex's, so it wasn't installed."
            )
        })
}

pub(crate) fn unique() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default()
}

/// What `fetch_verified` says when it never reached the download.
fn unreachable_message(title: &str) -> String {
    format!("Could not reach GitHub to download {title}.")
}

/// Checks Ghostex's signature on what the release sealed, then streams the archive to `path`,
/// hashing as it goes, and checks its size and SHA-256 against it. `progress(done, total)` follows
/// the download. `title` names the component in messages ("Collab").
pub(crate) fn fetch_verified(
    component: &SealedComponent,
    title: &str,
    path: &Path,
    progress: &dyn Fn(u64, u64),
) -> Result<(), DownloadError> {
    // The signature covers the sealed name, version, size and SHA-256, so nothing is fetched for
    // an entry Ghostex did not sign.
    verify_signature(component, title)
        .map_err(|error| DownloadError::new(DownloadFailureReason::Checksum, error))?;
    let response = proxy::agent()?
        .get(&component.url)
        .config()
        .timeout_global(None)
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .build()
        .call()
        .map_err(|error| {
            let reason = reason_for_request(&error);
            let message = if reason == DownloadFailureReason::Offline {
                format!("{} {error}", unreachable_message(title))
            } else {
                format!("The {title} download failed: {error}")
            };
            DownloadError::new(reason, message)
        })?;
    let mut reader = response.into_body().into_reader();
    let write_error = |error: std::io::Error| {
        DownloadError::other(format!("Could not write the {title} download: {error}"))
    };
    let mut file = std::fs::File::create(path).map_err(write_error)?;
    let mut hasher = Sha256::new();
    let mut done = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|error| {
            let reason = match error.kind() {
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted => {
                    DownloadFailureReason::Blocked
                }
                _ => DownloadFailureReason::Server,
            };
            DownloadError::new(reason, format!("The {title} download stopped: {error}"))
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(write_error)?;
        done += read as u64;
        if done > component.size_bytes {
            return Err(DownloadError::new(
                DownloadFailureReason::Checksum,
                format!("The {title} download is larger than this release expects."),
            ));
        }
        progress(done, component.size_bytes);
    }
    file.flush().map_err(write_error)?;
    if done != component.size_bytes {
        return Err(DownloadError::new(
            DownloadFailureReason::Server,
            format!(
                "The {title} download ended early ({done} of {} bytes).",
                component.size_bytes
            ),
        ));
    }
    let digest = hex::encode(hasher.finalize());
    if digest != component.sha256 {
        return Err(DownloadError::new(
            DownloadFailureReason::Checksum,
            format!("The {title} download does not match this release's checksum."),
        ));
    }
    Ok(())
}

/// Unpacks `archive` into `staging`, lets `check` look at it, and moves it to `destination`
/// (replacing what was there).
pub(crate) fn unpack_into_place(
    archive: &Path,
    staging: &Path,
    destination: &Path,
    title: &str,
    check: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    unpack_archive(archive, staging)
        .map_err(|error| format!("Could not unpack {title}: {error}"))?;
    check(staging)?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    if destination.exists() {
        std::fs::remove_dir_all(destination).map_err(|error| error.to_string())?;
    }
    std::fs::rename(staging, destination)
        .map_err(|error| format!("Could not install {title}: {error}"))
}

/// Unpacks a checked `.tar.gz` into a new `staging` folder, in process.
///
/// CDXC:RemotePairing 2026-12-03 WHY: a component archive holds plain folders and files only
/// (tooling/collab/build-component.sh, tooling/tailcat/build-component.sh). Running `tar` from
/// PATH, or letting the archive make links, special files or names outside `staging`, would let
/// what writes the files differ from what the signature checked, so any other entry fails the
/// install.
fn unpack_archive(archive: &Path, staging: &Path) -> Result<(), String> {
    use std::path::Component;
    std::fs::create_dir(staging).map_err(|error| error.to_string())?;
    let file = std::fs::File::open(archive).map_err(|error| error.to_string())?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    let entries = archive.entries().map_err(|error| error.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|error| error.to_string())?;
        let name = entry
            .path()
            .map_err(|error| error.to_string())?
            .into_owned();
        let plain = name
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if !plain {
            return Err(format!(
                "the archive names {} outside its folder",
                name.display()
            ));
        }
        let target = staging.join(&name);
        match entry.header().entry_type() {
            tar::EntryType::Directory => {
                std::fs::create_dir_all(&target).map_err(|error| error.to_string())?;
            }
            tar::EntryType::Regular => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                let mut output = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)
                    .map_err(|error| format!("{}: {error}", name.display()))?;
                std::io::copy(&mut entry, &mut output).map_err(|error| error.to_string())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let mode = entry.header().mode().unwrap_or(0o644) & 0o755;
                    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode))
                        .map_err(|error| error.to_string())?;
                }
            }
            tar::EntryType::XGlobalHeader | tar::EntryType::XHeader => {}
            other => {
                return Err(format!(
                    "the archive holds {} as {other:?}, which a component never has",
                    name.display()
                ));
            }
        }
    }
    Ok(())
}

/// Downloads the sealed `component` and installs it at `destination`, through a download and a
/// staging folder beside it in the component's folder, removed whatever happens.
pub(crate) fn download_and_install(
    component: &SealedComponent,
    title: &str,
    destination: &Path,
    progress: &dyn Fn(u64, u64),
    installing: &dyn Fn(),
    check: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), DownloadError> {
    let root = component_root(&component.name);
    std::fs::create_dir_all(&root).map_err(|error| {
        DownloadError::other(format!("Could not make {}: {error}", root.display()))
    })?;
    let stamp = format!("{}-{}", std::process::id(), unique());
    let archive = root.join(format!(".download-{stamp}.tar.gz"));
    let staging = root.join(format!(".install-{stamp}"));
    let result = fetch_verified(component, title, &archive, progress).and_then(|()| {
        installing();
        unpack_into_place(&archive, &staging, destination, title, check)
            .map_err(DownloadError::other)
    });
    let _ = std::fs::remove_file(&archive);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Removes the component's other versions once `installed` (`<root>/<version>/<platform>`) is in
/// place (never `dev`).
pub(crate) fn prune_other_versions(name: &str, installed: &Path) {
    let keep: Option<PathBuf> = installed.parent().map(Path::to_path_buf);
    let Ok(entries) = std::fs::read_dir(component_root(name)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !path.is_dir()
            || file_name.starts_with('.')
            || file_name == "dev"
            || keep.as_deref() == Some(path.as_path())
        {
            continue;
        }
        let _ = std::fs::remove_dir_all(&path);
    }
}
