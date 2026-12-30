//! Brings a sound a chat names to the player: the file on this computer, or a copy of the one on
//! the chat's computer, fetched when Play is pressed.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use gpui::{AppContext as _, Context, Task};
use sha2::{Digest as _, Sha256};

use crate::app::helpers::manage_docs::files_bridge::*;
use crate::app::helpers::remote::types::GpuiRemoteAttachSessionKey;
use crate::app::native_docs::download::{
    DownloadError, DownloadPlace, DownloadProgress, bring_file,
};
use crate::app::session_chat_context_menu::{gpui_chat_file_url_path, resolve_session_chat_file};
use crate::app::sound_player::{SoundData, SoundFailure};
use crate::{GhostexGpuiApp, TerminalSessionId};

/// How long Play waits for a sound the chat's computer is still saving.
const WAIT_FOR_FILE: Duration = Duration::from_secs(90);
const LOOK_EVERY: Duration = Duration::from_millis(500);
const COPIES_FOLDER: &str = "played-sounds";
/// Copies of another computer's sounds that nobody played for this long are removed, by the next
/// such Play or the app's daily cleanup (`start_gpui_support_log_maintenance`).
const COPY_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Cancels the copy when the player no longer waits for it.
struct CancelOnDrop(Arc<DownloadProgress>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Tries again while the file is still being saved (`coming`).
async fn when_there<T: Send + 'static>(
    coming: bool,
    executor: gpui::BackgroundExecutor,
    look: impl Fn() -> Result<T, SoundFailure> + Send + 'static,
) -> Result<T, SoundFailure> {
    let since = Instant::now();
    loop {
        match look() {
            Err(SoundFailure::Gone) if coming && since.elapsed() < WAIT_FOR_FILE => {
                executor.timer(LOOK_EVERY).await;
            }
            found => return found,
        }
    }
}

impl GhostexGpuiApp {
    /// The sound at `path`, as the chat of `session_id` names it. `coming`: its computer may still
    /// be saving it.
    pub(crate) fn session_chat_sound(
        &mut self,
        session_id: TerminalSessionId,
        path: &str,
        coming: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<SoundData, SoundFailure>> {
        let Ok(path) = gpui_chat_file_url_path(path.trim()) else {
            return Task::ready(Err(SoundFailure::Gone));
        };
        if ghostex_gx_protocol::sound_file::is_on_share(&path) {
            return Task::ready(Err(SoundFailure::Gone));
        }
        let executor = cx.background_executor().clone();
        let Some(key) = self.remote_chat_file_key(session_id) else {
            let context = self.session_chat_file_resolution_context(session_id).ok();
            return cx.background_spawn(when_there(coming, executor, move || {
                let named = Path::new(&path);
                if named.is_absolute() && named.is_file() {
                    return Ok(SoundData::File(named.to_path_buf()));
                }
                context
                    .clone()
                    .and_then(|context| resolve_session_chat_file(context, &path).ok())
                    .map(|file| SoundData::File(file.file_path))
                    .ok_or(SoundFailure::Gone)
            }));
        };
        self.remote_sound(key, path, coming, cx)
    }

    /// The sound at `path` on another computer, which hands it out for `key`'s project.
    pub(crate) fn remote_sound(
        &mut self,
        key: GpuiRemoteAttachSessionKey,
        path: String,
        coming: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<SoundData, SoundFailure>> {
        let executor = cx.background_executor().clone();
        let Some(target) = self.gpui_remote_gxserver_request_target(&key.remote_machine_id) else {
            return Task::ready(Err(SoundFailure::Unreachable));
        };
        let docs_folders =
            gpui_manage_additional_docs_folders_text(&self.sidebar_runtime_settings_snapshot);
        let progress = Arc::new(DownloadProgress {
            most: ghostex_gx_protocol::sound_file::MAX_SOUND_BYTES,
            ..Default::default()
        });
        let cancel = CancelOnDrop(progress.clone());
        let place = DownloadPlace::Chat {
            session_id: key.session_id,
            path: path.clone(),
        };
        let folder = copy_folder(&[&key.remote_machine_id, &key.project_id, &path]);
        let target = Mutex::new(Some(target));
        let brought = cx.background_spawn(when_there(coming, executor, move || {
            if let Some(copy) = kept_copy(&folder) {
                return Ok(SoundData::File(copy));
            }
            std::fs::create_dir_all(&folder).map_err(|_| SoundFailure::Unreadable)?;
            bring_file(
                &place,
                &key.project_id,
                &target,
                &docs_folders,
                &folder,
                &progress,
            )
            .map(SoundData::File)
            .map_err(|error| match error {
                DownloadError::NotFound | DownloadError::Cancelled => SoundFailure::Gone,
                DownloadError::Dropped => SoundFailure::Unreachable,
                DownloadError::TooLarge => SoundFailure::TooLarge,
                DownloadError::OtherKind => SoundFailure::Unreadable,
                DownloadError::Failed(words) => SoundFailure::Said(words),
            })
        }));
        cx.spawn(async move |_, _| {
            let _cancel = cancel;
            brought.await
        })
    }
}

fn copies_folder() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .cache_dir
        .join(COPIES_FOLDER)
}

pub(crate) fn remove_old_sound_copies() {
    let old = |path: &Path| {
        let used = std::fs::metadata(path).and_then(|data| data.modified());
        used.ok()
            .and_then(|used| SystemTime::now().duration_since(used).ok())
            .is_some_and(|age| age > COPY_AGE)
    };
    for entry in std::fs::read_dir(copies_folder())
        .into_iter()
        .flatten()
        .flatten()
    {
        if old(&entry.path()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// This sound's own folder among the copies, so it keeps its name there.
fn copy_folder(names: &[&str]) -> PathBuf {
    remove_old_sound_copies();
    let digest = hex::encode(Sha256::digest(names.join("\n").as_bytes()));
    copies_folder().join(&digest[..32])
}

/// The copy an earlier Play made. It is taken as it is for a minute only: the agent may have
/// written the file again since.
fn kept_copy(folder: &Path) -> Option<PathBuf> {
    const FRESH: Duration = Duration::from_secs(60);
    let copy = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
        })?;
    let age = std::fs::metadata(&copy)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()?;
    if age < FRESH {
        return Some(copy);
    }
    let _ = std::fs::remove_file(copy);
    None
}
