use std::{env, fs, path::PathBuf};

#[path = "../../../server/build_windows_version.rs"]
mod windows_version;

fn main() {
    println!("cargo:rerun-if-env-changed=GHOSTEX_GPUI_MARKETING_VERSION");
    println!("cargo:rerun-if-changed=../../../server/build_windows_version.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let version = marketing_version();
    let info = windows_version::VersionInfo {
        file_description: "Ghostex Editor",
        product_name: "Ghostex",
        company_name: "Ghostex",
        internal_name: "GhostexEditor",
        original_filename: "GhostexEditor.exe",
        version_text: &version,
        version: windows_version::numeric_version(&version),
    };
    let path =
        PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("ghostex-editor-version.res");
    fs::write(&path, windows_version::version_resource_file(&info))
        .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
    println!("cargo:rustc-link-arg-bin=ghostex-editor={}", path.display());
}

fn marketing_version() -> String {
    if let Some(version) = env::var("GHOSTEX_GPUI_MARKETING_VERSION")
        .ok()
        .map(|version| version.trim().to_string())
        .filter(|version| !version.is_empty())
    {
        return version;
    }
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let package_json = manifest_dir.join("../../../package.json");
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
