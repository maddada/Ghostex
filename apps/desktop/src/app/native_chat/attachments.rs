use crate::app::{helpers::*, model::*};
use base64::Engine as _;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};

/// Caps for remote chat attachments so dropping a multi-GB file or a whole repository cannot
/// exhaust Desktop memory or tie up `background_executor` for hours of sequential RPCs.
const MAX_REMOTE_ATTACHMENT_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_REMOTE_ATTACHMENT_FOLDER_FILES: usize = 200;
const MAX_REMOTE_ATTACHMENT_FOLDER_BYTES: u64 = 100 * 1024 * 1024;

struct FolderBudget {
    files: usize,
    bytes: u64,
}

impl FolderBudget {
    fn reserve_file(&mut self, size: u64, root: &Path) -> Result<(), String> {
        let next_files = self.files + 1;
        if next_files > MAX_REMOTE_ATTACHMENT_FOLDER_FILES {
            return Err(format!(
                "Folder '{}' has more than {} files. Attach individual files or archive it first.",
                root.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("folder"),
                MAX_REMOTE_ATTACHMENT_FOLDER_FILES
            ));
        }
        let next_bytes = self.bytes.saturating_add(size);
        if next_bytes > MAX_REMOTE_ATTACHMENT_FOLDER_BYTES {
            return Err(format!(
                "Folder '{}' exceeds the {} MiB remote attachment limit. Attach smaller files or archive it first.",
                root.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("folder"),
                MAX_REMOTE_ATTACHMENT_FOLDER_BYTES / (1024 * 1024)
            ));
        }
        self.files = next_files;
        self.bytes = next_bytes;
        Ok(())
    }
}

fn check_file_size(path: &Path) -> Result<u64, String> {
    let size = fs::metadata(path).map_err(|error| error.to_string())?.len();
    if size > MAX_REMOTE_ATTACHMENT_FILE_BYTES {
        return Err(format!(
            "Attachment '{}' is too large ({:.1} MiB). Remote attachment limit is {} MiB.",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
            size as f64 / (1024.0 * 1024.0),
            MAX_REMOTE_ATTACHMENT_FILE_BYTES / (1024 * 1024)
        ));
    }
    Ok(size)
}

fn measure_directory(root: &Path, path: &Path, budget: &mut FolderBudget) -> Result<(), String> {
    for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            measure_directory(root, &entry.path(), budget)?;
        } else if kind.is_file() {
            let size = check_file_size(&entry.path())?;
            budget.reserve_file(size, root)?;
        }
    }
    Ok(())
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
            // Check file-count and total-byte caps before sending any remote RPCs so oversized
            // folder drops fail immediately without leaving partial uploads on the remote machine.
            let mut budget = FolderBudget { files: 0, bytes: 0 };
            measure_directory(path, path, &mut budget)?;
            request["uploadId"] = format!(
                "native-{}-{}",
                std::process::id(),
                gpui_remote_install_unique_id()
            )
            .into();
            let mut upload_budget = FolderBudget { files: 0, bytes: 0 };
            upload_directory(remote, path, path, &request, &mut upload_budget)?
        } else {
            upload_file(remote, path, &request)?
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
) -> Result<String, String> {
    check_file_size(path)?;
    let mut request = request.clone();
    let mut bytes = fs::read(path).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_REMOTE_ATTACHMENT_FILE_BYTES {
        return Err(format!(
            "Attachment '{}' is too large ({:.1} MiB). Remote attachment limit is {} MiB.",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
            bytes.len() as f64 / (1024.0 * 1024.0),
            MAX_REMOTE_ATTACHMENT_FILE_BYTES / (1024 * 1024)
        ));
    }
    // Folder entries use the attachment endpoint even when their contents are images.
    let image = request.get("uploadId").is_none()
        && path
            .extension()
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
            });
    if image {
        let format = match path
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
        };
        if let Some(format) = format {
            let prepared =
                crate::app::helpers::clipboard_image::prepare_clipboard_image(&bytes, format)?;
            bytes = prepared.bytes;
            request["suggestedName"] = format!("uploaded-image.{}", prepared.extension).into();
        } else if bytes.len() > crate::app::helpers::clipboard_image::CHAT_IMAGE_MAX_BYTES {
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
    request: &Value,
    budget: &mut FolderBudget,
) -> Result<String, String> {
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
            upload_directory(remote, root, &entry.path(), request, budget)?;
        } else if kind.is_file() {
            let size = check_file_size(&entry.path())?;
            budget.reserve_file(size, root)?;
            let mut file = request.clone();
            file["relativePath"] = entry
                .path()
                .strip_prefix(root)
                .map_err(|error| error.to_string())?
                .to_string_lossy()
                .replace('\\', "/")
                .into();
            upload_file(remote, &entry.path(), &file)?;
        }
    }
    Ok(saved)
}
