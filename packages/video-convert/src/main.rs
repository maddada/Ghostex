//! `ghostex-video-convert`, the converter as the program gxserver runs
//! (server/src/visual_pages/videos/native.rs), a download of its own on the Mac (`video-converter` in
//! packages/first-use/parts.json):
//! - `probe <file>` prints what it read, one `name=value` a line (`seconds`, `width`, `height`,
//!   `video`, `audio`; a missing one has no line).
//! - `webm <in> <out> [--max-height <n>] [--sound-only]` converts.
//! - `thumbnail <in> <seconds> <out.jpg>` takes one frame.
//!
//! It exits with 0 when it did it. Raise the part's `contract` when these words change.
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["probe", file] => probe(Path::new(file)),
        ["webm", from, to, ref options @ ..] => webm(Path::new(from), Path::new(to), options),
        ["thumbnail", from, at, to] => at
            .parse()
            .is_ok_and(|at| ghostex_video_convert::thumbnail(Path::new(from), at, Path::new(to))),
        _ => {
            eprintln!("usage: ghostex-video-convert probe <file> | webm <in> <out> [--max-height <n>] [--sound-only] | thumbnail <in> <seconds> <out.jpg>");
            return ExitCode::from(2);
        }
    };
    if done {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn probe(file: &Path) -> bool {
    let Some(probe) = ghostex_video_convert::probe(file) else {
        return false;
    };
    if let Some(seconds) = probe.seconds {
        println!("seconds={seconds}");
    }
    println!("width={}\nheight={}", probe.width, probe.height);
    if let Some(codec) = probe.video_codec {
        println!("video={codec}");
    }
    if let Some(codec) = probe.audio_codec {
        println!("audio={codec}");
    }
    true
}

fn webm(from: &Path, to: &Path, options: &[&str]) -> bool {
    let max_height = options
        .iter()
        .position(|option| *option == "--max-height")
        .and_then(|at| options.get(at + 1)?.parse().ok());
    let video = !options.contains(&"--sound-only");
    ghostex_video_convert::convert(from, to, video, max_height)
}
