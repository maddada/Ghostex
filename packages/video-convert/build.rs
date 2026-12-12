//! Builds libvpx (8-bit VP9 only, from vp9-src) and the C shim the encoder talks to. libopus is
//! built by audiopus_sys.
fn main() {
    let apple =
        std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") && cfg!(target_os = "macos");
    let saved_cc = std::env::var_os("CC");
    if apple {
        // CDXC:SessionChat 2026-12-12 WHY: libvpx's configure names its Apple toolchains after the Darwin version `cc -dumpmachine` prints and knows only darwin20 to darwin25; on macOS 27 (darwin26) it falls back to a generic C build without NEON, several times slower. Pinning the compiler to darwin20 (macOS 11, the first Apple silicon release) picks the arm64-darwin20-gcc toolchain on every macOS.
        std::env::set_var("CC", "clang -target arm64-apple-darwin20");
    }
    let libvpx = vp9_src::build();
    if apple {
        match saved_cc {
            Some(cc) => std::env::set_var("CC", cc),
            None => std::env::remove_var("CC"),
        }
    }
    libvpx.print_cargo_metadata();
    cc::Build::new()
        .file("src/vp9_shim.c")
        .include(libvpx.include_dir())
        .warnings(false)
        .compile("gx_vp9_shim");
    println!("cargo:rerun-if-changed=src/vp9_shim.c");
}
