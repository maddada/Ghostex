//! Hex on Linux: the maker's executable, its ed25519 release signature checked, put in the user's
//! own folders by a reviewed copy of Hex's install script (`install-linux.sh`). The system parts
//! Hex needs come from the distribution, after the desktop's own password prompt.

use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;

use super::{alone, fetch, Failure, Phase, Run, Stop};
use crate::managed_tools::{
    download::{self, Scratch},
    platform::{self, Arch},
    run as command, system_tools,
};

/// Hex's Linux release key (`.github/release/linux-signing.pub`), as SubjectPublicKeyInfo: a fixed
/// 12-byte ed25519 header, then the 32-byte key.
const SIGNING_KEY: &str = "MCowBQYDK2VwAyEAv60C5iII/xRLXJ0hx+ecfBbGkEKZpDfYVzAwB81P99g=";
pub(super) const SCRIPT: &str = include_str!("install-linux.sh");
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(3 * 60);

pub(super) fn install(
    manifest: &Value,
    home: &Path,
    add_parts: bool,
    run: &Run,
) -> Result<(), Stop> {
    let name = match platform::arch() {
        Some(Arch::Arm64) => "linux-arm64",
        _ => "linux-x64",
    };
    let target = fetch::target(manifest, name)?;
    let part = fetch::fetch(&target, &fetch::saved_dir(), run)?;
    run.check()?;
    run.phase(Phase::Check);
    let signature = fetch::fetch_small(&fetch::target(manifest, &format!("{name}-sig"))?)?;
    if !signed_by_hex(&target.sha256, &signature) {
        let _ = std::fs::remove_file(&part);
        return Err(Stop::unverified(
            "The file isn't signed with Hex's release key.",
        ));
    }
    run.log.line("Hex's signature verified.");
    download::make_executable(&part).map_err(|error| Stop::failed("disk", error))?;
    add_missing_parts(&part, add_parts, run)?;
    run.check()?;
    run.phase(Phase::Check);
    let scratch = Scratch::new().map_err(|error| Stop::failed("disk", error))?;
    let script = scratch.0.join("install-linux.sh");
    std::fs::write(&script, SCRIPT).map_err(|error| {
        Stop::failed(
            "disk",
            "Ghostex couldn't save the download on this computer.",
        )
        .detail(error.to_string())
    })?;
    let started_at_login = login_entries(home).iter().any(|entry| entry.exists());
    let (installed, said) = alone(|| {
        run_script(
            &script,
            "install",
            &[
                ("HEX_INSTALL_ARTIFACT", part.as_os_str()),
                ("HEX_INSTALL_VERSION", target.version.as_ref()),
            ],
            run,
        )
    });
    installed.map_err(|error| {
        let reason = super::last_words(&said);
        Stop::failed(
            "install",
            "Hex's installer stopped before it finished. Try again.",
        )
        .detail(if reason.is_empty() { error } else { reason })
    })?;
    if !started_at_login {
        for entry in login_entries(home) {
            let _ = std::fs::remove_file(entry);
        }
    }
    let _ = std::fs::remove_file(&part);
    Ok(())
}

/// The entries that start Hex with the computer: today's name, and an older Hex's.
///
/// CDXC:Dictate 2026-12-24 WHY: Hex's script writes this entry on every run, so an install turned "Launch at login" on, and an update turned it on again for whoever had it off. Ghostex opens Hex when it is needed, so the entry stays only where one was. `hex launch-at-login off` can't do this: it needs a running Hex.
fn login_entries(home: &Path) -> [PathBuf; 2] {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| home.join(".config"), PathBuf::from);
    ["anomaly.hex.desktop", "hex.desktop"].map(|name| config.join("autostart").join(name))
}

/// Runs the bundled script; answers how it ended and what it printed.
pub(super) fn run_script(
    script: &Path,
    verb: &str,
    env: &[(&str, &std::ffi::OsStr)],
    run: &Run,
) -> (Result<(), String>, String) {
    let (log, said) = super::recording_log(&run.log);
    let result = command::run(
        "/bin/sh",
        &[&script.to_string_lossy(), verb],
        env,
        &[],
        &log,
        SCRIPT_TIMEOUT,
    );
    let said = said.lock().map(|said| said.clone()).unwrap_or_default();
    (result, said)
}

/// The release signature covers the executable's SHA-256 under a fixed label.
fn signed_by_hex(sha256: &str, signature: &[u8]) -> bool {
    let Ok(key) = base64::engine::general_purpose::STANDARD.decode(SIGNING_KEY) else {
        return false;
    };
    let statement = format!("anomaly.hex.linux-artifact.v1\n{sha256}\n");
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &key[12..])
        .verify(statement.as_bytes(), signature)
        .is_ok()
}

/// What the dynamic linker can't find for `program`.
#[derive(Debug, Default, PartialEq, Eq)]
struct Missing {
    libraries: Vec<String>,
    /// The system's glibc is older than the one Hex was built against.
    old_system: bool,
}

fn missing(program: &Path) -> Missing {
    let mut check = crate::platform::process::background_command("ldd");
    check.arg(program).env("LC_ALL", "C");
    match command::output_within(check, command::PROBE_TIMEOUT) {
        Ok(output) => parse_ldd(&format!("{}\n{}", output.stdout, output.stderr)),
        Err(_) => Missing::default(),
    }
}

fn parse_ldd(text: &str) -> Missing {
    let mut missing = Missing::default();
    for line in text.lines().filter(|line| line.contains("not found")) {
        if line.contains("version `GLIBC") {
            missing.old_system = true;
        } else if let Some(library) = line.split_whitespace().next() {
            missing.libraries.push(library.to_string());
        }
    }
    missing
}

fn add_missing_parts(program: &Path, allowed: bool, run: &Run) -> Result<(), Stop> {
    let lacks = missing(program);
    if lacks.old_system {
        return Err(Stop::failed(
            "unsupported",
            "Hex needs a newer Linux: Debian 12, Ubuntu 23.04, Fedora 37 or later.",
        ));
    }
    if lacks.libraries.is_empty() {
        return Ok(());
    }
    let Some(packages) = packages_for(&lacks.libraries) else {
        return Err(Stop::failed(
            "missingParts",
            format!(
                "Hex needs parts your Linux doesn't have: {}. Add them with your package manager, then try again.",
                lacks.libraries.join(", ")
            ),
        ));
    };
    let names: Vec<&str> = packages.iter().map(String::as_str).collect();
    let in_background = system_tools::can_install_in_background();
    if !allowed || !in_background {
        return Err(Stop::Failed(Box::new(Failure {
            code: "missingParts",
            message: format!(
                "Your Linux doesn't have {}, which Hex needs.",
                packages.join(", ")
            ),
            detail: None,
            command: (!in_background)
                .then(|| system_tools::sudo_command(&names))
                .flatten(),
            parts: packages,
        })));
    }
    run.phase(Phase::Parts);
    alone(|| system_tools::install_packages(&names, &run.log)).map_err(|error| {
        Stop::Failed(Box::new(Failure {
            code: "missingParts",
            message: error,
            parts: packages.clone(),
            ..Failure::default()
        }))
    })?;
    match missing(program).libraries {
        left if left.is_empty() => Ok(()),
        left => Err(Stop::failed(
            "install",
            "Hex still misses a part of your Linux after adding them.",
        )
        .detail(format!("Not found: {}", left.join(", ")))),
    }
}

/// The library's package under pacman, apt, dnf and zypper; the first name the system knows is used.
///
/// CDXC:Dictate 2026-12-24 WHY: Hex's own script names only Arch packages, and one of them wrongly: Arch's `openssl` has moved on to version 4, so the libssl.so.3 Hex needs is in `openssl-3` there.
const PACKAGES: [(&str, &[&str], &[&str], &[&str], &[&str]); 6] = [
    (
        "libssl.so.3",
        &["openssl-3", "openssl"],
        &["libssl3t64", "libssl3"],
        &["openssl-libs"],
        &["libopenssl3"],
    ),
    (
        "libcrypto.so.3",
        &["openssl-3", "openssl"],
        &["libssl3t64", "libssl3"],
        &["openssl-libs"],
        &["libopenssl3"],
    ),
    (
        "libxkbcommon.so.0",
        &["libxkbcommon"],
        &["libxkbcommon0"],
        &["libxkbcommon"],
        &["libxkbcommon0"],
    ),
    (
        "libvulkan.so.1",
        &["vulkan-icd-loader"],
        &["libvulkan1"],
        &["vulkan-loader"],
        &["libvulkan1"],
    ),
    (
        "libasound.so.2",
        &["alsa-lib"],
        &["libasound2t64", "libasound2"],
        &["alsa-lib"],
        &["libasound2"],
    ),
    (
        "libstdc++.so.6",
        &["gcc-libs"],
        &["libstdc++6"],
        &["libstdc++"],
        &["libstdc++6"],
    ),
];

/// The packages that hold `libraries` here, or `None` when Ghostex doesn't know one of them.
fn packages_for(libraries: &[String]) -> Option<Vec<String>> {
    let manager = system_tools::package_manager()?;
    let mut packages: Vec<String> = Vec::new();
    for library in libraries {
        let (_, pacman, apt, dnf, zypper) = PACKAGES.iter().find(|(name, ..)| name == library)?;
        let names = match manager {
            "pacman" => pacman,
            "apt-get" => apt,
            "dnf" | "yum" => dnf,
            "zypper" => zypper,
            _ => return None,
        };
        let name = names
            .iter()
            .find(|name| names.len() == 1 || known(manager, name))
            .or(names.last())?;
        if !packages.iter().any(|package| package == name) {
            packages.push(name.to_string());
        }
    }
    Some(packages)
}

/// Whether the package lists on this computer have `name`.
fn known(manager: &str, name: &str) -> bool {
    let mut query = crate::platform::process::background_command(match manager {
        "pacman" => "pacman",
        _ => "apt-cache",
    });
    query.args(match manager {
        "pacman" => ["-Si", name],
        _ => ["show", name],
    });
    command::output_within(query, command::PROBE_TIMEOUT)
        .is_ok_and(|output| output.status.success())
}
