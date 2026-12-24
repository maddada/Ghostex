//! What the macOS start needs before it builds anything.

use super::Start;
use crate::bail;
use crate::rebuild::on_path;
use crate::setup_worktree;
use crate::util::{self, root, Res};

impl Start {
    /// CDXC:Build 2026-12-24 WHY: on a Mac that never built Ghostex each missing piece stopped its own start, one at a time and in the words of whatever tripped over it ("env: node: No such file or directory", "could not determine executable to run for package tailwindcss"), and the missing GhosttyKit showed up last, as a linker error after a full Rust compile. Everything is checked here first and listed at once.
    pub(super) fn check_macos_prerequisites(&self) -> Res {
        let mut missing = Vec::new();
        for (tool, install) in [
            ("bun", "brew install oven-sh/bun/bun"),
            ("node", "brew install node"),
            ("cmake", "brew install cmake"),
            ("ninja", "brew install ninja"),
        ] {
            if on_path(tool).is_none() {
                missing.push(format!("{tool} is not on PATH: {install}"));
            }
        }
        // An explicit RUSTC_WRAPPER (empty included) replaces the crates' kache setting.
        if std::env::var_os("RUSTC_WRAPPER").is_none() && on_path("kache").is_none() {
            missing.push(
                "kache is not on PATH: brew install kunobi-ninja/kunobi/kache && kache init".into(),
            );
        }
        if let Err(error) = util::find_zig() {
            missing.push(error.to_string());
        }
        if !root().join("node_modules").is_dir() {
            missing.push(
                "The JavaScript packages are not installed: bun install --frozen-lockfile".into(),
            );
        }
        if !setup_worktree::ghosttykit_is_built() {
            missing.push(format!(
                "GhosttyKit, the terminal library the app links, is not built. Copy {} from a checkout that has it, or build it once with full Xcode and its Metal Toolchain (the Command Line Tools have neither metal nor xcodebuild):\n{}",
                setup_worktree::KIT,
                setup_worktree::ghosttykit_build_command()
            ));
        }
        if missing.is_empty() {
            return Ok(());
        }
        bail!(
            "This Mac can't build Ghostex yet (CONTRIBUTING.md, Building from source):\n- {}",
            missing.join("\n- ")
        )
    }
}
