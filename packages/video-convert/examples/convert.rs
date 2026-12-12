//! Runs the platform converter by hand on a Mac (or, once tested, Windows):
//! `convert probe <file>`, `convert webm <in> <out.webm> [max-height] [--sound-only]`,
//! `convert thumb <in> <seconds> <out.jpg>`.
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let started = std::time::Instant::now();
    let ok = match args.first().map(String::as_str) {
        Some("probe") => {
            let probe = ghostex_video_convert::probe(Path::new(&args[1]));
            println!("{probe:?}");
            probe.is_some()
        }
        Some("webm") => ghostex_video_convert::convert(
            Path::new(&args[1]),
            Path::new(&args[2]),
            !args.iter().any(|arg| arg == "--sound-only"),
            args.get(3).and_then(|height| height.parse().ok()),
        ),
        Some("thumb") => ghostex_video_convert::thumbnail(
            Path::new(&args[1]),
            args[2].parse().unwrap_or(1.0),
            Path::new(&args[3]),
        ),
        _ => {
            eprintln!("convert probe|webm|thumb …");
            false
        }
    };
    eprintln!(
        "{} in {:.2}s",
        if ok { "done" } else { "FAILED" },
        started.elapsed().as_secs_f64()
    );
    std::process::exit(if ok { 0 } else { 1 });
}
