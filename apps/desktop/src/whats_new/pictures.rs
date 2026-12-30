//! A release's pictures: fetched from its tag on GitHub when the window opens, kept in the cache
//! folder, and shown only with the checksum this build knows for them. Of a version that isn't
//! installed yet no checksum is known: its words come from the same tag (coming.rs).

use gpui::{Image, ImageFormat};
use sha2::{Digest as _, Sha256};
use std::path::Path;
use std::sync::Arc;

use super::{Picture, fetch};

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
    let known = |bytes: &Vec<u8>| {
        picture.sha256.is_empty() || checksum(bytes) == picture.sha256.to_ascii_lowercase()
    };
    if let Some(bytes) = std::fs::read(&kept).ok().filter(known) {
        return Ok(Arc::new(Image::from_bytes(format, bytes)));
    }
    let bytes = fetch::file(
        version,
        &format!("whats-new/{version}/{name}"),
        PICTURE_MAX_BYTES,
    )?
    .ok_or("it is not there")?;
    if !known(&bytes) {
        return Err("it is not the picture this version was made with".to_string());
    }
    if let Some(folder) = kept.parent() {
        let _ = std::fs::create_dir_all(folder);
        let _ = std::fs::write(&kept, &bytes);
    }
    Ok(Arc::new(Image::from_bytes(format, bytes)))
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
