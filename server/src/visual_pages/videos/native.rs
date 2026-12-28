//! Ghostex's own converter for a Mac without ffmpeg (packages/video-convert): AVFoundation decodes,
//! libvpx and libopus encode. Windows has the converter's Media Foundation decoder written but not
//! yet run on a Windows computer, so Windows without ffmpeg still shows its MP4s as thumbnails with
//! a Play link.
//!
//! CDXC:FirstUseParts 2026-12-27 DECISION: the user picked the video converter on the "Heaviest
//! features" page (Q10, "video") to leave the download: it is a program of its own now, fetched the
//! first time a Mac without ffmpeg meets a video that needs it, and gxserver runs it like ffmpeg.

use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use super::{
    convert::{Probe, Target},
    ffmpeg::{run, RUN_LIMIT},
};
use crate::first_use;

const PROGRAM: &str = "ghostex-video-convert";
/// How long publishing a page waits for the converter's download (about a megabyte).
const DOWNLOAD_PATIENCE: Duration = Duration::from_secs(45);

/// The converter, when it is on this computer: beside gxserver in a local build, else downloaded.
pub(super) fn installed() -> Option<PathBuf> {
    bundled().or_else(|| {
        let part = first_use::parts().installed(first_use::VIDEO_CONVERTER)?;
        Some(part.path.join(PROGRAM))
    })
}

/// The converter, downloading it when it isn't here yet. Blocks: called off the async threads.
pub(super) fn program() -> Option<PathBuf> {
    installed().or_else(|| {
        let part = first_use::parts()
            .wait(first_use::VIDEO_CONVERTER, DOWNLOAD_PATIENCE)
            .ok()?;
        Some(part.path.join(PROGRAM))
    })
}

fn bundled() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let program = crate::ghostex_cli::launchers::package_bin_dir(&exe)?.join(PROGRAM);
    program.is_file().then_some(program)
}

fn command(program: &Path, verb: &str) -> Command {
    let mut command = crate::platform::process::background_command(program);
    command.arg(verb);
    command
}

pub(super) fn probe(program: &Path, input: &Path) -> Option<Probe> {
    let mut cmd = command(program, "probe");
    cmd.arg(input);
    let ran = run(cmd, RUN_LIMIT)?;
    ran.done.then(|| read_probe(&ran.stdout))
}

/// `name=value` lines (packages/video-convert/src/main.rs).
fn read_probe(text: &str) -> Probe {
    // It writes the normal range, and reads no WebM, so `full_range` stays false.
    let mut probe = Probe::default();
    for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
        match name {
            "seconds" => probe.seconds = value.parse().ok(),
            "width" => probe.width = value.parse().unwrap_or(0),
            "height" => probe.height = value.parse().unwrap_or(0),
            "video" => probe.video_codec = Some(value.to_string()),
            "audio" => probe.audio_codec = Some(value.to_string()),
            _ => {}
        }
    }
    probe
}

pub(super) fn thumbnail(program: &Path, input: &Path, at: f64, output: &Path) -> bool {
    let mut cmd = command(program, "thumbnail");
    cmd.arg(input).arg(at.to_string()).arg(output);
    run(cmd, RUN_LIMIT).is_some_and(|ran| ran.done) && output.is_file()
}

pub(super) fn convert(program: &Path, input: &Path, output: &Path, target: Target) -> bool {
    let mut cmd = command(program, "webm");
    cmd.arg(input).arg(output);
    if let Some(height) = target.max_height {
        cmd.arg("--max-height").arg(height.to_string());
    }
    if !target.video {
        cmd.arg("--sound-only");
    }
    run(cmd, RUN_LIMIT).is_some_and(|ran| ran.done) && output.is_file()
}
