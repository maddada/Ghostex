//! A release's pictures: fetched from its tag on GitHub when the window opens, kept in the cache
//! folder, and shown only with the checksum this build knows for them.

use gpui::{Image, ImageFormat};
use sha2::{Digest as _, Sha256};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::Picture;

const PICTURES_URL: &str = "https://raw.githubusercontent.com/maddada/Ghostex";
/// Reads the pictures from this folder instead (`<folder>/<version>/<file>`), for a release that
/// has no tag yet. The checksum counts there too.
const PICTURES_DIR_ENV: &str = "GHOSTEX_WHATS_NEW_DIR";
const PICTURE_MAX_BYTES: u64 = 3 * 1024 * 1024;

/// Loads one picture. Blocking: call it off the main thread.
pub(crate) fn load(version: &str, picture: &Picture) -> Result<Arc<Image>, String> {
    let name = file_name(&picture.file).ok_or("not a picture's file name")?;
    let format = image_format(name).ok_or("not a picture")?;
    let kept = crate::shared_settings::ghostex_storage_paths()
        .cache_dir
        .join("whats-new")
        .join(version)
        .join(name);
    let known = |bytes: &Vec<u8>| checksum(bytes) == picture.sha256.to_ascii_lowercase();
    if let Some(bytes) = std::fs::read(&kept).ok().filter(known) {
        return Ok(Arc::new(Image::from_bytes(format, bytes)));
    }
    let bytes = match std::env::var_os(PICTURES_DIR_ENV) {
        Some(folder) => std::fs::read(PathBuf::from(folder).join(version).join(name))
            .map_err(|error| error.to_string())?,
        None => download(&format!(
            "{PICTURES_URL}/v{version}/whats-new/{version}/{name}"
        ))?,
    };
    if !known(&bytes) {
        return Err("it is not the picture this version was made with".to_string());
    }
    if let Some(folder) = kept.parent() {
        let _ = std::fs::create_dir_all(folder);
        let _ = std::fs::write(&kept, &bytes);
    }
    Ok(Arc::new(Image::from_bytes(format, bytes)))
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .tls_config(tls)
            .build(),
    );
    let mut response = agent.get(url).call().map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(PICTURE_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > PICTURE_MAX_BYTES {
        return Err("the picture is too large".to_string());
    }
    Ok(bytes)
}

fn checksum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A plain file name, never a path.
fn file_name(file: &str) -> Option<&str> {
    (Path::new(file).file_name()?.to_str()? == file && !file.starts_with('.')).then_some(file)
}

fn image_format(name: &str) -> Option<ImageFormat> {
    match name.rsplit_once('.')?.1 {
        "webp" => Some(ImageFormat::Webp),
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        _ => None,
    }
}
