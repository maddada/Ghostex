//! gxserver's side of the first-use parts (packages/first-use): where they are kept, how they are
//! fetched (with the proxy the user picked), and who hears about it. gxserver uses two: the screen
//! helper (remote_screen/helper/launch.rs) and, on a Mac without ffmpeg, the video converter
//! (visual_pages/videos/native.rs).

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use ghostex_first_use::{Failure, Host, Part, Parts, Phase, SealedPart};

use crate::components::{self, reason_for_request, DownloadFailureReason};

/// The program that shares this computer's screen.
pub(crate) const SCREEN_HELPER: &str = "screen-helper";

/// Converts a page's videos on a Mac without ffmpeg.
pub(crate) const VIDEO_CONVERTER: &str = "video-converter";

/// GhostexEditor, for `ghostex prompt-editor`.
#[cfg(any(target_os = "macos", windows))]
pub(crate) mod prompt_editor;

/// Every part gxserver uses.
const USED: &[&str] = &[SCREEN_HELPER, VIDEO_CONVERTER];

/// gxserver, as the parts see it.
pub(crate) struct Gxserver;

static PARTS: LazyLock<Arc<Parts<Gxserver>>> = LazyLock::new(|| Parts::new(Gxserver));

/// This computer ran Ghostex before this start (its database was there).
static RAN_BEFORE: AtomicBool = AtomicBool::new(false);

pub(crate) fn parts() -> &'static Arc<Parts<Gxserver>> {
    &PARTS
}

/// The start says whether this computer ran Ghostex before, while it can still tell.
pub(crate) fn note_install(ran_before: bool) {
    RAN_BEFORE.store(ran_before, Ordering::Relaxed);
}

/// At the start, once the download proxy is known: the parts in use get their new version.
pub(crate) fn keep() {
    parts().keep(USED, RAN_BEFORE.load(Ordering::Relaxed));
}

/// Another download proxy was picked: what failed with the old one is tried now.
pub(crate) fn proxy_changed() {
    for name in USED {
        if matches!(parts().status(name).phase, Phase::Failed { .. }) {
            parts().again(name);
        }
    }
}

/// Downloads a part's archive with the proxy the user picked.
fn fetch(part: &SealedPart, to: &Path, progress: &dyn Fn(u64)) -> Result<(), Failure> {
    let agent =
        components::proxy::agent().map_err(|error| Failure::new(error.reason, error.message))?;
    let response = agent
        .get(&part.url)
        .config()
        .timeout_global(None)
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .build()
        .call()
        .map_err(|error| {
            Failure::new(reason_for_request(&error), format!("{}: {error}", part.url))
        })?;
    let mut reader = response.into_body().into_reader();
    let other = |error: std::io::Error| {
        Failure::new(
            DownloadFailureReason::Other,
            format!("{}: {error}", to.display()),
        )
    };
    let mut file = std::fs::File::create(to).map_err(other)?;
    let mut buffer = vec![0_u8; 256 * 1024];
    let mut done = 0_u64;
    // More bytes than were sealed are never written; the check that follows refuses the rest.
    while done <= part.size_bytes {
        let read = reader.read(&mut buffer).map_err(|error| {
            let reason = match error.kind() {
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted => {
                    DownloadFailureReason::Blocked
                }
                _ => DownloadFailureReason::Server,
            };
            Failure::new(reason, format!("the download stopped: {error}"))
        })?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read]).map_err(other)?;
        done += read as u64;
        progress(done);
    }
    file.flush().map_err(other)
}

impl Host for Gxserver {
    fn store_root(&self) -> Option<PathBuf> {
        Some(components::store_root())
    }

    fn manifest(&self) -> Option<PathBuf> {
        components::manifest_path()
    }

    fn fetch(&self, part: &SealedPart, to: &Path, progress: &dyn Fn(u64)) -> Result<(), Failure> {
        fetch(part, to, progress)
    }

    fn changed(&self, part: &'static Part) {
        if part.name == SCREEN_HELPER {
            crate::remote_screen::helper_download_changed();
        }
    }

    fn log(&self, part: &'static Part, line: &str) {
        eprintln!("[first-use] {}: {line}", part.name);
        if part.name == SCREEN_HELPER {
            crate::remote_screen::helper_trail(&format!("screen helper download: {line}"));
        }
    }
}
