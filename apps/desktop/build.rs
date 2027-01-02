use sha2::{Digest as _, Sha256};
use std::{
    env,
    fmt::Write as _,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
};

const GPUI_MACOS_DEPLOYMENT_TARGET_FLAG: &str = "-mmacosx-version-min=15.0";
const LIBGHOSTTY_VT_BUILD_SCRIPT: &str = "scripts/build-libghostty-vt.sh";
const CRASH_CATCHER_BUILD_SCRIPT: &str = "scripts/build-crash-catcher.sh";
const MACOS_ZIG_SDK_SCRIPT: &str = "scripts/macos-zig-sdk.sh";
const WINDOWS_APP_ICON_SOURCE: &str = "resources/AppIcon.appiconset/icon_512x512.png";
const WINDOWS_APP_ICON_SIZES: [u32; 5] = [16, 32, 64, 128, 256];

struct LibGhosttyVtBuild {
    archive: PathBuf,
    themes_dir: PathBuf,
}

/// The CEF component's version, `GHOSTEX_CEF_COMPONENT_VERSION`: the CEF build plus the suffix of
/// cef-distribution.json, which names the build the release scripts package.
///
/// CDXC:CefRuntime 2026-12-27 WHY:
/// Component tags are immutable, and a Ghostex keeps a browser whose version matches its own. The build with the video decoders has the same CEF version as the official one shipped before it, so without a name of its own an updated Ghostex would keep the browser it had, and a Ghostex gone back to would find a browser it never sealed.
/// SEE-ALSO: scripts/fetch-cef.mjs, scripts/cef-distribution.sh (`ghostex_cef_component_version`), scripts/build-windows-app.ps1.
fn emit_cef_component_version() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let target = env::var("TARGET").expect("TARGET").replace('-', "_");
    let bindings = manifest_dir
        .join("../../.dependencies/cef-rs/sys/src/bindings")
        .join(format!("{target}.rs"));
    let source = fs::read_to_string(&bindings).unwrap_or_else(|error| {
        panic!(
            "failed to read the pinned CEF bindings {}: {error}",
            bindings.display()
        )
    });
    let raw_version = source
        .lines()
        .find_map(|line| {
            line.strip_prefix("pub const CEF_VERSION:")
                .and_then(|value| value.split_once("= b\"").map(|(_, value)| value))
                .and_then(|value| value.strip_suffix("\\0\";"))
        })
        .expect("pinned CEF bindings do not define CEF_VERSION");
    let mut component_version: String = raw_version
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
                character
            } else {
                '-'
            }
        })
        .collect();
    let pin_path = manifest_dir.join("cef-distribution.json");
    let pin: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&pin_path).expect("read cef-distribution.json"))
            .expect("cef-distribution.json is JSON");
    assert_eq!(
        pin["cefVersion"], raw_version,
        "cef-distribution.json pins another CEF build than the cef-rs bindings"
    );
    component_version.push_str(
        pin["componentSuffix"]
            .as_str()
            .expect("cef-distribution.json has a componentSuffix"),
    );
    println!("cargo:rerun-if-changed={}", pin_path.display());
    println!("cargo:rerun-if-changed={}", bindings.display());
    println!("cargo:rustc-env=GHOSTEX_CEF_COMPONENT_VERSION={component_version}");
    // The exact string libcef reports (cef_version_full), checked against a libcef.so found
    // outside the component store (src/cef_library_version.rs).
    println!("cargo:rustc-env=GHOSTEX_CEF_VERSION={raw_version}");
}

/// Writes `OUT_DIR/libcef_stubs.rs` for src/cef/linux_libcef_loader.rs: one jump stub for every
/// libcef function the pinned cef-rs bindings declare, each jumping through its slot in
/// `LIBCEF_FUNCTION_SLOTS`, plus the names the loader looks up with `dlsym`.
///
/// CDXC:CefRuntime 2026-12-03 WHY:
/// The Linux app has to start without libcef.so (the web runtime is a download, and a DT_NEEDED
/// libcef made the separate `Ghostex` setup program necessary). cef-rs links `-lcef` and offers a
/// loader only on macOS (CEF's own libcef_dll_dylib.cc, which the Linux distribution does not
/// ship). These stubs are the Linux counterpart of Windows' `/DELAYLOAD:libcef.dll`: the binary's
/// own objects define every `cef_*` symbol, so rustc's `--as-needed` drops libcef.so from its
/// DT_NEEDED list, and `load_libcef` fills the slots from the downloaded component before the
/// first CEF call. A stub only jumps, so it works for every signature without knowing it. The
/// stubs are hidden: exported, they would sit ahead of libcef's own functions in the global scope
/// that `RTLD_GLOBAL` loads it into, and libcef's calls to its own API would bind to them.
fn generate_linux_libcef_stubs(manifest_dir: &Path) {
    let target = env::var("TARGET").expect("TARGET").replace('-', "_");
    let bindings = manifest_dir
        .join("../../.dependencies/cef-rs/sys/src/bindings")
        .join(format!("{target}.rs"));
    let source = fs::read_to_string(&bindings).unwrap_or_else(|error| {
        panic!(
            "failed to read the pinned CEF bindings {}: {error}",
            bindings.display()
        )
    });
    let mut names: Vec<&str> = source
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("pub fn cef_"))
        .filter_map(|rest| rest.split_once('(').map(|(name, _)| name.trim()))
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '_')
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    assert!(
        names.contains(&"api_hash") && names.contains(&"initialize"),
        "the pinned CEF bindings {} declare no libcef functions",
        bindings.display()
    );
    let arch = env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH");
    let mut stubs = String::new();
    for (index, name) in names.iter().enumerate() {
        let offset = index * 8;
        let jump = match arch.as_str() {
            "x86_64" => format!("    \"jmp qword ptr [rip + {{slots}} + {offset}]\",\n"),
            "aarch64" => format!(
                "    \"adrp x16, {{slots}} + {offset}\",\n    \"ldr x16, [x16, :lo12:{{slots}} + {offset}]\",\n    \"br x16\",\n"
            ),
            other => panic!("no libcef stubs for the {other} architecture"),
        };
        write!(
            stubs,
            "    \".p2align 4\",\n    \".globl cef_{name}\",\n    \".hidden cef_{name}\",\n    \".type cef_{name}, %function\",\n    \"cef_{name}:\",\n{jump}    \".size cef_{name}, . - cef_{name}\",\n"
        )
        .expect("write to String");
    }
    let names_list = names
        .iter()
        .map(|name| format!("    c\"cef_{name}\",\n"))
        .collect::<String>();
    let generated = format!(
        "// Generated by apps/desktop/build.rs (generate_linux_libcef_stubs) from {bindings}.\n\
         pub(super) const LIBCEF_FUNCTION_COUNT: usize = {count};\n\
         pub(super) const LIBCEF_FUNCTION_NAMES: [&::std::ffi::CStr; LIBCEF_FUNCTION_COUNT] = [\n{names_list}];\n\
         ::std::arch::global_asm!(\n    \".pushsection .text.ghostex_libcef_stubs, \\\"ax\\\", %progbits\",\n{stubs}    \".popsection\",\n    slots = sym LIBCEF_FUNCTION_SLOTS,\n);\n",
        bindings = bindings
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        count = names.len(),
    );
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("libcef_stubs.rs");
    fs::write(&out, generated)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", out.display()));
    emit_linux_cef_api_hash();
}

/// Sets `GHOSTEX_CEF_API_HASH` to the Linux `CEF_API_HASH_<n>` of the distribution's
/// `CEF_API_VERSION_LAST`: what `cef_api_hash(CEF_API_VERSION_LAST, 0)` returns from exactly this
/// CEF build, which the libcef loader requires before it uses a library (src/cef/linux_libcef_loader.rs).
fn emit_linux_cef_api_hash() {
    let cef_dir = env::var("DEP_CEF_DLL_WRAPPER_CEF_DIR")
        .expect("cef-dll-sys did not report its CEF distribution (DEP_CEF_DLL_WRAPPER_CEF_DIR)");
    let header = Path::new(&cef_dir).join("include/cef_api_versions.h");
    println!("cargo:rerun-if-changed={}", header.display());
    let text = fs::read_to_string(&header)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", header.display()));
    let last = text
        .lines()
        .find_map(|line| line.strip_prefix("#define CEF_API_VERSION_LAST CEF_API_VERSION_"))
        .map(str::trim)
        .unwrap_or_else(|| panic!("{} defines no CEF_API_VERSION_LAST", header.display()));
    let wanted = format!("#define CEF_API_HASH_{last} ");
    let mut platform = "";
    let mut hash = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line
            .strip_prefix("#if defined(")
            .or_else(|| line.strip_prefix("#elif defined("))
        {
            platform = rest.trim_end_matches(')');
        } else if line.starts_with("#endif") {
            platform = "";
        } else if platform == "OS_LINUX" {
            if let Some(value) = line.strip_prefix(&wanted) {
                hash = Some(value.trim().trim_matches('"').to_string());
            }
        }
    }
    let hash = hash
        .filter(|hash| hash.len() == 40 && hash.chars().all(|c| c.is_ascii_hexdigit()))
        .unwrap_or_else(|| panic!("{} has no Linux hash for API {last}", header.display()));
    println!("cargo:rustc-env=GHOSTEX_CEF_API_HASH={hash}");
}

/*
CDXC:Terminal 2026-07-03:
Phase 1 GPUI-composited terminals parse VT bytes through libghostty-vt, so
cargo builds must produce that static archive from the vendored ghostty tree
instead of assuming a manually built artifact. The build script owns Zig
version selection and macOS SDK redirection; this function only runs it with
an OUT_DIR install prefix and returns the archive path for direct link-arg
linking, the same mechanism used for the crash catcher below.
*/
fn build_libghostty_vt(manifest_dir: &Path) -> LibGhosttyVtBuild {
    let script = manifest_dir.join(LIBGHOSTTY_VT_BUILD_SCRIPT);
    let ghostty_dir = manifest_dir.join("../../.dependencies/ghostty");
    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rerun-if-changed={MACOS_ZIG_SDK_SCRIPT}");
    emit_libghostty_vt_rerun_hints(&ghostty_dir);

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let prefix = out_dir.join("libghostty-vt");
    let status = Command::new(&script)
        .arg(&prefix)
        .status()
        .unwrap_or_else(|error| panic!("failed to run {}: {error}", script.display()));
    assert!(
        status.success(),
        "{} failed with {status}",
        script.display()
    );

    let archive = prefix.join("lib/libghostty-vt.a");
    assert!(
        archive.is_file(),
        "libghostty-vt build did not produce {}",
        archive.display()
    );
    LibGhosttyVtBuild {
        archive,
        themes_dir: prefix.join("share/ghostty/themes"),
    }
}

/// The two libraries of the Mac app's crash catcher (src/crash_report/catcher.rs), for the architecture being built.
fn build_crash_catcher(manifest_dir: &Path) -> [PathBuf; 2] {
    let script = manifest_dir.join(CRASH_CATCHER_BUILD_SCRIPT);
    let packages = manifest_dir.join("../../.dependencies/ghostty/pkg");
    println!("cargo:rerun-if-changed={}", script.display());
    for package in ["sentry", "breakpad", "apple-sdk"] {
        println!(
            "cargo:rerun-if-changed={}",
            packages.join(package).display()
        );
    }

    let prefix = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("crash-catcher");
    let arch = env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH");
    let status = Command::new(&script)
        .arg(&prefix)
        .arg(format!("{arch}-macos.15.0"))
        .status()
        .unwrap_or_else(|error| panic!("failed to run {}: {error}", script.display()));
    assert!(
        status.success(),
        "{} failed with {status}",
        script.display()
    );

    ["libsentry.a", "libbreakpad.a"].map(|name| {
        let archive = prefix.join("lib").join(name);
        assert!(
            archive.is_file(),
            "the crash catcher build did not produce {}",
            archive.display()
        );
        archive
    })
}

fn emit_libghostty_vt_rerun_hints(ghostty_dir: &Path) {
    println!(
        "cargo:rerun-if-changed={}",
        ghostty_dir.join("build.zig").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        ghostty_dir.join("build.zig.zon").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        ghostty_dir.join("src").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        ghostty_dir.join("include").display()
    );
    println!("cargo:rerun-if-env-changed=GHOSTEX_ZIG");
    println!("cargo:rerun-if-env-changed=ZIG");
    println!("cargo:rerun-if-env-changed=MISE_DATA_DIR");
}

/// CDXC:Build 2026-10-26 WHY: Zig is resolved here exactly as in tooling/zig-toolchain.sh (which holds the full rationale), so a plain build finds the required Zig when PATH `zig` is another version and never builds with the wrong one. The series is the vendored Ghostty's `.minimum_zig_version`; GHOSTEX_ZIG, then ZIG, must be that series when set; then PATH `zig`, Homebrew, /usr/local, mise installs, ~/apps tarballs and build/toolchains are searched; no match fails with an install hint.
/// SEE-ALSO: tooling/zig-toolchain.sh, tooling/xtask/src/util.rs (find_zig), server/package-remote-linux.mjs (resolveZigBinary).
fn find_zig(repo_root: &Path) -> String {
    let zon_path = repo_root.join(".dependencies/ghostty/build.zig.zon");
    let zon = std::fs::read_to_string(&zon_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", zon_path.display()));
    let series = zon
        .lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix(".minimum_zig_version")?;
            let (_, value) = rest.split_once('"')?;
            let mut parts = value.split('.');
            Some(format!("{}.{}", parts.next()?, parts.next()?))
        })
        .unwrap_or_else(|| panic!("no .minimum_zig_version in {}", zon_path.display()));
    let version_of = |candidate: &str| -> Option<String> {
        let output = Command::new(candidate).arg("version").output().ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let wanted = format!("{series}.");
    for name in ["GHOSTEX_ZIG", "ZIG"] {
        let Some(value) = env::var(name).ok().filter(|value| !value.is_empty()) else {
            continue;
        };
        match version_of(&value) {
            Some(version) if version.starts_with(&wanted) => return value,
            version => panic!(
                "{name}={value} is not a Zig {series}.x binary (it reports: {}). Point {name} at Zig {series}.x, or unset it so the build finds one.",
                version.as_deref().unwrap_or("unavailable")
            ),
        }
    }
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    let mise_zig = env::var_os("MISE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share/mise"))
        .join("installs/zig");
    let globbed = |dir: &Path, keep: &dyn Fn(&str) -> bool, suffix: &[&str]| -> Vec<String> {
        let mut entries: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| keep(&entry.file_name().to_string_lossy()))
            .map(|entry| {
                suffix
                    .iter()
                    .fold(entry.path(), |path, part| path.join(part))
                    .display()
                    .to_string()
            })
            .collect();
        // Newest patch release of the series first (by the numbers in the
        // path), so installing 0.17.1 beside 0.17.0 moves the build onto it.
        entries.sort_by_key(|path| {
            std::cmp::Reverse(
                path.split(|c: char| !c.is_ascii_digit())
                    .filter_map(|part| part.parse::<u64>().ok())
                    .collect::<Vec<_>>(),
            )
        });
        entries
    };
    let in_series = |name: &str| name.starts_with(&wanted);
    let tarball = |name: &str| name.starts_with("zig-") && name.contains(&format!("-{wanted}"));
    let toolchain = |name: &str| name.starts_with(&format!("zig-{wanted}"));
    let mut candidates = vec![
        "zig".to_string(),
        format!("/opt/homebrew/opt/zig@{series}/bin/zig"),
        "/opt/homebrew/bin/zig".to_string(),
        format!("/usr/local/opt/zig@{series}/bin/zig"),
        "/usr/local/bin/zig".to_string(),
    ];
    candidates.extend(globbed(&mise_zig, &in_series, &["bin", "zig"]));
    candidates.extend(globbed(&mise_zig, &in_series, &["zig"]));
    candidates.extend(globbed(&home.join("apps"), &tarball, &["zig"]));
    candidates.extend(globbed(
        &repo_root.join("build/toolchains"),
        &toolchain,
        &["zig"],
    ));
    candidates.extend(globbed(
        &repo_root.join("build/toolchains"),
        &toolchain,
        &["zig.exe"],
    ));
    for candidate in candidates {
        if version_of(&candidate).is_some_and(|version| version.starts_with(&wanted)) {
            return candidate;
        }
    }
    panic!(
        "Zig {series}.x is required (the vendored Ghostty's minimum_zig_version), and none was found on PATH, in Homebrew, mise, ~/apps or build/toolchains. Install it with `mise install zig@{series}.0` (or Homebrew's zig when it is {series}), or set GHOSTEX_ZIG to a Zig {series}.x binary."
    );
}

/*
CDXC:Release 2026-10-19 DECISION: "Yes, cache its output": the Windows release jobs reuse the libghostty-vt library between releases instead of building it with Zig every time (6.8 minutes of the ARM64 critical path in run 39305668478, where the x64 Zig runs under emulation because native ARM64 Zig 0.16.0 crashes). The workflow restores GHOSTEX_LIBGHOSTTY_VT_CACHE_DIR by the exact key it passes as GHOSTEX_LIBGHOSTTY_VT_CACHE_KEY, which covers every input of the build: the Ghostty gitlink (its sources, build files, packages and patches), this file (target, optimize and cpu flags), the Zig pin and the runner image (the MSVC and Windows SDK headers Zig compiles against). A folder stamped with another key, or a stamp without the library, fails the build instead of being used; an empty folder builds as before and is filled for the next release. Unset, nothing changes.
*/
fn cached_libghostty_vt(manifest_dir: &Path, archive_relative_path: &str) -> LibGhosttyVtBuild {
    println!("cargo:rerun-if-env-changed=GHOSTEX_LIBGHOSTTY_VT_CACHE_DIR");
    println!("cargo:rerun-if-env-changed=GHOSTEX_LIBGHOSTTY_VT_CACHE_KEY");
    let setting = |name: &str| env::var(name).ok().filter(|value| !value.is_empty());
    let (cache_dir, key) = match (
        setting("GHOSTEX_LIBGHOSTTY_VT_CACHE_DIR"),
        setting("GHOSTEX_LIBGHOSTTY_VT_CACHE_KEY"),
    ) {
        (Some(cache_dir), Some(key)) => (PathBuf::from(cache_dir), key),
        (None, None) => return build_libghostty_vt_with_zig(manifest_dir, archive_relative_path),
        _ => panic!(
            "GHOSTEX_LIBGHOSTTY_VT_CACHE_DIR and GHOSTEX_LIBGHOSTTY_VT_CACHE_KEY must be set together"
        ),
    };
    let stamp = cache_dir.join("cache-key");
    let cached_archive = cache_dir.join(archive_relative_path);
    let cached_themes = cache_dir.join("share/ghostty/themes");
    let out_archive = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"))
        .join("libghostty-vt")
        .join(archive_relative_path);
    if stamp.exists() {
        emit_libghostty_vt_rerun_hints(&manifest_dir.join("../../.dependencies/ghostty"));
        let stored = fs::read_to_string(&stamp)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", stamp.display()));
        assert!(
            stored.trim() == key,
            "{} holds libghostty-vt for key {}, not {key}",
            cache_dir.display(),
            stored.trim()
        );
        assert!(
            cached_archive.is_file() && cached_themes.is_dir(),
            "{} is stamped {key} but lacks {} or share/ghostty/themes",
            cache_dir.display(),
            archive_relative_path
        );
        fs::create_dir_all(out_archive.parent().expect("archive parent"))
            .expect("failed to create Cargo libghostty-vt output directory");
        fs::copy(&cached_archive, &out_archive)
            .unwrap_or_else(|error| panic!("failed to copy {}: {error}", cached_archive.display()));
        println!("cargo:warning=libghostty-vt cache hit ({key}); Zig build skipped");
        return LibGhosttyVtBuild {
            archive: out_archive,
            themes_dir: cached_themes,
        };
    }
    if cache_dir.exists() {
        // Only an empty folder may stand in for a miss.
        fs::remove_dir(&cache_dir).unwrap_or_else(|error| {
            panic!(
                "{} has no cache-key stamp but is not empty ({error}); refusing a partial libghostty-vt cache",
                cache_dir.display()
            )
        });
    }
    let build = build_libghostty_vt_with_zig(manifest_dir, archive_relative_path);
    // Filled beside the cache folder and renamed into place, so a build the
    // stdout watchdog kills mid-copy never leaves a folder that looks complete.
    let staging = cache_dir.with_extension("partial");
    if staging.exists() {
        fs::remove_dir_all(&staging)
            .unwrap_or_else(|error| panic!("failed to remove {}: {error}", staging.display()));
    }
    let staged_archive = staging.join(archive_relative_path);
    fs::create_dir_all(staged_archive.parent().expect("archive parent"))
        .expect("failed to create the libghostty-vt cache directory");
    fs::copy(&build.archive, &staged_archive)
        .unwrap_or_else(|error| panic!("failed to copy {}: {error}", build.archive.display()));
    copy_dir_files(&build.themes_dir, &staging.join("share/ghostty/themes"));
    fs::write(staging.join("cache-key"), &key)
        .unwrap_or_else(|error| panic!("failed to write the libghostty-vt cache key: {error}"));
    fs::create_dir_all(cache_dir.parent().expect("cache parent"))
        .expect("failed to create the libghostty-vt cache parent directory");
    fs::rename(&staging, &cache_dir)
        .unwrap_or_else(|error| panic!("failed to move {} into place: {error}", staging.display()));
    println!("cargo:warning=libghostty-vt cache miss ({key}); built with Zig and stored");
    build
}

fn copy_dir_files(source: &Path, destination: &Path) {
    fs::create_dir_all(destination)
        .unwrap_or_else(|error| panic!("failed to create {}: {error}", destination.display()));
    for entry in fs::read_dir(source)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", source.display()))
    {
        let path = entry.expect("directory entry").path();
        let target = destination.join(path.file_name().expect("file name"));
        if path.is_dir() {
            copy_dir_files(&path, &target);
        } else {
            fs::copy(&path, &target)
                .unwrap_or_else(|error| panic!("failed to copy {}: {error}", path.display()));
        }
    }
}

/*
CDXC:PlatformSupport 2026-07-04:
Windows and Linux builds need only libghostty-vt (the GPUI terminal engine);
the crash catcher, ObjC shims, and Apple frameworks are macOS-only by
design. Zig cross-compiles natively and the vendored ghostty build already
emits the static lib under both names (`lib/ghostty-vt-static.lib` on
Windows, avoiding the DLL import-lib collision; `lib/libghostty-vt.a`
elsewhere — see .dependencies/ghostty/build.zig), so this hook invokes zig directly
instead of the macOS bash script (which exists only to pick a Zig 0.17.x
binary and redirect the Xcode SDK, both meaningless off macOS).
Zig resolution: `find_zig`, the same order as every other build path.
NEEDS-DEVICE-VERIFY: written from code-reading on macOS, never executed on
Windows or Linux hardware.
*/
fn build_libghostty_vt_with_zig(
    manifest_dir: &Path,
    archive_relative_path: &str,
) -> LibGhosttyVtBuild {
    let ghostty_dir = manifest_dir.join("../../.dependencies/ghostty");
    emit_libghostty_vt_rerun_hints(&ghostty_dir);

    let zig = find_zig(&manifest_dir.join("../.."));
    let version = ghostty_app_version(&ghostty_dir);
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let prefix = out_dir.join("libghostty-vt");
    let is_windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let cargo_target = env::var("TARGET").expect("TARGET");
    let (build_prefix, prefix_arg) = if is_windows {
        let relative = PathBuf::from("zig-out").join(format!("ghostex-gpui-vt-{cargo_target}"));
        (ghostty_dir.join(&relative), relative)
    } else {
        (prefix.clone(), prefix.clone())
    };
    let optimize = if is_windows && cargo_target == "aarch64-pc-windows-msvc" {
        // Zig's ReleaseSafe Windows ARM64 stack-trace implementation fails
        // to compile in std.debug.SelfInfo.Windows due to an invalid
        // pointer-alignment cast (0.16, and still in 0.17.0). Production
        // ARM64 archives do not need that debug-only path.
        "ReleaseFast"
    } else {
        "ReleaseSafe"
    };
    let mut command = Command::new(&zig);
    command.current_dir(&ghostty_dir).arg("build");
    if cfg!(windows) {
        command.env("PATH", zig_build_path_without_untrusted_mount_points());
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let zig_target = match cargo_target.as_str() {
            "x86_64-unknown-linux-gnu" => "x86_64-linux-gnu",
            "aarch64-unknown-linux-gnu" => "aarch64-linux-gnu",
            target => panic!("unsupported Linux libghostty-vt target: {target}"),
        };
        // CDXC:Build 2026-10-04 WHY: #190: Zig's native CPU default can put
        // unconditional AVX-512 in compiler_rt memcpy on release builders.
        command.arg(format!("-Dtarget={zig_target}"));
        command.arg("-Dcpu=baseline");
    }
    if is_windows {
        // Release runners use Zig's stable x64 Windows host binary, including
        // under Windows 11 ARM emulation. Keep the archive architecture tied
        // explicitly to Cargo instead of allowing Zig to inherit its host.
        let zig_target = match cargo_target.as_str() {
            "aarch64-pc-windows-msvc" => "aarch64-windows-msvc",
            "x86_64-pc-windows-msvc" => "x86_64-windows-msvc",
            target => panic!("unsupported Windows libghostty-vt target: {target}"),
        };
        command.arg(format!("-Dtarget={zig_target}"));
        if !cfg!(windows) {
            // CDXC:Build 2026-12-19 WHY: cross-compiling on Linux (cargo-xwin, for the winvm VM),
            // Zig cannot find the MSVC and Windows SDK headers in the registry as it does on
            // Windows, so a Zig libc file names cargo-xwin's copies of them: `--libc` for the
            // compile steps, GHOSTTY_WINDOWS_LIBC for the translate-c runs `--libc` does not
            // reach (.dependencies/ghostty-patches/0009-translate-c-windows-cross-libc.patch).
            println!("cargo:rerun-if-env-changed=GHOSTEX_ZIG_WINDOWS_LIBC");
            let libc = env::var("GHOSTEX_ZIG_WINDOWS_LIBC").unwrap_or_else(|_| {
                panic!(
                    "cross-compiling libghostty-vt for {cargo_target} needs GHOSTEX_ZIG_WINDOWS_LIBC: a Zig libc file naming the MSVC and Windows SDK include and lib folders"
                )
            });
            command
                .env("GHOSTTY_WINDOWS_LIBC", &libc)
                .arg("--libc")
                .arg(&libc);
        }
    }
    let status = command
        .arg(format!("-Dversion-string={version}"))
        .arg("-Demit-lib-vt=true")
        .arg("-Demit-xcframework=false")
        // Off by default for Windows since libghostty-vt 1.1.0; the table below embeds them.
        .arg("-Demit-themes=true")
        .arg(format!("-Doptimize={optimize}"))
        .arg("--prefix")
        .arg(&prefix_arg)
        .status()
        .unwrap_or_else(|error| panic!("failed to run {zig} build: {error}"));
    assert!(status.success(), "{zig} build failed with {status}");

    let built_archive = build_prefix.join(archive_relative_path);
    assert!(
        built_archive.is_file(),
        "libghostty-vt build did not produce {}",
        built_archive.display()
    );
    if is_windows {
        let status = Command::new(&zig)
            .args(["ar", "d"])
            .arg(&built_archive)
            .arg("compiler_rt.obj")
            .status()
            .unwrap_or_else(|error| {
                panic!(
                    "failed to strip compiler_rt.obj from {}: {error}",
                    built_archive.display()
                )
            });
        assert!(
            status.success(),
            "failed to strip compiler_rt.obj from {}: {status}",
            built_archive.display()
        );
        let archive = prefix.join(archive_relative_path);
        std::fs::create_dir_all(archive.parent().expect("archive parent"))
            .expect("failed to create Cargo libghostty-vt output directory");
        std::fs::copy(&built_archive, &archive).unwrap_or_else(|error| {
            panic!(
                "failed to copy {} to {}: {error}",
                built_archive.display(),
                archive.display()
            )
        });
        return LibGhosttyVtBuild {
            archive,
            themes_dir: build_prefix.join("share/ghostty/themes"),
        };
    }
    LibGhosttyVtBuild {
        archive: built_archive,
        themes_dir: build_prefix.join("share/ghostty/themes"),
    }
}

/// CDXC:PlatformSupport 2026-10-03 WHY: A Windows process running with the RedirectionGuard mitigation (EnforceRedirectionTrust, inherited by every child, including agent sessions started under a gxserver that has it) may not traverse junctions a non-admin created, such as the Codex and cua-driver `bin` folders on PATH. Zig 0.16 opens every PATH folder while looking up `pkg-config`, maps the resulting STATUS_UNTRUSTED_MOUNT_POINT to `error.Unexpected` and aborts the whole libghostty-vt build (`translate-c wuffs_c.h … error: Unexpected`, `NTSTATUS=0xc00004bc`) instead of skipping the folder. Those folders are unusable to this process tree anyway, so zig gets PATH without exactly them and Cargo prints which ones were dropped.
fn zig_build_path_without_untrusted_mount_points() -> std::ffi::OsString {
    const ERROR_UNTRUSTED_MOUNT_POINT: i32 = 448;
    let path = env::var_os("PATH").unwrap_or_default();
    let entries: Vec<PathBuf> = env::split_paths(&path)
        .filter(|entry| {
            let untrusted = std::fs::read_dir(entry).is_err_and(|error| {
                error.raw_os_error() == Some(ERROR_UNTRUSTED_MOUNT_POINT)
            });
            if untrusted {
                println!(
                    "cargo:warning=leaving {} out of zig's PATH: it goes through a junction this process may not traverse (Windows RedirectionGuard), which makes zig abort",
                    entry.display()
                );
            }
            !untrusted
        })
        .collect();
    env::join_paths(entries).expect("PATH entries came from PATH")
}

/// Generate a compact Rust lookup table from Ghostty's audited theme files.
/// The files are fetched and installed by the same pinned Zig dependency that
/// builds libghostty-vt, so macOS, Windows, and Linux all compile the exact
/// theme definitions represented by Ghostex's Settings picker.
///
/// CDXC:Theming 2026-11-01 WHY:
/// The theme presets' palettes (`.dependencies/theme-presets/palettes/`, the projects' own
/// colours rather than the collection's adaptations) join the same table, so every platform
/// resolves them offline exactly like a bundled Ghostty theme. Their `Ghostex ` names never
/// replace a collection theme; a clash fails the build.
fn generate_embedded_ghostty_themes(themes_dir: &Path) {
    let mut theme_paths = std::fs::read_dir(themes_dir)
        .unwrap_or_else(|error| {
            panic!(
                "failed to read installed Ghostty themes at {}: {error}",
                themes_dir.display()
            )
        })
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    assert!(
        !theme_paths.is_empty(),
        "Ghostty theme install produced no files at {}",
        themes_dir.display()
    );
    let preset_palettes_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
            .join("../../.dependencies/theme-presets/palettes");
    println!("cargo:rerun-if-changed={}", preset_palettes_dir.display());
    let preset_palettes = std::fs::read_dir(&preset_palettes_dir)
        .unwrap_or_else(|error| {
            panic!(
                "failed to read the theme preset palettes at {}: {error}",
                preset_palettes_dir.display()
            )
        })
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    for path in &preset_palettes {
        println!("cargo:rerun-if-changed={}", path.display());
        let name = path.file_name();
        assert!(
            !theme_paths.iter().any(|theme| theme.file_name() == name),
            "theme preset palette {} has the name of a bundled Ghostty theme",
            path.display()
        );
    }
    theme_paths.extend(preset_palettes);
    theme_paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let mut generated = String::from(
        "fn embedded_ghostty_theme_source(name: &str) -> Option<&'static str> {\n    match name {\n",
    );
    for path in theme_paths {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_else(|| panic!("Ghostty theme name is not UTF-8: {}", path.display()));
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        writeln!(generated, "        {name:?} => Some({source:?}),").unwrap();
    }
    generated.push_str("        _ => None,\n    }\n}\n");

    let output =
        PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("embedded_ghostty_themes.rs");
    std::fs::write(&output, generated)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", output.display()));
}

/// Same version resolution as scripts/build-libghostty-vt.sh: the first
/// `.version = "…"` line in ghostty's build.zig.zon.
fn ghostty_app_version(ghostty_dir: &Path) -> String {
    let zon_path = ghostty_dir.join("build.zig.zon");
    let zon = std::fs::read_to_string(&zon_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", zon_path.display()));
    zon.lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix(".version")?;
            let (_, value) = rest.split_once('"')?;
            let (version, _) = value.split_once('"')?;
            Some(version.to_string())
        })
        .unwrap_or_else(|| {
            panic!(
                "could not resolve Ghostty app version from {}",
                zon_path.display()
            )
        })
}

fn gpui_macos_objc_build() -> cc::Build {
    // Match the bundle's LSMinimumSystemVersion even when building on a newer host.
    let mut build = cc::Build::new();
    build
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .flag("-Wno-deprecated-declarations")
        .flag(GPUI_MACOS_DEPLOYMENT_TARGET_FLAG);
    build
}

fn image_alpha_bounds(image: &image::RgbaImage) -> (u32, u32, u32, u32) {
    let (mut left, mut top) = (image.width(), image.height());
    let (mut right, mut bottom) = (0, 0);
    let mut found_visible_pixel = false;
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel.0[3] == 0 {
            continue;
        }
        found_visible_pixel = true;
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    }
    assert!(
        found_visible_pixel,
        "the canonical Ghostex app icon must contain visible pixels"
    );
    (left, top, right - left + 1, bottom - top + 1)
}

struct WindowsResourceSpec<'a> {
    stem: &'a str,
    file_description: &'a str,
    internal_name: &'a str,
    original_filename: &'a str,
    bins: &'a [&'a str],
}

fn compile_windows_resource(
    out_dir: &Path,
    resource_compiler: &dyn Fn(&Path, &Path) -> Command,
    icon_resource_path: &str,
    package_version: &str,
    numeric_version: [u16; 4],
    spec: &WindowsResourceSpec<'_>,
) {
    let [version_major, version_minor, version_patch, version_build] = numeric_version;
    let resource_script_path = out_dir.join(format!("{}.rc", spec.stem));
    let resource_path = out_dir.join(format!("{}.res", spec.stem));
    let resource_script = format!(
        "1 ICON \"{icon_resource_path}\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {version_major},{version_minor},{version_patch},{version_build}\n\
         PRODUCTVERSION {version_major},{version_minor},{version_patch},{version_build}\n\
         FILEOS 0x40004\n\
         FILETYPE 0x1\n\
         BEGIN\n\
           BLOCK \"StringFileInfo\"\n\
           BEGIN\n\
             BLOCK \"040904B0\"\n\
             BEGIN\n\
               VALUE \"CompanyName\", \"Ghostex\\0\"\n\
               VALUE \"FileDescription\", \"{file_description}\\0\"\n\
               VALUE \"FileVersion\", \"{package_version}\\0\"\n\
               VALUE \"InternalName\", \"{internal_name}\\0\"\n\
               VALUE \"LegalCopyright\", \"Copyright (c) Ghostex\\0\"\n\
               VALUE \"OriginalFilename\", \"{original_filename}\\0\"\n\
               VALUE \"ProductName\", \"Ghostex\\0\"\n\
               VALUE \"ProductVersion\", \"{package_version}\\0\"\n\
             END\n\
           END\n\
           BLOCK \"VarFileInfo\"\n\
           BEGIN\n\
             VALUE \"Translation\", 0x0409, 1200\n\
           END\n\
         END\n",
        file_description = spec.file_description,
        internal_name = spec.internal_name,
        original_filename = spec.original_filename,
    );
    fs::write(&resource_script_path, resource_script).unwrap_or_else(|error| {
        panic!(
            "failed to write Windows resource script {}: {error}",
            resource_script_path.display()
        )
    });

    let status = resource_compiler(&resource_path, &resource_script_path)
        .status()
        .unwrap_or_else(|error| panic!("failed to run rc.exe for {}: {error}", spec.stem));
    assert!(
        status.success(),
        "rc.exe failed for {} with {status}",
        spec.stem
    );
    for bin in spec.bins {
        println!("cargo:rustc-link-arg-bin={bin}={}", resource_path.display());
    }
}

/// The command that compiles one resource script (`input`) into `output`.
///
/// CDXC:Build 2026-12-19 WHY: a Windows build cross-compiled on Linux (cargo-xwin, for the winvm
/// VM) has no rc.exe and no Windows registry to find one, so it uses LLVM's resource compiler,
/// which takes the same `/nologo /fo` arguments and script (`GHOSTEX_WINDOWS_RC` names another).
/// Its `--` is needed because it reads a Unix path as an option (`/data/…` is `/d`, a define).
/// Building on Windows still finds rc.exe in the Windows SDK.
fn windows_resource_compiler(target: &str) -> Box<dyn Fn(&Path, &Path) -> Command> {
    if cfg!(windows) {
        let tool = cc::windows_registry::find_tool(target, "rc.exe")
            .unwrap_or_else(|| panic!("could not find rc.exe for target {target}"));
        return Box::new(move |output, input| {
            let mut command = tool.to_command();
            command.arg("/nologo").arg("/fo").arg(output).arg(input);
            command
        });
    }
    println!("cargo:rerun-if-env-changed=GHOSTEX_WINDOWS_RC");
    let rc = env::var("GHOSTEX_WINDOWS_RC").unwrap_or_else(|_| "llvm-rc".to_string());
    Box::new(move |output, input| {
        let mut command = Command::new(&rc);
        command
            .arg("/nologo")
            .arg("/fo")
            .arg(output)
            .arg("--")
            .arg(input);
        command
    })
}

fn build_windows_app_resource(manifest_dir: &Path, package_version: &str) {
    /*
    CDXC:Icons 2026-07-25:
    gpui_windows loads the application icon from Win32 resource id 1 before it
    registers the window class. Build one multi-size ICO from the canonical
    artwork, removing the macOS icon-mask safe area before resizing. Windows
    supplies its own taskbar/icon inset; retaining both platform insets makes
    the mark visibly undersized. Compile the ICO as exact resource id 1 and
    link it with VERSIONINFO into the main executables, the Windows installer
    launcher, and the CEF helper so Explorer, Alt-Tab, the taskbar, Task
    Manager, and security scanners all see Ghostex's identity and crisp icons.
    */
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let target = env::var("TARGET").expect("TARGET");
    let icon_path = out_dir.join("Ghostex.ico");

    let source_path = manifest_dir.join(WINDOWS_APP_ICON_SOURCE);
    println!("cargo:rerun-if-changed={}", source_path.display());
    let source_image = image::open(&source_path)
        .unwrap_or_else(|error| panic!("failed to decode {}: {error}", source_path.display()))
        .into_rgba8();
    let (source_x, source_y, source_width, source_height) = image_alpha_bounds(&source_image);
    let artwork = image::imageops::crop_imm(
        &source_image,
        source_x,
        source_y,
        source_width,
        source_height,
    )
    .to_image();

    let icon_images = WINDOWS_APP_ICON_SIZES
        .iter()
        .map(|size| {
            let resized = image::imageops::resize(
                &artwork,
                *size,
                *size,
                image::imageops::FilterType::Lanczos3,
            );
            let mut encoded = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(resized)
                .write_to(&mut encoded, image::ImageFormat::Png)
                .unwrap_or_else(|error| {
                    panic!("failed to encode the {size}px Windows icon: {error}")
                });
            (
                if *size == 256 { 0 } else { *size as u8 },
                encoded.into_inner(),
            )
        })
        .collect::<Vec<_>>();

    let directory_bytes = 6 + icon_images.len() * 16;
    let image_bytes = icon_images
        .iter()
        .map(|(_, bytes)| bytes.len())
        .sum::<usize>();
    let mut icon_bytes = Vec::with_capacity(directory_bytes + image_bytes);
    icon_bytes.extend_from_slice(&0_u16.to_le_bytes());
    icon_bytes.extend_from_slice(&1_u16.to_le_bytes());
    icon_bytes.extend_from_slice(&(icon_images.len() as u16).to_le_bytes());
    let mut image_offset = directory_bytes as u32;
    for (dimension, bytes) in &icon_images {
        icon_bytes.push(*dimension);
        icon_bytes.push(*dimension);
        icon_bytes.push(0);
        icon_bytes.push(0);
        icon_bytes.extend_from_slice(&1_u16.to_le_bytes());
        icon_bytes.extend_from_slice(&32_u16.to_le_bytes());
        icon_bytes.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        icon_bytes.extend_from_slice(&image_offset.to_le_bytes());
        image_offset += bytes.len() as u32;
    }
    for (_, bytes) in icon_images {
        icon_bytes.extend_from_slice(&bytes);
    }
    fs::write(&icon_path, icon_bytes)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", icon_path.display()));

    let mut numeric_version = [0_u16; 4];
    for (index, component) in package_version
        .split_once('-')
        .map_or(package_version, |(version, _)| version)
        .split('.')
        .take(4)
        .enumerate()
    {
        numeric_version[index] = component.parse::<u16>().unwrap_or_else(|error| {
            panic!("invalid numeric Cargo package version component {component}: {error}")
        });
    }
    let icon_resource_path = icon_path.to_string_lossy().replace('\\', "/");
    let resource_compiler = windows_resource_compiler(&target);

    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let installer_arch = match target_arch.as_str() {
        "aarch64" => "arm64",
        "x86_64" | "" => "x64",
        other => other,
    };
    let installer_original_filename =
        format!("ghostex-{package_version}-windows-{installer_arch}.exe");

    let specs = [
        WindowsResourceSpec {
            stem: "Ghostex",
            file_description: "Ghostex",
            internal_name: "Ghostex",
            original_filename: "Ghostex.exe",
            bins: &["ghostex-gpui", "ghostex-gpui-cef-bootstrap"],
        },
        WindowsResourceSpec {
            stem: "GhostexSetup",
            file_description: "Ghostex Setup",
            internal_name: "Ghostex Setup",
            original_filename: &installer_original_filename,
            bins: &["ghostex-windows-installer"],
        },
        WindowsResourceSpec {
            stem: "GhostexCefHelper",
            file_description: "Ghostex Web Helper",
            internal_name: "ghostex-gpui-cef-helper",
            original_filename: "ghostex-gpui-cef-helper.exe",
            bins: &["ghostex-gpui-cef-helper"],
        },
    ];
    for spec in &specs {
        compile_windows_resource(
            &out_dir,
            &*resource_compiler,
            &icon_resource_path,
            package_version,
            numeric_version,
            spec,
        );
    }
}

/// The version the app reports, and whether the release tooling stamped it.
///
/// CDXC:Build 2026-10-07 WHY:
/// The crate versions stay at the placeholder `0.1.0` on purpose (the release skill bumps only the root `package.json`), so `CARGO_PKG_VERSION` is never the app version. Release scripts pass `GHOSTEX_GPUI_MARKETING_VERSION`; every other build (`cargo xtask start`, `cargo check`) reads the same root `package.json` here, so a dev build on any platform shows the real version in About and the feedback footer instead of 0.1.0. The stamped flag is separate because "is this a dev build" used to be answered by "version equals the crate placeholder", which a package.json version would break.
/// SEE-ALSO: server/build.rs reads the same two sources.
fn marketing_version() -> (String, bool) {
    if let Some(version) = env::var("GHOSTEX_GPUI_MARKETING_VERSION")
        .ok()
        .map(|version| version.trim().to_string())
        .filter(|version| !version.is_empty())
    {
        return (version, true);
    }
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let package_json = manifest_dir.join("../../package.json");
    println!("cargo:rerun-if-changed={}", package_json.display());
    let text = fs::read_to_string(&package_json)
        .unwrap_or_else(|error| panic!("read {}: {error}", package_json.display()));
    let version = text
        .lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix("\"version\"")?;
            let rest = rest.trim_start().strip_prefix(':')?;
            let rest = rest.trim_start().strip_prefix('"')?;
            Some(rest.split('"').next()?.to_string())
        })
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| panic!("no \"version\" in {}", package_json.display()));
    (version, false)
}

/// How many versions' changelogs a build carries, for whoever skipped some.
const WHATS_NEW_CHANGELOGS: usize = 12;
/// How many releases with pictures of their own it knows.
const WHATS_NEW_RELEASES: usize = 12;

/// Writes `whats_new_changelog.md` and `whats_new_releases.json` for src/whats_new/: the newest
/// versions' parts of CHANGELOG.md, and the newest `whats-new/<version>/whats-new.json` files with
/// the checksum of each picture beside them.
fn embed_whats_new(version: &str, stamped: bool) {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let changelog_path = manifest_dir.join("../../CHANGELOG.md");
    let releases_dir = manifest_dir.join("../../whats-new");
    println!("cargo:rerun-if-changed={}", releases_dir.display());
    // Nearly every change adds a line to the changelog, and a new one here recompiles the whole
    // crate: a build that is no release keeps the text it has until something else runs this.
    if stamped {
        println!("cargo:rerun-if-changed={}", changelog_path.display());
    }
    let changelog = fs::read_to_string(&changelog_path)
        .unwrap_or_else(|error| panic!("read {}: {error}", changelog_path.display()))
        .replace("\r\n", "\n");
    let own = format!("\n## {version}");
    let named = changelog
        .match_indices(&own)
        .any(|(at, _)| !changelog[at + own.len()..].starts_with(|c: char| c.is_ascii_digit()));
    // Until its release names it, this version's part is still called Unreleased.
    let changelog = if named {
        changelog
    } else {
        changelog.replacen("\n## Unreleased", &own, 1)
    };
    let mut newest = String::new();
    for part in changelog
        .split("\n## ")
        .skip(1)
        .filter(|part| part.starts_with(|c: char| c.is_ascii_digit()))
        .take(WHATS_NEW_CHANGELOGS)
    {
        writeln!(newest, "## {}\n", part.trim()).expect("write to String");
    }
    write_if_changed(&out_dir.join("whats_new_changelog.md"), newest.as_bytes());

    let mut releases: Vec<(Vec<u64>, serde_json::Value)> = Vec::new();
    for folder in fs::read_dir(&releases_dir).into_iter().flatten().flatten() {
        let path = folder.path().join("whats-new.json");
        let name = folder.file_name().to_string_lossy().into_owned();
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        println!("cargo:rerun-if-changed={}", path.display());
        let number: Vec<u64> = name
            .split('.')
            .map_while(|part| part.parse().ok())
            .collect();
        assert!(
            number.len() == 3,
            "whats-new/{name} is not named after a version"
        );
        let mut release: serde_json::Value = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        release["version"] = name.into();
        for picture in release["pictures"].as_array_mut().into_iter().flatten() {
            let file = folder
                .path()
                .join(picture["file"].as_str().expect("a picture has a file"));
            println!("cargo:rerun-if-changed={}", file.display());
            let bytes =
                fs::read(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
            picture["sha256"] = Sha256::digest(&bytes)
                .iter()
                .fold(String::new(), |hex, byte| format!("{hex}{byte:02x}"))
                .into();
        }
        releases.push((number, release));
    }
    releases.sort_by(|a, b| b.0.cmp(&a.0));
    let releases: Vec<_> = releases
        .into_iter()
        .take(WHATS_NEW_RELEASES)
        .map(|(_, release)| release)
        .collect();
    write_if_changed(
        &out_dir.join("whats_new_releases.json"),
        &serde_json::to_vec(&releases).expect("JSON"),
    );
}

fn write_if_changed(path: &Path, bytes: &[u8]) {
    if fs::read(path).ok().as_deref() != Some(bytes) {
        fs::write(path, bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

/// The terminal font faces, in the order `register_gpui_terminal_engine_fonts`
/// (src/terminal_gpui_engine.rs) registers them.
const TERMINAL_FONT_FACES: [&str; 4] = ["Regular", "Bold", "Italic", "BoldItalic"];
/// Part of the cache stamp, so changing how the frame is built rebuilds it.
const TERMINAL_FONT_FRAME_SETTINGS: &str = "zstd level 19, window log 24";

/// Packs the four terminal font faces into one zstd frame in OUT_DIR (the
/// binary embeds only that frame, see `register_gpui_terminal_engine_fonts`)
/// and writes their byte lengths so the unpacked bytes split back into the
/// original files. Level 19 takes about a second in an unoptimized build
/// script and this script also reruns for unrelated inputs, so unchanged faces
/// reuse the frame from the last run.
fn compress_terminal_font_faces() {
    use std::hash::Hasher as _;

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let font_dir = manifest_dir.join("../../.dependencies/ghostty/src/font/res");
    let faces = TERMINAL_FONT_FACES.map(|face| {
        let path = font_dir.join(format!("JetBrainsMonoNerdFont-{face}.ttf"));
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read(&path).unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
    });
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let frame_path = out_dir.join("terminal_font_faces.zst");
    let lengths_path = out_dir.join("terminal_font_face_lengths.rs");
    let stamp_path = out_dir.join("terminal_font_faces.stamp");
    let mut hasher = std::hash::DefaultHasher::new();
    for face in &faces {
        hasher.write_usize(face.len());
        hasher.write(face);
    }
    let stamp = format!("{TERMINAL_FONT_FRAME_SETTINGS}: {:016x}", hasher.finish());
    if frame_path.is_file()
        && lengths_path.is_file()
        && fs::read_to_string(&stamp_path).is_ok_and(|saved| saved == stamp)
    {
        return;
    }
    let mut compressor = zstd::bulk::Compressor::new(19).expect("zstd compressor");
    // A window over the whole input, so each face's icon glyphs match the previous face's copy.
    compressor
        .set_parameter(zstd::zstd_safe::CParameter::WindowLog(24))
        .expect("zstd window log");
    compressor
        .set_parameter(zstd::zstd_safe::CParameter::ContentSizeFlag(true))
        .expect("zstd content size flag");
    let frame = compressor
        .compress(&faces.concat())
        .unwrap_or_else(|error| panic!("failed to compress the terminal font faces: {error}"));
    let lengths = faces
        .iter()
        .map(|face| face.len().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    fs::write(&frame_path, frame)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", frame_path.display()));
    fs::write(&lengths_path, format!("[{lengths}]\n"))
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", lengths_path.display()));
    fs::write(&stamp_path, stamp)
        .unwrap_or_else(|error| panic!("failed to write {}: {error}", stamp_path.display()));
}

/// CDXC:PlatformSupport 2026-11-22 WHY:
/// Chromium 156 pins `gtk-modules` to "" after KDE has loaded colorreload-gtk-module and window-decorations-gtk-module (appmenu-gtk-module too, when the global menu is on). GTK unloads them while their theme callbacks are still registered, so a desktop theme change SIGSEGVs the runtime. Exporting `g_object_set` and `g_module_close` from the executable ignores that empty pin and keeps those modules mapped. Since 2026-12-03 libcef.so is loaded with `dlopen(RTLD_GLOBAL)` (src/cef/linux_libcef_loader.rs), not DT_NEEDED: the executable's exported symbols still come first in the global scope every later library binds against, and RTLD_GLOBAL puts libgobject in that scope for the guard's `RTLD_NEXT` lookups.
/// SEE-ALSO: native/linux/gtk_module_guard.c
fn link_linux_gtk_module_guard(manifest_dir: &Path) {
    let source = manifest_dir.join("native/linux/gtk_module_guard.c");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut build = cc::Build::new();
    build
        .file(&source)
        .cargo_metadata(false)
        .flag("-fno-function-sections")
        .flag("-fno-data-sections");
    build.compile("ghostex_gtk_module_guard");
    let archive =
        PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("libghostex_gtk_module_guard.a");
    println!("cargo:rustc-link-arg-bin=ghostex-gpui=-Wl,--whole-archive");
    println!(
        "cargo:rustc-link-arg-bin=ghostex-gpui={}",
        archive.display()
    );
    println!("cargo:rustc-link-arg-bin=ghostex-gpui=-Wl,--no-whole-archive");
    println!("cargo:rustc-link-arg-bin=ghostex-gpui=-Wl,--export-dynamic-symbol=g_object_set");
    println!("cargo:rustc-link-arg-bin=ghostex-gpui=-Wl,--export-dynamic-symbol=g_module_close");
}

fn main() {
    // `ghostex_web` is set only by the GPUI web build, which compiles many of these files (apps/gpui-web/build.rs).
    println!("cargo::rustc-check-cfg=cfg(ghostex_web)");
    // CDXC:Build 2026-10-07 WHY:
    // The About page, telemetry and the Linux update check read GHOSTEX_BUILD_MARKETING_VERSION on every platform. It used to be emitted only from the Windows resource step, so Linux and macOS release builds showed the crate version (0.1.0) instead of the release version.
    println!("cargo:rerun-if-env-changed=GHOSTEX_GPUI_MARKETING_VERSION");
    let (version, stamped) = marketing_version();
    println!("cargo:rustc-env=GHOSTEX_BUILD_MARKETING_VERSION={version}");
    println!(
        "cargo:rustc-env=GHOSTEX_BUILD_VERSION_STAMPED={}",
        u8::from(stamped)
    );
    // CDXC:CrashReports 2026-11-17 WHY: a crash report names the commit it was built from. Only
    // the release job knows it (`GHOSTEX_BUILD_COMMIT`, else GitHub Actions' `GITHUB_SHA`); a
    // local build reads no git state here, since a commit that changed on every `git commit`
    // would recompile the whole crate on the next `cargo xtask start`.
    println!("cargo:rerun-if-env-changed=GHOSTEX_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    let commit: String = env::var("GHOSTEX_BUILD_COMMIT")
        .ok()
        .or_else(|| env::var("GITHUB_SHA").ok())
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(10)
        .collect();
    println!("cargo:rustc-env=GHOSTEX_BUILD_COMMIT={commit}");
    emit_cef_component_version();
    compress_terminal_font_faces();
    embed_whats_new(&version, stamped);

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let manifest_dir =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let libghostty_vt = cached_libghostty_vt(&manifest_dir, "lib/ghostty-vt-static.lib");
        generate_embedded_ghostty_themes(&libghostty_vt.themes_dir);
        build_windows_app_resource(&manifest_dir, &version);
        // CDXC:Build 2026-12-26 WHY: only the programs that parse terminal output get this library. MSVC links the whole Zig object as soon as any program finds one runtime helper in it (memcpy and the like), which put unused terminal code into the browser helper, the launcher and the installer.
        for bin in [
            "ghostex-gpui",
            "ghostty-vt-smoke",
            "terminal-model-smoke",
            "terminal-element-demo",
        ] {
            println!(
                "cargo:rustc-link-arg-bin={bin}={}",
                libghostty_vt.archive.display()
            );
        }
        let windows_manifest = manifest_dir
            .join("native")
            .join("windows")
            .join("cef-app.exe.manifest");
        println!("cargo:rerun-if-changed={}", windows_manifest.display());
        println!("cargo:rustc-link-arg-bin=ghostex-gpui-cef-helper=/MANIFEST:EMBED");
        // Our manifest already says asInvoker. Without this, LLD 19 joins its own copy into
        // `ms_asmv1:level`, and Windows then refuses to start the helper.
        println!("cargo:rustc-link-arg-bin=ghostex-gpui-cef-helper=/MANIFESTUAC:NO");
        println!(
            "cargo:rustc-link-arg-bin=ghostex-gpui-cef-helper=/MANIFESTINPUT:{}",
            windows_manifest.display()
        );
        let installer_manifest = manifest_dir
            .join("native")
            .join("windows")
            .join("installer.exe.manifest");
        println!("cargo:rerun-if-changed={}", installer_manifest.display());
        println!("cargo:rustc-link-arg-bin=ghostex-windows-installer=/MANIFEST:EMBED");
        // As for the helper above: without it an installer linked by LLD 19 doesn't start.
        println!("cargo:rustc-link-arg-bin=ghostex-windows-installer=/MANIFESTUAC:NO");
        println!(
            "cargo:rustc-link-arg-bin=ghostex-windows-installer=/MANIFESTINPUT:{}",
            installer_manifest.display()
        );
        /*
        CDXC:CefRuntime 2026-09-28 WHY:
        The web runtime is an optional component, so the app must start with no CEF files present.
        cef-dll-sys links libcef.dll at load time (and already links delayimp); delay-loading it
        means Windows resolves the DLL on the first CEF call, which cef/windows.rs makes only after
        loading the installed component's libcef.dll by full path. The helper stays load-time
        linked: it only ever runs as a CEF subprocess, with the runtime folder on PATH.
        */
        println!("cargo:rustc-link-arg-bin=ghostex-gpui=/DELAYLOAD:libcef.dll");
        /*
        CDXC:PlatformSupport 2027-01-02 WHY:
        Windows links executables with a 1 MB default main-thread stack, while macOS and Linux give 8 MB. Local starts (`GHOSTEX_LOCAL_START=1`) compile `ghostex-gpui` at opt-level 0 where unoptimized GPUI startup and first-frame render frames exceed 1 MB and crash immediately with STATUS_STACK_OVERFLOW (0xc00000fd) inside `__chkstk`. Reserving 8 MB matches macOS and Linux without committing physical RAM until pages are touched.
        */
        println!("cargo:rustc-link-arg-bin=ghostex-gpui=/STACK:8388608");
        return;
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let manifest_dir =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let libghostty_vt = build_libghostty_vt_with_zig(&manifest_dir, "lib/libghostty-vt.a");
        generate_embedded_ghostty_themes(&libghostty_vt.themes_dir);
        println!("cargo:rustc-link-arg={}", libghostty_vt.archive.display());
        /*
        CDXC:CefRuntime 2026-12-03 WHY:
        cef-dll-sys still passes `-lcef`, but the app and its CEF helper define every libcef
        function themselves (generate_linux_libcef_stubs), so `--as-needed` leaves libcef.so out
        of their DT_NEEDED and they start with no CEF on the computer. Both load the runtime
        folder's libcef.so by full path when CEF starts (src/cef/linux_libcef_loader.rs). This
        supersedes the 2026-07-04 contract (an $ORIGIN runpath for development layouts, and the
        `Ghostex` setup program putting the component on LD_LIBRARY_PATH for release ones). The
        $ORIGIN runpath stays for the demo binaries, which still link libcef.so, and for the
        libraries the AppImage carries beside the executable (libxkbcommon and the others
        tooling/release-gpui/appimage-bundle-libraries.mjs copies in).
        */
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
        generate_linux_libcef_stubs(&manifest_dir);
        link_linux_gtk_module_guard(&manifest_dir);
        // The remote screen viewer's NVIDIA decoder; it opens the driver at run time.
        println!("cargo:rerun-if-changed=native/linux/nvdec");
        cc::Build::new()
            .file("native/linux/nvdec/nvdec_shim.c")
            .compile("ghostex_nvdec_shim");
        return;
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let gpui_hooks = manifest_dir.join("native/macos/GpuiCefAppKitHooks.m");
    println!("cargo:rerun-if-changed=native/macos/GpuiWindowCorners.h");
    println!("cargo:rerun-if-changed=native/macos/GpuiKeyboardShortcuts.h");
    println!("cargo:rerun-if-changed=native/macos/GpuiKeyboardShortcuts.m");
    println!("cargo:rerun-if-changed=native/macos/GpuiNavigationGestures.h");
    println!("cargo:rerun-if-changed=native/macos/GpuiNavigationGestures.m");
    println!("cargo:rerun-if-changed=native/macos/GpuiSidebarReveal.m");
    println!("cargo:rerun-if-changed=native/macos/GpuiDocsDrawer.m");
    let gpui_terminal_mouse_cursor = manifest_dir.join("native/macos/GpuiTerminalMouseCursor.m");
    let gpui_settings_notifications = manifest_dir.join("native/macos/GpuiSettingsNotifications.m");
    let gpui_ghostex_capture = manifest_dir.join("native/macos/GpuiGhostexCapture.m");
    let gpui_app_icon = manifest_dir.join("native/macos/GpuiAppIcon.m");
    let gpui_accessibility_display_options =
        manifest_dir.join("native/macos/GpuiAccessibilityDisplayOptions.m");
    let gpui_workspace_power_events = manifest_dir.join("native/macos/GpuiWorkspacePowerEvents.m");
    let gpui_lid_sleep_helper_client = manifest_dir.join("native/macos/GpuiLidSleepHelperClient.m");
    let gpui_menu_bar_status_item = manifest_dir.join("native/macos/GpuiMenuBarStatusItem.m");
    let gpui_sparkle_updater = manifest_dir.join("native/macos/GpuiSparkleUpdater.m");
    let gpui_standard_about_panel = manifest_dir.join("native/macos/GpuiStandardAboutPanel.m");
    let gpui_app_toast_window_chrome = manifest_dir.join("native/macos/GpuiAppToastWindowChrome.m");
    let gpui_chat_dialog_window = manifest_dir.join("native/macos/GpuiChatDialogWindow.m");
    println!(
        "cargo:rerun-if-changed={}",
        gpui_chat_dialog_window.display()
    );
    let gpui_card_glass = manifest_dir.join("native/macos/GpuiCardGlass.m");
    println!("cargo:rerun-if-changed={}", gpui_card_glass.display());

    println!("cargo:rerun-if-changed={}", gpui_hooks.display());
    println!(
        "cargo:rerun-if-changed={}",
        gpui_terminal_mouse_cursor.display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        gpui_settings_notifications.display()
    );
    println!("cargo:rerun-if-changed={}", gpui_app_icon.display());
    println!(
        "cargo:rerun-if-changed={}",
        gpui_accessibility_display_options.display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        gpui_workspace_power_events.display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        gpui_lid_sleep_helper_client.display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        gpui_menu_bar_status_item.display()
    );
    println!("cargo:rerun-if-changed={}", gpui_sparkle_updater.display());
    println!(
        "cargo:rerun-if-changed={}",
        gpui_standard_about_panel.display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        gpui_app_toast_window_chrome.display()
    );

    /*
    CDXC:CefRuntime 2026-06-14-15:25:
    CEF browser creation now comes from tauri-apps/cef-rs instead of GhostexCEFBridge.mm. Keep this build script limited to the AppKit protocol/message-pump shim required because GPUI owns NSApplication and the main run loop.
    */
    gpui_macos_objc_build()
        .file(gpui_hooks)
        .file(manifest_dir.join("native/macos/GpuiKeyboardShortcuts.m"))
        .file(manifest_dir.join("native/macos/GpuiNavigationGestures.m"))
        .file(manifest_dir.join("native/macos/GpuiSidebarReveal.m"))
        .file(manifest_dir.join("native/macos/GpuiDocsDrawer.m"))
        .compile("ghostex_gpui_cef_appkit_hooks");

    let gpui_cef_malloc_zone = manifest_dir.join("native/macos/GpuiCefMallocZone.c");
    println!("cargo:rerun-if-changed={}", gpui_cef_malloc_zone.display());
    cc::Build::new()
        .file(gpui_cef_malloc_zone)
        .flag("-Wno-unused-parameter")
        .flag(GPUI_MACOS_DEPLOYMENT_TARGET_FLAG)
        .compile("ghostex_gpui_cef_malloc_zone");

    /*
    CDXC:Terminal 2026-07-12:
    Compile hide-while-typing cursor concealment as its own library. The
    composited terminal element calls only this function, and binaries
    without the app's Rust callback exports (terminal-element-demo) must be
    able to link it alone.
    */
    gpui_macos_objc_build()
        .file(gpui_terminal_mouse_cursor)
        .compile("ghostex_gpui_terminal_mouse_cursor");

    // Uncaught Objective-C exceptions into gpui-crash-reports.log (see the file's
    // CDXC:CrashReports note).
    let gpui_crash_reports = manifest_dir.join("native/macos/GpuiCrashReports.m");
    println!("cargo:rerun-if-changed={}", gpui_crash_reports.display());
    gpui_macos_objc_build()
        .file(gpui_crash_reports)
        .compile("ghostex_gpui_crash_reports");

    /*
    CDXC:Notifications 2026-06-24-12:44:
    Compile the GPUI Settings notification shim separately from CEF and terminal AppKit adapters. It owns only UserNotifications permission/status/test-banner calls, requests alert authorization, emits no notification sound, and must not grow into session attention routing or persistent logging.
    */
    gpui_macos_objc_build()
        .file(gpui_settings_notifications)
        .compile("ghostex_gpui_settings_notifications");

    // Ghostex Capture's floating windows, system-wide hotkeys and screenshots (see the file's
    // CDXC:GhostexCapture note).
    println!("cargo:rerun-if-changed={}", gpui_ghostex_capture.display());
    gpui_macos_objc_build()
        .file(gpui_ghostex_capture)
        .compile("ghostex_gpui_ghostex_capture");

    let gpui_hey_ghostex_levels = manifest_dir.join("native/macos/GpuiHeyGhostexLevels.m");
    println!(
        "cargo:rerun-if-changed={}",
        gpui_hey_ghostex_levels.display()
    );
    gpui_macos_objc_build()
        .file(gpui_hey_ghostex_levels)
        .compile("ghostex_gpui_hey_ghostex_levels");

    // The floating permission bar beside System Settings (see the file's CDXC:OsIntegration note).
    let gpui_permission_guide = manifest_dir.join("native/macos/GpuiPermissionGuide.m");
    println!("cargo:rerun-if-changed={}", gpui_permission_guide.display());
    gpui_macos_objc_build()
        .file(gpui_permission_guide)
        .compile("ghostex_gpui_permission_guide");

    // Settings > System > Permissions: the microphone prompt and the login item's switch
    // (app/mac_permissions/).
    let gpui_mac_permissions = manifest_dir.join("native/macos/GpuiMacPermissions.m");
    println!("cargo:rerun-if-changed={}", gpui_mac_permissions.display());
    gpui_macos_objc_build()
        .file(gpui_mac_permissions)
        .compile("ghostex_gpui_mac_permissions");

    /*
    CDXC:Icons 2026-07-12:
    GPUI reuses the shared Settings App Icon picker and ~/.ghostex/icons
    storage, while this dedicated AppKit shim owns only image masking,
    thumbnails, Dock/app-switcher application, bundle file-icon updates, and
    Finder reveal. Rust owns filename validation, bounded scanning/copying,
    settings persistence, and the typed modal message contract.
    */
    gpui_macos_objc_build()
        .file(gpui_app_icon)
        .compile("ghostex_gpui_app_icon");

    /*
    CDXC:DesignSystem 2026-06-26-07:31:
    Compile the GPUI accessibility display-options shim separately because Reduce Motion is a read-only macOS runtime source. It must not share renderer IPC, hidden views, logging, paths, settings JSON, or notification payloads with unrelated settings bridges.
    */
    gpui_macos_objc_build()
        .file(gpui_accessibility_display_options)
        .compile("ghostex_gpui_accessibility_display_options");

    /*
    CDXC:RemoteMachines 2026-08-12:
    Compile the NSWorkspace wake observer separately from connection logic.
    It forwards only the wake edge; Rust owns tunnel validation and status.
    */
    gpui_macos_objc_build()
        .file(gpui_workspace_power_events)
        .compile("ghostex_gpui_workspace_power_events");

    /*
    CDXC:KeepAwake 2026-06-26-00:09:
    Compile the GPUI lid-sleep helper client as its own macOS shim. Rust owns only start/heartbeat/disable decisions; this Objective-C boundary mirrors the Swift XPC installer/client and returns generic status without exposing helper paths, signing text, installer output, or privileged command details.
    */
    gpui_macos_objc_build()
        .file(gpui_lid_sleep_helper_client)
        .compile("ghostex_gpui_lid_sleep_helper_client");

    /*
    CDXC:StatusPet 2026-06-26-05:42:
    Compile the GPUI menu-bar status item as its own AppKit shim so badge rendering stays outside CEF, renderer IPC, terminal host views, hidden hit regions, broad event routing, logging, paths, URLs, command text, and terminal content.

    CDXC:StatusPet 2026-06-26-06:05:
    The same shim now owns the native Running Agents dropdown fed by Rust-owned sanitized rows, while CEF/sidebar routing still owns project/session focus callbacks.
    */
    gpui_macos_objc_build()
        .file(gpui_menu_bar_status_item)
        .compile("ghostex_gpui_menu_bar_status_item");

    // The Sparkle updater shim resolves Sparkle.framework from the packaged
    // bundle at runtime (NSBundle load + NSClassFromString), so it compiles
    // and links without a Sparkle SDK on the build machine.
    gpui_macos_objc_build()
        .file(gpui_sparkle_updater)
        .compile("ghostex_gpui_sparkle_updater");

    gpui_macos_objc_build()
        .file(gpui_standard_about_panel)
        .compile("ghostex_gpui_standard_about_panel");

    // The native Settings colour swatch's NSColorPanel (settings_modal_lifecycle.rs).
    let gpui_color_panel = manifest_dir.join("native/macos/GpuiColorPanel.m");
    println!("cargo:rerun-if-changed={}", gpui_color_panel.display());
    gpui_macos_objc_build()
        .file(gpui_color_panel)
        .compile("ghostex_gpui_color_panel");

    // The Files view's Open With menu (native_docs/open_externally.rs).
    let gpui_open_with = manifest_dir.join("native/macos/GpuiOpenWith.m");
    println!("cargo:rerun-if-changed={}", gpui_open_with.display());
    gpui_macos_objc_build()
        .file(gpui_open_with)
        .compile("ghostex_gpui_open_with");

    // The voice conversation's and Grok dictation's microphone and speaker (app/voice_agent/audio.rs).
    let gpui_voice_audio = manifest_dir.join("native/macos/GpuiVoiceAudio.m");
    println!("cargo:rerun-if-changed={}", gpui_voice_audio.display());
    gpui_macos_objc_build()
        .file(gpui_voice_audio)
        .compile("ghostex_gpui_voice_audio");

    // Read aloud's speaker: AVSpeechSynthesizer (app/read_aloud/macos.rs).
    let gpui_read_aloud = manifest_dir.join("native/macos/GpuiReadAloud.m");
    println!("cargo:rerun-if-changed={}", gpui_read_aloud.display());
    gpui_macos_objc_build()
        .file(gpui_read_aloud)
        .compile("ghostex_gpui_read_aloud");

    // The system's text replacements for every text field (app/text_replacements.rs).
    let gpui_text_replacements = manifest_dir.join("native/macos/GpuiTextReplacements.m");
    println!(
        "cargo:rerun-if-changed={}",
        gpui_text_replacements.display()
    );
    gpui_macos_objc_build()
        .file(gpui_text_replacements)
        .compile("ghostex_gpui_text_replacements");

    // The onboarding Welcome's intro video popup (window/onboarding/intro_web_view.rs).
    let gpui_intro_video_web_view = manifest_dir.join("native/macos/GpuiIntroVideoWebView.m");
    println!(
        "cargo:rerun-if-changed={}",
        gpui_intro_video_web_view.display()
    );
    gpui_macos_objc_build()
        .file(gpui_intro_video_web_view)
        .compile("ghostex_gpui_intro_video_web_view");

    let live_video = manifest_dir.join("native/macos/GpuiLiveVideo.m");
    println!("cargo:rerun-if-changed={}", live_video.display());
    gpui_macos_objc_build()
        .file(live_video)
        .compile("ghostex_live_video");
    println!("cargo:rustc-link-lib=framework=AVKit");
    println!("cargo:rustc-link-lib=framework=CoreMedia");

    // The remote screen window's viewer (CDXC:RemoteScreen 2026-11-27 in the .m file).
    let gpui_remote_screen_web_view = manifest_dir.join("native/macos/GpuiRemoteScreenWebView.m");
    println!(
        "cargo:rerun-if-changed={}",
        gpui_remote_screen_web_view.display()
    );
    gpui_macos_objc_build()
        .file(gpui_remote_screen_web_view)
        .compile("ghostex_gpui_remote_screen_web_view");

    // The clipboard shared with a viewed computer (CDXC:RemoteScreen 2026-12-27 in the .m file).
    let gpui_local_clipboard = manifest_dir.join("native/macos/GpuiLocalClipboard.m");
    println!("cargo:rerun-if-changed={}", gpui_local_clipboard.display());
    gpui_macos_objc_build()
        .file(gpui_local_clipboard)
        .compile("ghostex_gpui_local_clipboard");

    /*
    CDXC:AppModal 2026-07-04:
    Compile the toast popup chrome shim separately because it only strips AppKit
    frame chrome from GPUI's transparent toast popup host. It must not grow into
    hit-test routing, overlays, modal behavior, CEF ownership, terminal focus,
    logging, or renderer IPC.
    */
    gpui_macos_objc_build()
        .file(gpui_app_toast_window_chrome)
        .file(gpui_chat_dialog_window)
        .file(gpui_card_glass)
        .compile("ghostex_gpui_app_toast_window_chrome");

    let libghostty_vt = build_libghostty_vt(&manifest_dir);
    generate_embedded_ghostty_themes(&libghostty_vt.themes_dir);
    println!("cargo:rustc-link-arg={}", libghostty_vt.archive.display());

    for library in build_crash_catcher(&manifest_dir) {
        println!("cargo:rustc-link-arg={}", library.display());
    }
    // Breakpad is C++.
    println!("cargo:rustc-link-lib=c++");
    /*
    CDXC:Release 2026-10-23 DECISION:
    The user chose to stop exporting symbols from the app's executables. The C++ libraries then linked in left their template instances as visible weak symbols, so the 10.30.0 app exported 17,784 of them: their export trie, names and weak binds cost about 0.8 MB of the DMG, and dyld coalesced every one at launch. Nothing loads symbols from these executables (GPUI's dlsym looks up CoreGraphics functions), so none need exporting.
    */
    println!("cargo:rustc-link-arg-bins=-Wl,-no_exported_symbols");
    /*
    CDXC:CrashReports 2026-11-18 WHY: crash #653 had to be mapped by hand from function starts and
    string references, because the shipped executable has no symbol table (`strip = "symbols"`,
    .cargo/config.toml). The release sets GHOSTEX_LINK_MAP_DIR (tooling/release-gpui/macos.sh), and
    ld64 then writes the address of every function it placed in ghostex-gpui to a link map beside
    the build. The map is a side output: the executable is byte-identical with or without it (same
    Mach-O UUID, the build id a crash report carries), and the release keeps it as a private
    Actions artifact named by that UUID. Local builds leave the variable unset and write nothing.
    */
    println!("cargo:rerun-if-env-changed=GHOSTEX_LINK_MAP_DIR");
    if let Some(link_map_dir) = env::var_os("GHOSTEX_LINK_MAP_DIR").filter(|dir| !dir.is_empty()) {
        let link_map_dir = PathBuf::from(link_map_dir);
        fs::create_dir_all(&link_map_dir)
            .unwrap_or_else(|error| panic!("failed to create {}: {error}", link_map_dir.display()));
        println!(
            "cargo:rustc-link-arg-bin=ghostex-gpui=-Wl,-map,{}",
            link_map_dir.join("ghostex-gpui.map").display()
        );
    }

    println!("cargo:rustc-link-lib=framework=Cocoa");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=Carbon");
    println!("cargo:rustc-link-lib=framework=Metal");
    println!("cargo:rustc-link-lib=framework=QuartzCore");
    println!("cargo:rustc-link-lib=framework=CoreText");
    println!("cargo:rustc-link-lib=framework=CoreGraphics");
    println!("cargo:rustc-link-lib=framework=ScreenCaptureKit");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    println!("cargo:rustc-link-lib=framework=Security");
    println!("cargo:rustc-link-lib=framework=ApplicationServices");
    println!("cargo:rustc-link-lib=framework=IOKit");
    println!("cargo:rustc-link-lib=framework=IOSurface");
    println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
    println!("cargo:rustc-link-lib=framework=UserNotifications");
    println!("cargo:rustc-link-lib=framework=WebKit");
    println!("cargo:rustc-link-lib=framework=AVFoundation");
    println!("cargo:rustc-link-lib=framework=ServiceManagement");
    // Dictate's microphone picker lists and picks CoreAudio input devices (GpuiVoiceAudio.m).
    println!("cargo:rustc-link-lib=framework=CoreAudio");
    println!("cargo:rustc-link-lib=framework=AudioToolbox");
}
