//! Downloading CLIProxyAPI for a new hub: the newest release from GitHub, checked against the
//! release's own `checksums.txt` before it is unpacked, kept under Ghostex's tools folder.

use std::path::PathBuf;

use crate::managed_tools::{download, jobs::Log, paths::tools_root};

const REPO: &str = "https://github.com/router-for-me/CLIProxyAPI";
pub(crate) const BINARY: &str = "cli-proxy-api";

fn platform() -> Result<(&'static str, &'static str), String> {
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "darwin",
        other => {
            return Err(format!(
                "Ghostex can't set up a CLIProxyAPI hub on {other} yet. Set it up by hand (Settings > Accounts > Set up CLIProxyAPI), then add it with ghostex accounts hub add."
            ))
        }
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "aarch64",
        other => return Err(format!("CLIProxyAPI publishes no build for {other}.")),
    };
    Ok((os, arch))
}

/// The newest CLIProxyAPI binary under Ghostex's tools folder, downloaded when it isn't there yet.
/// Answers its path and version.
pub(crate) fn ensure(log: &Log) -> Result<(PathBuf, String), String> {
    let (os, arch) = platform()?;
    let tag = download::latest_release_tag(&format!("{REPO}/releases/latest"))?;
    let version = tag.trim_start_matches('v').to_string();
    let dir = tools_root().join("cliproxyapi").join(&version);
    let binary = dir.join(BINARY);
    if binary.is_file() {
        log.line(&format!("CLIProxyAPI {version} is already downloaded."));
        return Ok((binary, version));
    }
    let asset = format!("CLIProxyAPI_{version}_{os}_{arch}.tar.gz");
    let base = format!("{REPO}/releases/download/{tag}");
    let sums = download::get_text(&format!("{base}/checksums.txt"))?;
    let expected = download::checksum_for(&sums, &asset).ok_or_else(|| {
        format!(
            "CLIProxyAPI {version} lists no checksum for {asset}, so Ghostex did not install it."
        )
    })?;
    let scratch = download::Scratch::new()?;
    let archive = scratch.0.join(&asset);
    download::download(&format!("{base}/{asset}"), &archive, "CLIProxyAPI", log)?;
    download::verify(&archive, &expected, "CLIProxyAPI", log)?;
    let unpacked = scratch.0.join("unpacked");
    download::extract(&archive, &unpacked)?;
    let found = download::find_file(&unpacked, BINARY)
        .ok_or_else(|| format!("The CLIProxyAPI {version} download holds no {BINARY}."))?;
    let stage = scratch.0.join("stage");
    std::fs::create_dir_all(&stage).map_err(|error| error.to_string())?;
    std::fs::rename(&found, stage.join(BINARY)).map_err(|error| error.to_string())?;
    download::make_executable(&stage.join(BINARY))?;
    download::replace_path(&stage, &dir)?;
    log.line(&format!("Installed CLIProxyAPI {version}."));
    Ok((binary, version))
}

/// The version a CLIProxyAPI binary reports (`CLIProxyAPI Version: 8.1.1, …` at the top of its
/// help), if it says.
pub(crate) fn version_of(binary: &std::path::Path) -> Option<String> {
    let output = crate::platform::process::background_command(binary)
        .arg("-h")
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    text.lines().find_map(|line| {
        let rest = line.split("Version:").nth(1)?;
        Some(rest.split(',').next()?.trim().to_string())
    })
}
