//! Hex on Windows: the maker's Hex Setup, its Authenticode signature checked, run without windows
//! for the user's own account (no administrator).

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::{alone, fetch, Phase, Run, Stop};
use crate::managed_tools::{
    download::Scratch,
    platform::{self, Arch},
    run as command,
};

/// Whom Windows must name as the signer: the same exact name Hex's own updater requires
/// (`AUTHENTICODE_SIGNER` in its src/updater/windows.rs).
const SIGNER: &str = "Anomaly Innovations, Inc https://anoma.ly/";
const SETUP_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const SIGNATURE_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) fn install(manifest: &Value, run: &Run) -> Result<(), Stop> {
    let name = match platform::arch() {
        Some(Arch::Arm64) => "windows-arm64-setup",
        _ => "windows-x64-setup",
    };
    let target = fetch::target(manifest, name)?;
    let part = fetch::fetch(&target, &fetch::saved_dir(), run)?;
    run.check()?;
    run.phase(Phase::Check);
    let scratch = Scratch::new().map_err(|error| Stop::failed("disk", error))?;
    let setup = scratch.0.join("HexSetup.exe");
    fetch::place(&part, &setup)?;
    signed_by_hex(&setup)?;
    run.log.line("Hex's signature verified.");
    alone(|| {
        command::run(
            &setup,
            &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"],
            &[],
            &[],
            &run.log,
            SETUP_TIMEOUT,
        )
    })
    .map_err(|error| {
        Stop::failed(
            "install",
            "Hex's installer stopped before it finished. Try again.",
        )
        .detail(error)
    })
}

/// Windows' own check of the signature, and that the signer is Hex's maker.
fn signed_by_hex(setup: &Path) -> Result<(), Stop> {
    let mut check = crate::platform::process::background_command("powershell.exe");
    check
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$s = Get-AuthenticodeSignature -LiteralPath $env:GHOSTEX_HEX_SETUP; $s.Status; $s.SignerCertificate.GetNameInfo('SimpleName', $false)",
        ])
        .env("GHOSTEX_HEX_SETUP", setup)
        // A PowerShell 7 parent's module folders keep Windows PowerShell from loading this check.
        .env_remove("PSModulePath");
    let output = command::output_within(check, SIGNATURE_TIMEOUT).map_err(|_| {
        Stop::failed(
            "install",
            "Windows couldn't check Hex's signature, so nothing was installed. Try again.",
        )
    })?;
    if signature_is_hex(&output.stdout) {
        Ok(())
    } else {
        Err(Stop::unverified(format!(
            "Windows says about its signature: {}",
            output
                .stdout
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        )))
    }
}

/// PowerShell's two lines: the status (`Valid`), then the signer's name.
fn signature_is_hex(answer: &str) -> bool {
    let mut lines = answer
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    lines.next() == Some("Valid") && lines.next() == Some(SIGNER)
}
