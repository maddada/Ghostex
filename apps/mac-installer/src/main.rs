//! "Install Ghostex.app", the only thing in the Mac download's disk image: unpacks Ghostex into Applications and opens it.
//! `--check <folder>` unpacks into an empty folder instead and shows no window, for the release to look at what people will get.
use ghostex_mac_installer::payload::{self, Progress};
use std::{env, path::Path, process::ExitCode, time::Instant};

#[cfg(target_os = "macos")]
mod installer;
#[cfg(target_os = "macos")]
mod place;
#[cfg(target_os = "macos")]
mod signature;
#[cfg(target_os = "macos")]
mod window;

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    if arguments.next().is_some_and(|first| first == "--check") {
        let Some(folder) = arguments.next() else {
            eprintln!("Usage: --check <empty folder>");
            return ExitCode::from(2);
        };
        return match check(Path::new(&folder)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(reason) => {
                eprintln!("The installer's check failed: {reason}");
                ExitCode::FAILURE
            }
        };
    }
    #[cfg(target_os = "macos")]
    installer::run();
    #[cfg(target_os = "macos")]
    return ExitCode::SUCCESS;
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("The Ghostex installer runs on macOS only; `--check <folder>` works everywhere.");
        ExitCode::from(2)
    }
}

fn check(folder: &Path) -> Result<(), String> {
    let archive = payload::bundled_archive().map_err(|error| error.to_string())?;
    let started = Instant::now();
    payload::unpack(&archive, folder, &Progress::default()).map_err(|error| error.to_string())?;
    println!("Unpacked in {:.1} s", started.elapsed().as_secs_f32());
    #[cfg(target_os = "macos")]
    {
        let started = Instant::now();
        signature::check(&folder.join(place::APP_NAME))?;
        println!(
            "Signature checked in {:.1} s",
            started.elapsed().as_secs_f32()
        );
    }
    Ok(())
}
