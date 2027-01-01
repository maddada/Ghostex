//! Hex on macOS: `Hex.app` from the maker's release, its code signature checked, in Applications.

use std::path::Path;

use serde_json::Value;

use super::{alone, fetch, Phase, Run, Stop};
use crate::managed_tools::{download::Scratch, hex};

pub(super) fn install(manifest: &Value, home: &Path, run: &Run) -> Result<(), Stop> {
    let target = fetch::target(manifest, "macos-arm64")?;
    let part = fetch::fetch(&target, &fetch::saved_dir(), run)?;
    run.check()?;
    run.phase(Phase::Check);
    let scratch = Scratch::new().map_err(|error| Stop::failed("disk", error))?;
    let archive = scratch.0.join("Hex.zip");
    fetch::place(&part, &archive)?;
    alone(|| {
        hex::install_mac_zip(
            &archive,
            &target.version,
            &hex::mac_target_dir(home),
            &run.log,
        )
    })
    .map_err(|error| match error {
        hex::MacInstall::NotHex(detail) => Stop::unverified(detail),
        hex::MacInstall::Failed(message) => Stop::failed("install", message),
    })
}
