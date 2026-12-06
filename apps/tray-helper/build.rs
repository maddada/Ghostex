//! On Windows: a manifest asking for Common Controls 6, which has the task dialog the Stop server
//! window is (TaskDialogIndirect is not in the older comctl32 Windows loads without it), and the
//! program's version information.

use std::{env, fs, path::PathBuf};

#[path = "../../server/build_windows_version.rs"]
mod windows_version;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../server/build_windows_version.rs");
    println!("cargo:rerun-if-env-changed=GHOSTEX_GPUI_MARKETING_VERSION");
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        // link.exe (and lld-link) write the manifest into the program itself.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTDEPENDENCY:type='win32' \
             name='Microsoft.Windows.Common-Controls' version='6.0.0.0' \
             processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
        embed_version_info();
    }
}

/// CDXC:Tray 2026-12-06 WHY: ghostex-tray.exe reads "Ghostex" where Windows names the program
/// behind a tray icon (Settings > Personalization > Taskbar > Other system tray icons) and in Task
/// Manager, instead of its bare file name (WHY in server/build_windows_version.rs).
fn embed_version_info() {
    let version = marketing_version();
    let info = windows_version::VersionInfo {
        file_description: "Ghostex",
        product_name: "Ghostex",
        company_name: "Ghostex",
        internal_name: "ghostex-tray",
        original_filename: "ghostex-tray.exe",
        version_text: &version,
        version: windows_version::numeric_version(&version),
    };
    let path =
        PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("ghostex-tray-version.res");
    fs::write(&path, windows_version::version_resource_file(&info))
        .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
    println!("cargo:rustc-link-arg-bin=ghostex-tray={}", path.display());
}

/// The release's version (GHOSTEX_GPUI_MARKETING_VERSION), else the repository's package.json.
fn marketing_version() -> String {
    if let Some(version) = env::var("GHOSTEX_GPUI_MARKETING_VERSION")
        .ok()
        .map(|version| version.trim().to_string())
        .filter(|version| !version.is_empty())
    {
        return version;
    }
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let package_json = manifest_dir.join("../../package.json");
    println!("cargo:rerun-if-changed={}", package_json.display());
    let text = fs::read_to_string(&package_json)
        .unwrap_or_else(|error| panic!("read {}: {error}", package_json.display()));
    text.lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix("\"version\"")?;
            let rest = rest.trim_start().strip_prefix(':')?;
            let rest = rest.trim_start().strip_prefix('"')?;
            Some(rest.split('"').next()?.to_string())
        })
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| panic!("no \"version\" in {}", package_json.display()))
}
