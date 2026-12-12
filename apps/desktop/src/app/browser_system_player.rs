//! Plays a video or audio file a Browser page navigated to in the system's default player, since
//! Ghostex's CEF cannot decode it (CDXC:Browser 2026-12-11 on `system_player_media_url` in
//! cef/shell/site_requests.rs). A `file://` address opens as it is; an `http(s)://` one is
//! downloaded to a temporary folder first, because the default app for a web address is the web
//! browser, not the video player.

use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use crate::GhostexGpuiApp;
use crate::app::window::{GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastLevel};
use crate::cef::BrowserSystemPlayerRequest;

/// Where downloaded files wait for the player, inside the system's temporary folder.
const DOWNLOAD_FOLDER: &str = "ghostex-browser-media";

impl GhostexGpuiApp {
    pub(crate) fn open_browser_media_in_system_player(
        &mut self,
        request: BrowserSystemPlayerRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        let Ok(url) = url::Url::parse(&request.url) else {
            return;
        };
        if url.scheme() == "file" {
            let result = url
                .to_file_path()
                .map_err(|()| format!("Not a file on this computer: {}", request.url))
                .and_then(|path| crate::app::helpers::gpui_open_path(&path));
            if let Err(error) = result {
                self.toast_system_player_failed(&error, cx);
            }
            return;
        }
        let name = media_file_name(&url);
        let player = match crate::app::native_docs::state::DocsMediaKind::for_path(&name) {
            Some(crate::app::native_docs::state::DocsMediaKind::Audio) => "audio player",
            _ => "video player",
        };
        let toast_id = format!("gpui-app-toast-system-player-{}", url_key(&request.url));
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: toast_id.clone(),
                level: GpuiAppToastLevel::Info,
                title: format!("Opening in your {player}"),
                description: Some(format!("Preparing the {player}…")),
                copy_text: None,
                action: None,
                loading: true,
                persistent: true,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let address = request.url.clone();
            let result = background
                .spawn(async move { download_media(&address, &name) })
                .await
                .and_then(|path| crate::app::helpers::gpui_open_path(&path));
            let _ = this.update(cx, |app, cx| {
                app.remove_gpui_app_toast(&toast_id, cx);
                if let Err(error) = result {
                    app.toast_system_player_failed(&error, cx);
                }
            });
            // Dropping the request closes a Browser tab that was opened only for this file.
            drop(request);
        })
        .detach();
    }

    fn toast_system_player_failed(&mut self, _error: &str, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast_with_details(
            "error",
            "Couldn't open the file",
            "Ghostex couldn't hand it to your player. Try again, or open the link in your web browser.",
            "",
            cx,
        );
    }
}

/// The file's own name from the address (`clip.mp4`), safe to use as a file name.
fn media_file_name(url: &url::Url) -> String {
    let last = url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .unwrap_or_default();
    let decoded = percent_decode(last);
    let cleaned: String = decoded
        .chars()
        .map(|character| match character {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        "video.mp4".to_string()
    } else {
        cleaned
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A short stable key for an address, so the same file reuses its folder and toast.
fn url_key(url: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Downloads `url` into its own folder under the temporary folder and returns the file. Blocking:
/// call it off the main thread.
fn download_media(url: &str, name: &str) -> Result<PathBuf, String> {
    transfer(
        url,
        Some(name),
        &std::sync::atomic::AtomicBool::new(false),
        None,
    )
}

fn media_agent() -> ureq::Agent {
    let tls_config = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(45)))
        .http_status_as_error(false)
        .tls_config(tls_config)
        .build();
    ureq::Agent::new_with_config(config)
}

/// Use the server’s size, never a label supplied by a page. Some CDNs only
/// supply it on a range response. In either case no response body is copied.
pub(crate) fn video_size(url: &str) -> Result<Option<u64>, ()> {
    let agent = media_agent();
    let length = |headers: &ureq::http::HeaderMap| {
        headers
            .get("content-length")
            .and_then(|h| h.to_str().ok()?.parse::<u64>().ok())
            .filter(|n| *n > 0)
    };
    if let Ok(response) = agent.head(url).call()
        && response.status().as_u16() == 200
        && let Some(size) = length(response.headers())
    {
        return Ok(Some(size));
    }
    let response = agent
        .get(url)
        .header("Range", "bytes=0-0")
        .call()
        .map_err(|_| ())?;
    match response.status().as_u16() {
        206 => Ok(response
            .headers()
            .get("content-range")
            .and_then(|h| h.to_str().ok()?.rsplit_once('/')?.1.parse().ok())),
        200 => Ok(length(response.headers())),
        _ => Err(()),
    }
}

/// CDXC:SessionChat 2026-12-12 WHY: two clicks previously wrote the same .part
/// and one rename could remove the other's input. Give each attempt a private
/// directory and clean up incomplete transfers, including a cancelled copy.
pub(crate) fn transfer(
    url: &str,
    name: Option<&str>,
    cancel: &std::sync::atomic::AtomicBool,
    expected: Option<u64>,
) -> Result<PathBuf, String> {
    let mut response = media_agent()
        .get(url)
        .call()
        .map_err(|error| format!("{url}: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("{url}: HTTP {}", status.as_u16()));
    }
    let folder = std::env::temp_dir()
        .join(DOWNLOAD_FOLDER)
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let partial = folder.join("pending.part");
    let result = (|| {
        let mut reader = response.body_mut().as_reader();
        let mut file = std::fs::File::create_new(&partial).map_err(|e| e.to_string())?;
        let mut buffer = vec![0; 128 * 1024];
        let mut header = Vec::new();
        let mut written = 0u64;
        loop {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return Err("Cancelled".into());
            }
            let n = reader.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if expected.is_some_and(|n| written > n) {
                return Err("Video changed".into());
            }
            if header.len() < 16 {
                header.extend_from_slice(&buffer[..n.min(16 - header.len())]);
            }
            std::io::Write::write_all(&mut file, &buffer[..n]).map_err(|e| e.to_string())?;
        }
        if expected.is_some_and(|n| written != n) {
            return Err("Incomplete video".into());
        }
        drop(file);
        let path = folder.join(match name {
            Some(name) => name,
            None if header.get(4..8) == Some(b"ftyp") => "Video.mp4",
            None if header.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) => "Video.webm",
            None if header.starts_with(b"OggS") => "Video.ogv",
            None => return Err("Not a video".into()),
        });
        std::fs::rename(&partial, &path).map_err(|e| e.to_string())?;
        Ok(path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
        let _ = std::fs::remove_dir(&folder);
    }
    result
}
