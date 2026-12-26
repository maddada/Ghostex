//! Counts the starts that drew web pages windowless and ended without a clean quit inside their first
//! minutes, so a computer where that ends the app gets out of it by itself (CDXC:CefRuntime
//! 2026-12-17 DECISION in windowless_pages.rs).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{Value, json};

/// Unfinished starts in a row before the next one does without.
const UNFINISHED_STARTS: u32 = 2;
/// How long a run must last before it no longer counts as an unfinished start.
const HEALTHY_AFTER: Duration = Duration::from_secs(120);

/// Of the runs that draw every page windowless (the setting).
pub(super) const EVERY_PAGE: StartGuard = StartGuard("windowless-web-views-starts.json");
/// Of the runs that showed a page in Ghostex Flow, whatever the setting says.
const FLOW_PAGES: StartGuard = StartGuard("flow-pages-starts.json");

/// Of the runs that showed Gx Air.
const GX_AIR: StartGuard = StartGuard("gx-air-starts.json");

pub(super) struct StartGuard(&'static str);

impl StartGuard {
    fn path(&self) -> PathBuf {
        super::windowless_pages::state_dir().join(self.0)
    }

    /// Whether the starts before this one ended unfinished often enough. Then they are forgotten.
    ///
    /// Only a release install counts, as the go-back crash count does (go_back/mod.rs): `cargo
    /// xtask start` ends a development build with SIGTERM, which is no clean quit, and two quick
    /// rebuilds would do it.
    pub(super) fn gave_up(&self) -> bool {
        let path = self.path();
        let gave_up =
            crate::go_back::release_install() && unfinished_starts(&path) >= UNFINISHED_STARTS;
        if gave_up {
            let _ = std::fs::remove_file(path);
        }
        gave_up
    }

    /// Counts this start until it lasted `HEALTHY_AFTER` or quits cleanly.
    pub(super) fn begin(&'static self) {
        if !crate::go_back::release_install() {
            return;
        }
        let path = self.path();
        let unfinished = unfinished_starts(&path);
        super::windowless_pages::write_json(
            &path,
            &json!({ "running": true, "unfinished": unfinished }),
        );
        std::thread::Builder::new()
            .name("windowless-start-guard".into())
            .spawn(|| {
                std::thread::sleep(HEALTHY_AFTER);
                self.finish();
            })
            .ok();
    }

    /// The next start counts afresh.
    pub(super) fn finish(&self) {
        let path = self.path();
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn unfinished_starts(path: &Path) -> u32 {
    let state = super::windowless_pages::read_json(path).unwrap_or(Value::Null);
    let before = state["unfinished"].as_u64().unwrap_or(0) as u32;
    let last = state["running"].as_bool() == Some(true);
    before.saturating_add(u32::from(last))
}

/// This run quit cleanly.
pub(crate) fn note_finished_start() {
    EVERY_PAGE.finish();
    FLOW_PAGES.finish();
    GX_AIR.finish();
}

/// Whether the last starts that showed a page in Ghostex Flow did not finish, for the whole run:
/// its windows open in Classic.
pub(crate) fn flow_pages_gave_up() -> bool {
    static GAVE_UP: OnceLock<bool> = OnceLock::new();
    *GAVE_UP.get_or_init(|| FLOW_PAGES.gave_up())
}

/// Ghostex Flow starts a page.
pub(crate) fn note_flow_page() {
    static BEGUN: OnceLock<()> = OnceLock::new();
    BEGUN.get_or_init(|| FLOW_PAGES.begin());
}

/// Whether the last starts that showed Gx Air did not finish: the window opens in Gx Max.
pub(crate) fn gx_air_gave_up() -> bool {
    static GAVE_UP: OnceLock<bool> = OnceLock::new();
    *GAVE_UP.get_or_init(|| GX_AIR.gave_up())
}

/// A window shows Gx Air.
pub(crate) fn note_gx_air() {
    static BEGUN: OnceLock<()> = OnceLock::new();
    BEGUN.get_or_init(|| GX_AIR.begin());
}
