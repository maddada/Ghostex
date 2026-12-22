fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_libyuv)");
    let target = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let include_paths = if target == "windows" {
        windows_libs()
    } else {
        unix_libs(&target)
    };
    let mut cc = cc::Build::new();
    cc.file("src/x264_shim.c");
    for p in &include_paths {
        cc.include(p);
    }
    cc.compile("voxl_x264_shim");
    // Ghostex: NVIDIA's encoder; only the driver's libraries, opened at run time.
    if target == "linux" || target == "windows" {
        cc::Build::new()
            .file("src/nvenc/nvenc_shim.c")
            .compile("voxl_nvenc_shim");
        println!("cargo:rerun-if-changed=src/nvenc");
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    bundle_web(&out);
    println!("cargo:rerun-if-changed=src/x264_shim.c");
    println!("cargo:rerun-if-changed=build.rs");
}

/// x264, libyuv and Opus from pkg-config (PulseAudio is loaded at run time, src/audio.rs);
/// returns x264's include paths.
fn unix_libs(target: &str) -> Vec<std::path::PathBuf> {
    // Ghostex: the repository's .cargo/config.toml sets OPUS_NO_PKG_CONFIG for audiopus_sys (which
    // must build its bundled libopus), and cargo applies it to this crate too, which makes
    // pkg_config::probe_library("opus") abort. This crate takes Opus from pkg-config.
    std::env::remove_var("OPUS_NO_PKG_CONFIG");
    let x264 = pkg_config::probe_library("x264").expect("x264");
    // macOS captures NV12 (no libyuv) and gets audio from ScreenCaptureKit (no PulseAudio).
    let libs: &[&str] = if target == "macos" {
        &["opus"]
    } else {
        &["libyuv", "opus"]
    };
    let others: Vec<_> = libs
        .iter()
        .filter_map(|&l| match pkg_config::probe_library(l) {
            // libyuv's CMake install writes no libyuv.pc, so Arch's and Debian's packages
            // have none: link it when present on the library search path, otherwise use the
            // pure-Rust BT.601 converter in src/convert.rs.
            Err(_) if l == "libyuv" => {
                if has_system_libyuv() {
                    println!("cargo:rustc-cfg=has_libyuv");
                    println!("cargo:rustc-link-lib=yuv");
                }
                None
            }
            Ok(lib) => {
                if l == "libyuv" {
                    println!("cargo:rustc-cfg=has_libyuv");
                }
                Some(lib)
            }
            Err(e) => panic!("{l}: {e}"),
        })
        .collect();
    // Embed library dirs so the binary runs outside the build shell. The link args only
    // reach voxl's own binary, so programs that embed voxl get the dirs as DEP_VOXL_RPATH.
    let dirs: Vec<_> = std::iter::once(&x264)
        .chain(others.iter())
        .flat_map(|lib| &lib.link_paths)
        .collect();
    for p in &dirs {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", p.display());
    }
    let rpath = std::env::join_paths(&dirs).expect("library dirs");
    println!("cargo:rpath={}", rpath.to_string_lossy());
    x264.include_paths
}

/// x264, libyuv and Opus from vcpkg (`vcpkg install x264 libyuv opus`, triplet from
/// VCPKGRS_TRIPLET, e.g. x64-windows-static-md for a self-contained voxl.exe); returns
/// x264's include paths. Capture, audio and input use system DLLs.
fn windows_libs() -> Vec<std::path::PathBuf> {
    let x264 = vcpkg::Config::new()
        .find_package("x264")
        .expect("x264 from vcpkg");
    for lib in ["libyuv", "opus"] {
        vcpkg::Config::new()
            .find_package(lib)
            .unwrap_or_else(|e| panic!("{lib} from vcpkg: {e}"));
    }
    println!("cargo:rustc-cfg=has_libyuv");
    println!("cargo:rerun-if-env-changed=VCPKGRS_TRIPLET");
    x264.include_paths
}

/// Bundles the TypeScript web client (web/src) into OUT_DIR/web, which the server
/// embeds. Needs esbuild on PATH (or ESBUILD); shell.nix and default.nix provide it.
fn bundle_web(out: &std::path::Path) {
    // npm installs esbuild on Windows as a .cmd shim.
    let default = if cfg!(windows) {
        "esbuild.cmd"
    } else {
        "esbuild"
    };
    let esbuild = std::env::var("ESBUILD").unwrap_or_else(|_| {
        // Also find the workspace's local esbuild when building from the Ghostex repo.
        for prefix in [
            "../../../../node_modules/.bin",
            "../../../node_modules/.bin",
        ] {
            let repo_esbuild = std::path::Path::new(prefix).join(default);
            if repo_esbuild.is_file() {
                return repo_esbuild.to_string_lossy().into_owned();
            }
        }
        default.into()
    });
    let status = std::process::Command::new(&esbuild)
        .args([
            "client=web/src/client/main.ts",
            "worker=web/src/worker.ts",
            "audio=web/src/worklets/audio.ts",
            "mic=web/src/worklets/mic.ts",
            "--bundle",
            "--format=iife",
            "--target=es2022",
            "--minify",
            "--log-level=warning",
        ])
        .arg(format!("--outdir={}", out.join("web").display()))
        .status()
        .unwrap_or_else(|e| {
            panic!(
                "running {esbuild} to bundle web/src failed ({e}); use nix-shell, or set ESBUILD"
            )
        });
    assert!(status.success(), "esbuild failed to bundle web/src");
    println!("cargo:rerun-if-changed=web/src");
    println!("cargo:rerun-if-env-changed=ESBUILD");
}

fn has_system_libyuv() -> bool {
    const DIRS: &[&str] = &[
        "/usr/lib",
        "/usr/lib64",
        "/usr/local/lib",
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
    ];
    DIRS.iter().any(|dir| {
        let base = std::path::Path::new(dir);
        base.join("libyuv.so").exists() || base.join("libyuv.a").exists()
    })
}
