//! Plays a video or audio file a Browser page navigated to in the system's default player, since
//! Ghostex's CEF cannot decode it (CDXC:Browser 2026-12-11 on `system_player_media_url` in
//! cef/shell/site_requests.rs). A `file://` address opens as it is; an `http(s)://` one is
//! downloaded to a temporary folder first, because the default app for a web address is the web
//! browser, not the video player.

use std::io::Read;
use std::path::{Path, PathBuf};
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
                description: Some(format!(
                    "Ghostex's browser can't play {name}, so it's getting a copy for your {player}."
                )),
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

    fn toast_system_player_failed(&mut self, error: &str, cx: &mut gpui::Context<Self>) {
        self.dispatch_gpui_workspace_action_toast_with_details(
            "error",
            "Couldn't open the file",
            "Ghostex couldn't hand it to your player. Try again, or open the link in your web browser.",
            error,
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
    let folder = std::env::temp_dir()
        .join(DOWNLOAD_FOLDER)
        .join(url_key(url));
    std::fs::create_dir_all(&folder).map_err(|error| format!("{}: {error}", folder.display()))?;
    let path = folder.join(name);
    let partial = folder.join(format!("{name}.part"));
    let tls_config = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .tls_config(tls_config)
        .build();
    let mut response = ureq::Agent::new_with_config(config)
        .get(url)
        .call()
        .map_err(|error| format!("{url}: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("{url}: HTTP {}", status.as_u16()));
    }
    write_body(response.body_mut().as_reader(), &partial)?;
    std::fs::rename(&partial, &path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path)
}

fn write_body(mut reader: impl Read, path: &Path) -> Result<(), String> {
    let mut file =
        std::fs::File::create(path).map_err(|error| format!("{}: {error}", path.display()))?;
    std::io::copy(&mut reader, &mut file)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(())
}
