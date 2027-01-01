//! The computer's own ffmpeg, when it has one with the VP9 and Opus encoders: probes a file,
//! converts it to WebM and grabs a thumbnail frame.

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use super::convert::{Probe, Target};

/// Where ffmpeg is looked for besides `PATH`: gxserver started by launchd or a desktop entry gets
/// a short `PATH` without Homebrew's folders.
const KNOWN_LOCATIONS: &[&str] = &[
    "/opt/homebrew/bin/ffmpeg",
    "/usr/local/bin/ffmpeg",
    "/usr/bin/ffmpeg",
    "/run/current-system/sw/bin/ffmpeg",
];

/// The longest one run of a converter may take before it is stopped.
pub(super) const RUN_LIMIT: Duration = Duration::from_secs(300);
/// The longest a probe or a frame grab of a web address may take.
const NETWORK_LIMIT: Duration = Duration::from_secs(30);

/// The ffmpeg to use, looked up once per process: `GHOSTEX_FFMPEG`, then `PATH`, then the known
/// install folders; only one that lists both `libvpx-vp9` and `libopus` among its encoders.
pub(super) fn ffmpeg() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| candidates().into_iter().find(|path| has_encoders(path)))
        .as_deref()
}

fn candidates() -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Some(path) = std::env::var_os("GHOSTEX_FFMPEG").filter(|path| !path.is_empty()) {
        found.push(PathBuf::from(path));
    }
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            found.push(dir.join(name));
        }
    }
    found.extend(KNOWN_LOCATIONS.iter().map(PathBuf::from));
    found.retain(|path| path.is_file());
    found.dedup();
    found
}

fn has_encoders(path: &Path) -> bool {
    let Ok(output) = command(path)
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    text.contains("libvpx-vp9") && text.contains("libopus")
}

fn command(program: &Path) -> Command {
    crate::platform::process::background_command(program)
}

/// What ffmpeg reads from `input` (a file or a web address): its length, picture size and codecs.
pub(super) fn probe(ffmpeg: &Path, input: &str) -> Option<Probe> {
    let limit = if is_web(input) {
        NETWORK_LIMIT
    } else {
        RUN_LIMIT
    };
    let mut cmd = command(ffmpeg);
    cmd.arg("-hide_banner");
    network_options(&mut cmd, input);
    cmd.args(["-i", input]);
    // No output: ffmpeg prints what it found, then fails for want of an output file.
    parse_probe(&run(cmd, limit)?.stderr)
}

/// Reads `ffmpeg -i`'s description of a file: `Duration: 00:03:12.40`, and per stream
/// `Stream #0:0…: Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1920x1080 …`.
pub(super) fn parse_probe(text: &str) -> Option<Probe> {
    let mut probe = Probe::default();
    let mut seen = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Duration:") {
            seen = true;
            let stamp = rest.split(',').next().unwrap_or_default().trim();
            probe.seconds = parse_stamp(stamp);
        } else if line.starts_with("Stream #") {
            let Some((_, kind)) = line.split_once(": Video: ") else {
                if let Some((_, audio)) = line.split_once(": Audio: ") {
                    seen = true;
                    probe.audio_codec = Some(first_word(audio));
                }
                continue;
            };
            seen = true;
            if probe.video_codec.is_some() {
                continue;
            }
            probe.video_codec = Some(first_word(kind));
            probe.full_range = kind.contains("(pc") || kind.contains(" yuvj");
            if let Some((width, height)) = kind.split([',', ' ']).find_map(parse_size) {
                probe.width = width;
                probe.height = height;
            }
        }
    }
    seen.then_some(probe)
}

fn first_word(text: &str) -> String {
    text.split([' ', ','])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn parse_size(word: &str) -> Option<(u32, u32)> {
    let (width, height) = word.trim().split_once('x')?;
    let width = width.parse().ok()?;
    let height = height.parse().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// `00:03:12.40` in seconds; `N/A` is none.
fn parse_stamp(stamp: &str) -> Option<f64> {
    let mut seconds = 0.0;
    for part in stamp.split(':') {
        seconds = seconds * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    Some(seconds)
}

/// Converts `input` to WebM (VP9 and Opus) at `output`, at most `target.max_height` tall.
///
/// CDXC:SessionChat 2026-12-12 WHY:
/// The fast VP9 setting (`-deadline realtime -cpu-used 8 -row-mt 1`) took 4.9 s for a 30 s 1080p clip where the default `good` deadline took 125 s, for a file about the size of the MP4 (about 5% larger); a reader never waits for this, the publishing agent does, so speed wins.
pub(super) fn convert(ffmpeg: &Path, input: &Path, output: &Path, target: Target) -> bool {
    let mut cmd = command(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-map", "0:v:0?", "-map", "0:a:0?", "-sn", "-dn"]);
    if target.video {
        cmd.args([
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-row-mt",
            "1",
            "-crf",
            "34",
            "-b:v",
            "0",
            "-pix_fmt",
            "yuv420p",
            "-color_range",
            "tv",
        ]);
        // Always the normal colour range (convert.rs `breaks_mac_decoder`).
        let scale = match target.max_height {
            Some(height) => format!("scale=-2:'min({height},ih)':out_range=tv"),
            None => "scale=out_range=tv".to_string(),
        };
        cmd.args(["-vf", &scale]);
    } else {
        cmd.arg("-vn");
    }
    cmd.args(["-c:a", "libopus", "-b:a", "96k", "-f", "webm"])
        .arg(output);
    run(cmd, RUN_LIMIT).is_some_and(|ran| ran.done) && output.is_file()
}

/// One JPEG frame `at` seconds into `input` (a file or a web address), at most 960 pixels wide.
pub(super) fn thumbnail(ffmpeg: &Path, input: &str, at: f64, output: &Path) -> bool {
    let limit = if is_web(input) {
        NETWORK_LIMIT
    } else {
        RUN_LIMIT
    };
    let mut cmd = command(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
    network_options(&mut cmd, input);
    cmd.args(["-ss", &format!("{at:.2}"), "-i", input])
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale='min(960,iw)':-2",
            "-q:v",
            "4",
            "-f",
            "image2",
        ])
        .arg(output);
    run(cmd, limit).is_some_and(|ran| ran.done) && output.is_file()
}

fn is_web(input: &str) -> bool {
    input.starts_with("https://") || input.starts_with("http://")
}

/// A web address is read with a timeout, so a stalled server can't hold the publish.
fn network_options(cmd: &mut Command, input: &str) {
    if is_web(input) {
        cmd.args(["-rw_timeout", "15000000"]);
    }
}

/// How a converter's run ended, and what it printed.
pub(super) struct Ran {
    pub(super) done: bool,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(super) stdout: String,
    stderr: String,
}

/// Runs `cmd` to its end or until `limit`, then stops it. `None` when it could not start.
pub(super) fn run(mut cmd: Command, limit: Duration) -> Option<Ran> {
    let stdout = tempfile::tempfile().ok()?;
    let stderr = tempfile::tempfile().ok()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(stdout.try_clone().ok()?)
        .stderr(stderr.try_clone().ok()?)
        .spawn()
        .ok()?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    Some(Ran {
        done: status.is_some_and(|status| status.success()),
        stdout: printed(stdout),
        stderr: printed(stderr),
    })
}

fn printed(mut file: std::fs::File) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let mut text = String::new();
    let _ = file.seek(SeekFrom::Start(0));
    let _ = file.take(256 * 1024).read_to_string(&mut text);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = "  Duration: 00:00:09.73, start: 0.000000, bitrate: 708 kb/s\n  Stream #0:0: Video: vp9 (Profile 0), yuv420p(pc, bt470bg/unknown/unknown, progressive), 1304x804, SAR 1:1 DAR 326:201, 30 fps";

    #[test]
    fn a_full_range_vp9_recording_needs_a_copy_for_macs() {
        assert!(parse_probe(FULL).unwrap().breaks_mac_decoder());
        assert!(!parse_probe(&FULL.replace("(pc,", "(tv,"))
            .unwrap()
            .breaks_mac_decoder());
        assert!(!parse_probe(&FULL.replace("vp9 (Profile 0)", "vp8"))
            .unwrap()
            .breaks_mac_decoder());
    }

    #[test]
    fn a_conversion_always_writes_the_normal_range() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let (full, normal) = (dir.path().join("full.webm"), dir.path().join("normal"));
        let made = command(ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg("testsrc=size=320x240:duration=0.5:rate=10")
            .args(["-vf", "scale=out_range=pc", "-color_range", "pc"])
            .args(["-pix_fmt", "yuv420p", "-c:v", "libvpx-vp9"])
            .args(["-deadline", "realtime"])
            .arg(&full)
            .status()
            .unwrap();
        assert!(made.success());
        let read = |path: &Path| probe(ffmpeg, &path.to_string_lossy()).unwrap();
        assert!(read(&full).breaks_mac_decoder());
        let target = Target {
            video: true,
            max_height: None,
        };
        assert!(convert(ffmpeg, &full, &normal, target));
        assert!(!read(&normal).breaks_mac_decoder());
        assert_eq!(read(&normal).video_codec.as_deref(), Some("vp9"));
    }
}
