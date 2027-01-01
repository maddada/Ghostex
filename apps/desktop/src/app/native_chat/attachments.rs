use crate::app::{helpers::*, model::*};
use base64::Engine as _;
use serde_json::{Value, json};
use std::{fs, io::Read as _, path::Path, time::Duration};

const MAX_REMOTE_ATTACHMENT_FILE_BYTES: u64 =
    crate::app::helpers::clipboard_image::CHAT_IMAGE_MAX_BYTES as u64;
const MAX_DECODABLE_IMAGE_INPUT_BYTES: u64 = 50 * 1024 * 1024;
/// CDXC:Clipboard 2027-01-01 DECISION:
/// The user chose to limit a folder dropped into a chat on another computer to 200 files and subfolders and 100 MiB. Count what is inside the folder, just as the error says.
const MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES: usize = 200;
const MAX_REMOTE_ATTACHMENT_FOLDER_BYTES: u64 = 100 * 1024 * 1024;
const MAX_REMOTE_ATTACHMENT_FOLDER_DEPTH: usize = 32;

#[derive(Debug)]
pub(super) enum UploadError {
    Limit(String),
    Other(String),
}

impl From<String> for UploadError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl UploadError {
    pub(super) fn message(&self) -> &str {
        match self {
            Self::Limit(message) | Self::Other(message) => message,
        }
    }
}

#[derive(Default)]
struct FolderBudget {
    entries: usize,
    bytes: u64,
}

impl FolderBudget {
    fn reserve_dir(&mut self, root: &Path, depth: usize) -> Result<(), UploadError> {
        if depth == 0 {
            return Ok(());
        }
        if depth > MAX_REMOTE_ATTACHMENT_FOLDER_DEPTH {
            return Err(UploadError::Limit(format!(
                "The folder has more than {MAX_REMOTE_ATTACHMENT_FOLDER_DEPTH} levels of subfolders. Attach a subfolder instead."
            )));
        }
        self.reserve_entry(root, 0)
    }

    fn reserve_entry(&mut self, root: &Path, bytes: u64) -> Result<(), UploadError> {
        let name = root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Folder");
        self.entries += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        let reason = if self.entries > MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES {
            format!(
                "contains more than {MAX_REMOTE_ATTACHMENT_FOLDER_ENTRIES} files and subfolders"
            )
        } else if self.bytes > MAX_REMOTE_ATTACHMENT_FOLDER_BYTES {
            format!(
                "is over {} MiB",
                MAX_REMOTE_ATTACHMENT_FOLDER_BYTES / (1024 * 1024)
            )
        } else {
            return Ok(());
        };
        Err(UploadError::Limit(format!(
            "“{name}” {reason}. Attach a smaller folder or individual files."
        )))
    }
}

fn file_too_large_error(path: &Path, limit: u64) -> UploadError {
    UploadError::Limit(format!(
        "“{}” is over {} MiB. Attach a smaller file.",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("File"),
        limit / (1024 * 1024)
    ))
}

fn check_regular_file_size(
    path: &Path,
    metadata: &fs::Metadata,
    limit: u64,
) -> Result<u64, UploadError> {
    if !metadata.is_file() {
        return Err(UploadError::Limit(
            "Only regular files and folders can be attached.".into(),
        ));
    }
    if metadata.len() > limit {
        return Err(file_too_large_error(path, limit));
    }
    Ok(metadata.len())
}

/// The path can change before open and the file can grow during the read.
pub(super) fn read_bounded_file(path: &Path, limit: u64) -> Result<Vec<u8>, UploadError> {
    check_regular_file_size(path, &fs::metadata(path).map_err(|e| e.to_string())?, limit)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(all(unix, not(ghostex_web)))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A named pipe swapped in after the first metadata check must not block open.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|error| error.to_string())?;
    let size = check_regular_file_size(path, &file.metadata().map_err(|e| e.to_string())?, limit)?;
    let mut bytes = Vec::with_capacity(size as usize + 1);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(file_too_large_error(path, limit));
    }
    Ok(bytes)
}

fn measure_directory(
    root: &Path,
    path: &Path,
    depth: usize,
    budget: &mut FolderBudget,
) -> Result<(), UploadError> {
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
            let size = check_regular_file_size(
                &entry.path(),
                &entry.metadata().map_err(|e| e.to_string())?,
                MAX_REMOTE_ATTACHMENT_FILE_BYTES,
            )?;
            budget.reserve_entry(root, size)?;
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
    import_for_composer(remote, params).map_err(|error| error.message().to_owned())
}

pub(super) fn import_for_composer(
    remote: &Option<GpuiRemoteGxserverRequestTarget>,
    params: &Value,
) -> Result<Value, UploadError> {
    let paths = params["paths"]
        .as_array()
        .ok_or_else(|| "Attachment paths are missing".to_owned())?;
    let Some(remote) = remote else {
        return Ok(json!(paths));
    };
    let mut uploaded = Vec::new();
    for path in paths {
        let path = Path::new(
            path.as_str()
                .ok_or_else(|| "Invalid attachment path".to_owned())?,
        );
        let name = path
            .file_name()
            .ok_or_else(|| "Attachment has no name".to_owned())?
            .to_string_lossy()
            .into_owned();
        let mut request = json!({"projectId":params["projectId"],"sessionId":params["sessionId"],"suggestedName":name});
        let saved = if path.is_dir() {
            // Check entry-count, depth, and total-byte caps before sending any remote RPCs so
            // oversized folder drops fail immediately without leaving partial uploads remotely.
            let mut budget = FolderBudget::default();
            measure_directory(path, path, 0, &mut budget)?;
            request["uploadId"] = format!(
                "native-{}-{}",
                std::process::id(),
                gpui_remote_install_unique_id()
            )
            .into();
            let mut upload_budget = FolderBudget::default();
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
) -> Result<String, UploadError> {
    let result =
        gpui_remote_gxserver_rpc_result(remote, endpoint, params, Duration::from_secs(60))?;
    result["path"].as_str().map(str::to_owned).ok_or_else(|| {
        UploadError::Other("The session machine did not return an attachment path".into())
    })
}

fn upload_file(
    remote: &GpuiRemoteGxserverRequestTarget,
    path: &Path,
    request: &Value,
    folder_budget: Option<(&Path, &mut FolderBudget)>,
) -> Result<String, UploadError> {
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
        budget.reserve_entry(root, bytes.len() as u64)?;
    }
    if let Some(format) = format {
        let prepared =
            crate::app::helpers::clipboard_image::prepare_clipboard_image(&bytes, format)?;
        bytes = prepared.bytes;
        request["suggestedName"] = format!("uploaded-image.{}", prepared.extension).into();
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
) -> Result<String, UploadError> {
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

#[cfg(all(test, not(ghostex_web)))]
mod tests {
    use super::*;

    #[test]
    fn remote_folder_preflight_counts_contents_and_file_bytes_before_upload() {
        let root = std::env::temp_dir().join(format!("drop-{}", gpui_remote_install_unique_id()));
        fs::create_dir(&root).unwrap();
        let nested = root.join("nested");
        fs::create_dir(&nested).unwrap();
        let measure = || measure_directory(&root, &root, 0, &mut FolderBudget::default());
        for i in 0..199 {
            let f = fs::File::create(nested.join(i.to_string())).unwrap();
            if i < 4 {
                f.set_len(25 * 1024 * 1024).unwrap();
            }
        }
        measure().unwrap();
        let file = nested.join("0");
        let resize = |size| fs::File::create(&file).unwrap().set_len(size).unwrap();
        resize(25 * 1024 * 1024 + 1);
        assert!(measure().unwrap_err().message().contains("100 MiB"));
        resize(32 * 1024 * 1024 + 1);
        assert!(measure().unwrap_err().message().contains("32 MiB"));
        assert!(matches!(
            read_bounded_file(&file, MAX_REMOTE_ATTACHMENT_FILE_BYTES),
            Err(UploadError::Limit(_))
        ));
        let local = json!({"paths":[file, root]});
        assert_eq!(import_paths(&None, &local).unwrap(), local["paths"]);
        resize(0);
        fs::write(root.join("one more"), []).unwrap();
        assert!(measure().unwrap_err().message().contains("200 files"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn remote_folder_upload_rechecks_depth_and_actual_bytes() {
        let root = Path::new("example");
        let mut budget = FolderBudget::default();
        for level in 0..=32 {
            budget.reserve_dir(root, level).unwrap();
        }
        assert!(budget.reserve_dir(root, 33).is_err());
        for _ in 0..4 {
            budget.reserve_entry(root, 25 * 1024 * 1024).unwrap();
        }
        assert!(budget.reserve_entry(root, 1).is_err());
    }
}
