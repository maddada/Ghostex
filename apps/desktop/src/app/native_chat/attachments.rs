use crate::app::{helpers::*, model::*};
use base64::Engine as _;
use serde_json::{Value, json};
use std::{fs, io::Read as _, path::Path, time::Duration};

/// Caps for remote chat attachments so dropping a multi-GB file or a whole repository cannot
/// exhaust Desktop memory or tie up `background_executor` for hours of sequential RPCs.
///
/// Non-image attachments and folder entries match gxserver's 32 MiB raw limit
/// (`CDXC:Clipboard 2026-11-01 DECISION`, `server/src/constants.rs`). Top-level decodable images
/// allow up to 50 MiB input so `prepare_clipboard_image` can compress/downscale them under 32 MiB.
const MAX_REMOTE_ATTACHMENT_FILE_BYTES: u64 =
    crate::app::helpers::clipboard_image::CHAT_IMAGE_MAX_BYTES as u64;
const MAX_DECODABLE_IMAGE_INPUT_BYTES: u64 = 50 * 1024 * 1024;
const MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES: usize = 200;
const MAX_REMOTE_ATTACHMENT_FOLDER_BYTES: u64 = 100 * 1024 * 1024;
const MAX_REMOTE_ATTACHMENT_FOLDER_DEPTH: usize = 32;

struct FolderBudget {
    entries: usize,
    bytes: u64,
}

impl FolderBudget {
    fn folder_name(root: &Path) -> &str {
        root.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("folder")
    }

    fn reserve_dir(&mut self, root: &Path, depth: usize) -> Result<(), String> {
        if depth > MAX_REMOTE_ATTACHMENT_FOLDER_DEPTH {
            return Err(format!(
                "Folder '{}' is nested more than {} levels deep. Attach individual files or archive it first.",
                Self::folder_name(root),
                MAX_REMOTE_ATTACHMENT_FOLDER_DEPTH
            ));
        }
        let next_entries = self.entries + 1;
        if next_entries > MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES {
            return Err(format!(
                "Folder '{}' has more than {} files and subfolders. Attach individual files or archive it first.",
                Self::folder_name(root),
                MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES
            ));
        }
        self.entries = next_entries;
        Ok(())
    }

    fn reserve_file(&mut self, size: u64, root: &Path) -> Result<(), String> {
        let next_entries = self.entries + 1;
        if next_entries > MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES {
            return Err(format!(
                "Folder '{}' has more than {} files and subfolders. Attach individual files or archive it first.",
                Self::folder_name(root),
                MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES
            ));
        }
        let next_bytes = self.bytes.saturating_add(size);
        if next_bytes > MAX_REMOTE_ATTACHMENT_FOLDER_BYTES {
            return Err(format!(
                "Folder '{}' exceeds the {} MiB remote attachment limit. Attach smaller files or archive it first.",
                Self::folder_name(root),
                MAX_REMOTE_ATTACHMENT_FOLDER_BYTES / (1024 * 1024)
            ));
        }
        self.entries = next_entries;
        self.bytes = next_bytes;
        Ok(())
    }
}

fn file_too_large_error(path: &Path, bytes: u64, limit: u64) -> String {
    format!(
        "Attachment '{}' is too large ({:.1} MiB). Remote attachment limit is {} MiB.",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        bytes as f64 / (1024.0 * 1024.0),
        limit / (1024 * 1024)
    )
}

fn check_regular_file_size(path: &Path, limit: u64) -> Result<u64, String> {
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err(format!(
            "Attachment '{}' is not a regular file.",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
        ));
    }
    let size = metadata.len();
    if size > limit {
        return Err(file_too_large_error(path, size, limit));
    }
    Ok(size)
}

/// Checks that `path` is a regular file before opening (so a FIFO cannot block `File::open`),
/// then reads at most `limit` bytes from the opened handle without trusting `metadata().len()`
/// alone, preventing unbounded allocation if a file grows while read.
fn read_bounded_file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    check_regular_file_size(path, limit)?;
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err(format!(
            "Attachment '{}' is not a regular file.",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
        ));
    }
    if metadata.len() > limit {
        return Err(file_too_large_error(path, metadata.len(), limit));
    }
    let mut bytes = Vec::with_capacity((metadata.len() as usize).min(limit as usize));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(file_too_large_error(path, bytes.len() as u64, limit));
    }
    Ok(bytes)
}

fn measure_directory(
    root: &Path,
    path: &Path,
    depth: usize,
    budget: &mut FolderBudget,
) -> Result<(), String> {
    budget.reserve_dir(root, depth)?;
    for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            measure_directory(root, &entry.path(), depth + 1, budget)?;
        } else if kind.is_file() {
            let size = check_regular_file_size(&entry.path(), MAX_REMOTE_ATTACHMENT_FILE_BYTES)?;
            budget.reserve_file(size, root)?;
        }
    }
    Ok(())
}

fn image_format_for_path(path: &Path) -> Option<gpui::ImageFormat> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "bmp" => Some(gpui::ImageFormat::Bmp),
        "tif" | "tiff" => Some(gpui::ImageFormat::Tiff),
        "png" => Some(gpui::ImageFormat::Png),
        "jpg" | "jpeg" => Some(gpui::ImageFormat::Jpeg),
        "webp" => Some(gpui::ImageFormat::Webp),
        "gif" => Some(gpui::ImageFormat::Gif),
        _ => None,
    }
}

fn is_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "avif"
                    | "bmp"
                    | "gif"
                    | "heic"
                    | "heif"
                    | "ico"
                    | "jpg"
                    | "jpeg"
                    | "png"
                    | "svg"
                    | "tif"
                    | "tiff"
                    | "webp"
            )
        })
}

pub(super) fn import_paths(
    remote: &Option<GpuiRemoteGxserverRequestTarget>,
    params: &Value,
) -> Result<Value, String> {
    let paths = params["paths"]
        .as_array()
        .ok_or("Attachment paths are missing")?;
    let Some(remote) = remote else {
        return Ok(json!(paths));
    };
    let mut uploaded = Vec::new();
    for path in paths {
        let path = Path::new(path.as_str().ok_or("Invalid attachment path")?);
        let name = path
            .file_name()
            .ok_or("Attachment has no name")?
            .to_string_lossy()
            .into_owned();
        let mut request = json!({"projectId":params["projectId"],"sessionId":params["sessionId"],"suggestedName":name});
        let saved = if path.is_dir() {
            // Check entry-count, depth, and total-byte caps before sending any remote RPCs so
            // oversized folder drops fail immediately without leaving partial uploads remotely.
            let mut budget = FolderBudget {
                entries: 0,
                bytes: 0,
            };
            measure_directory(path, path, 0, &mut budget)?;
            request["uploadId"] = format!(
                "native-{}-{}",
                std::process::id(),
                gpui_remote_install_unique_id()
            )
            .into();
            let mut upload_budget = FolderBudget {
                entries: 0,
                bytes: 0,
            };
            upload_directory(remote, path, path, 0, &request, &mut upload_budget)?
        } else {
            upload_file(remote, path, &request, None)?
        };
        uploaded.push(saved);
    }
    Ok(json!(uploaded))
}

fn save(
    remote: &GpuiRemoteGxserverRequestTarget,
    endpoint: &str,
    params: &Value,
) -> Result<String, String> {
    let result =
        gpui_remote_gxserver_rpc_result(remote, endpoint, params, Duration::from_secs(60))?;
    result["path"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "The session machine did not return an attachment path".into())
}

fn upload_file(
    remote: &GpuiRemoteGxserverRequestTarget,
    path: &Path,
    request: &Value,
    folder_budget: Option<(&Path, &mut FolderBudget)>,
) -> Result<String, String> {
    let mut request = request.clone();
    // Folder entries use the attachment endpoint even when their contents are images.
    let image = request.get("uploadId").is_none() && is_image_extension(path);
    let format = if image {
        image_format_for_path(path)
    } else {
        None
    };
    let read_limit = if format.is_some() {
        MAX_DECODABLE_IMAGE_INPUT_BYTES
    } else {
        MAX_REMOTE_ATTACHMENT_FILE_BYTES
    };
    let mut bytes = read_bounded_file(path, read_limit)?;
    if let Some((root, budget)) = folder_budget {
        budget.reserve_file(bytes.len() as u64, root)?;
    }
    if image {
        if let Some(format) = format {
            let prepared =
                crate::app::helpers::clipboard_image::prepare_clipboard_image(&bytes, format)?;
            bytes = prepared.bytes;
            request["suggestedName"] = format!("uploaded-image.{}", prepared.extension).into();
        }
        if bytes.len() > crate::app::helpers::clipboard_image::CHAT_IMAGE_MAX_BYTES {
            return Err(format!(
                "Image too large: {:.1} MB. Limit: 32 MiB. Try a smaller capture.",
                bytes.len() as f64 / 1_000_000.0
            ));
        }
    }
    request["base64Data"] = base64::engine::general_purpose::STANDARD
        .encode(bytes)
        .into();
    save(
        remote,
        if image {
            "/api/saveSessionChatImage"
        } else {
            "/api/saveSessionChatAttachment"
        },
        &request,
    )
}

fn upload_directory(
    remote: &GpuiRemoteGxserverRequestTarget,
    root: &Path,
    path: &Path,
    depth: usize,
    request: &Value,
    budget: &mut FolderBudget,
) -> Result<String, String> {
    budget.reserve_dir(root, depth)?;
    let mut directory = request.clone();
    directory["directory"] = true.into();
    directory["base64Data"] = "".into();
    let relative_path = path.strip_prefix(root).map_err(|error| error.to_string())?;
    if !relative_path.as_os_str().is_empty() {
        directory["relativePath"] = relative_path.to_string_lossy().replace('\\', "/").into();
    }
    let saved = save(remote, "/api/saveSessionChatAttachment", &directory)?;
    for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            upload_directory(remote, root, &entry.path(), depth + 1, request, budget)?;
        } else if kind.is_file() {
            let mut file = request.clone();
            file["relativePath"] = entry
                .path()
                .strip_prefix(root)
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .replace('\\', "/")
                .into();
            upload_file(remote, &entry.path(), &file, Some((root, budget)))?;
        }
    }
    Ok(saved)
}
