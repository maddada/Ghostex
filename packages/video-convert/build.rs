//! Builds libvpx (8-bit VP9 only, from vp9-src) and the C shim the encoder talks to. libopus is
//! built from source by audiopus_sys (LIBOPUS_NO_PKG in the repository's .cargo/config.toml).
fn main() {
    let apple =
        std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") && cfg!(target_os = "macos");
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x86_64",
        _ => "arm64",
    };
    let saved = [("CC", std::env::var_os("CC")), ("CHOST", std::env::var_os("CHOST"))];
    if apple {
        // CDXC:SessionChat 2026-12-12 WHY: libvpx's configure names its Apple toolchains after the Darwin version in the target triple and knows only darwin20 to darwin25; on macOS 26+ (darwin25.x and later report darwin26/27) it falls back to a generic C build without NEON, several times slower. It reads that triple from `$CHOST` or `gcc -dumpmachine`, never from `$CC`, so CHOST pins the darwin20 (macOS 11, the first Apple silicon release) toolchain and CC builds for the same triple, on every macOS.
        let triple = format!("{arch}-apple-darwin20");
        std::env::set_var("CC", format!("clang -target {triple}"));
        std::env::set_var("CHOST", triple);
    }
    let libvpx = vp9_src::build();
    if apple {
        for (name, value) in saved {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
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
