//! Plays one of Dictate's recordings for Settings > Dictation > Past recordings: macOS's own
//! `afplay`, and the app's audio output on Windows and Linux, which have no player that is sure to
//! be there. Dropping a [`RecordingPlayer`] stops it.
//!
//! CDXC:Dictate 2026-12-18 WHY: Play ran `/usr/bin/afplay` on every system, so on Windows and Linux each recording answered "The system cannot find the path specified" and looked lost while its file was fine.

use std::path::Path;

#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(super) struct RecordingPlayer(std::cell::RefCell<std::process::Child>);

#[cfg(all(target_os = "macos", not(ghostex_web)))]
impl RecordingPlayer {
    pub(super) fn start(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Err(gone());
        }
        std::process::Command::new("/usr/bin/afplay")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|child| Self(std::cell::RefCell::new(child)))
            .map_err(|error| error.to_string())
    }

    /// How it ended, or `None` while it plays.
    pub(super) fn ended(&self) -> Option<Result<(), String>> {
        match self.0.borrow_mut().try_wait() {
            Ok(None) => None,
            Ok(Some(status)) if status.success() => Some(Ok(())),
            Ok(Some(_)) => Some(Err(unreadable())),
            Err(error) => Some(Err(error.to_string())),
        }
    }
}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
impl Drop for RecordingPlayer {
    fn drop(&mut self) {
        let child = self.0.get_mut();
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(not(ghostex_web))]
fn gone() -> String {
    ghostex_i18n::tr("its audio file is gone.").to_string()
}
#[cfg(not(ghostex_web))]
fn unreadable() -> String {
    ghostex_i18n::tr("its audio file couldn't be read.").to_string()
}

/// The thread that owns the audio output, and what it is told and tells.
#[cfg(all(any(target_os = "windows", target_os = "linux"), not(ghostex_web)))]
pub(super) struct RecordingPlayer(std::sync::Arc<Playing>);

#[cfg(all(any(target_os = "windows", target_os = "linux"), not(ghostex_web)))]
#[derive(Default)]
struct Playing {
    stop: std::sync::atomic::AtomicBool,
    ended: std::sync::Mutex<Option<Result<(), String>>>,
}

#[cfg(all(any(target_os = "windows", target_os = "linux"), not(ghostex_web)))]
impl RecordingPlayer {
    pub(super) fn start(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|_| gone())?;
        let playing = std::sync::Arc::new(Playing::default());
        let thread = playing.clone();
        std::thread::Builder::new()
            .name("ghostex-recording-player".to_string())
            .spawn(move || {
                let result = play(file, &thread.stop);
                if let Ok(mut ended) = thread.ended.lock() {
                    *ended = Some(result);
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self(playing))
    }

    /// How it ended, or `None` while it plays.
    pub(super) fn ended(&self) -> Option<Result<(), String>> {
        self.0.ended.lock().ok().and_then(|ended| ended.clone())
    }
}

#[cfg(all(any(target_os = "windows", target_os = "linux"), not(ghostex_web)))]
impl Drop for RecordingPlayer {
    fn drop(&mut self) {
        self.0.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(all(any(target_os = "windows", target_os = "linux"), not(ghostex_web)))]
fn play(file: std::fs::File, stop: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    // From the file itself, so the decoder knows its length: an .m4a can't be read without it.
    let source = rodio::Decoder::try_from(file).map_err(|_| unreadable())?;
    let mut device = rodio::DeviceSinkBuilder::open_default_sink()
        .map_err(|_| ghostex_i18n::tr("no speakers or headphones were found.").to_string())?;
    device.log_on_drop(false);
    let player = rodio::Player::connect_new(device.mixer());
    player.append(source);
    while !player.empty() && !stop.load(std::sync::atomic::Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

/// The web page can't reach the recording's file.
#[cfg(not(all(
    any(target_os = "macos", target_os = "windows", target_os = "linux"),
    not(ghostex_web)
)))]
pub(super) struct RecordingPlayer;

#[cfg(not(all(
    any(target_os = "macos", target_os = "windows", target_os = "linux"),
    not(ghostex_web)
)))]
impl RecordingPlayer {
    pub(super) fn start(_path: &Path) -> Result<Self, String> {
        Err(ghostex_i18n::tr("open Settings in the Ghostex app to play it.").to_string())
    }

    pub(super) fn ended(&self) -> Option<Result<(), String>> {
        None
    }
}
