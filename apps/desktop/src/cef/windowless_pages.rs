//! Settings > Browser > Pages > Draw web pages in the window (`windowlessWebViews`): which way
//! the app's web pages are made. Off, every page is a windowed CEF child view placed over the GPUI
//! window, as before; on, every page (the Browser view and its side panel, work area pages, Files,
//! extension pages and modals, sidebar and Live pages, docked DevTools) renders windowless and
//! GPUI draws its frames in paint order (`shell/offscreen/`, `app/element/page_frame.rs`). Chat
//! extension slots and the pages of Ghostex Flow's islands are windowless either way.
//!
//! CDXC:CefRuntime 2026-12-10 DECISION:
//! User, on the "Windowless browser: what works today" page: "add a toggle that i can enable somewhere in the app in experimental place called "windowless web views" / I wanna test this for a while before I enable it for everyone". Off by default until they have tested it, and off keeps today's windowed pages exactly. The choice is fixed once per run: CEF's GPU frame switches and every page's kind are set before the first page is made, so turning it on or off takes effect after a restart (the setting's subtitle says so). Its place in Experimental was superseded on 2026-12-17 (Q1785): the switch is now Settings > Browser > Pages > Draw web pages in the window (CDXC:CefRuntime 2026-12-17 in packages/settings-catalog/src/help/mod.rs).
//!
//! CDXC:CefRuntime 2026-12-17 DECISION:
//! User, on the "Windowless web views on by default?" page, kept it off by default for now (Q1772 "Not yet") and picked every way back to windowed pages (Q1773): a Settings row with a Restart now button, a "Page looks wrong?" row in the Browser's ⋯ menu, an automatic switch-back, and an off switch that works while the app is closed. The switch-back starts with windowed pages (1) on a computer without graphics acceleration, where a Windowless page drew 3 frames a second on 14 CPU cores on Arch (nothing saved; the Settings row says why), (2) after two starts in a row with Windowless on that ended without a clean quit inside their first two minutes (release installs only, as the go-back crash count), and (3) after no Windowless page drew a single frame within 20 seconds of the first one showing; (2) and (3) save the setting off and say so on a "Web pages switched back" card with Try again. `ghostex settings set windowlessWebViews` with the app closed leaves its choice in `pending_choice_file`, saved here before the choice is read; `GHOSTEX_WINDOWLESS_WEB_VIEWS=0` starts one run windowed, and `=1` keeps Windowless on without graphics acceleration (testing).
//!
//! CDXC:CefRuntime 2026-12-23 DECISION:
//! User, asked whether web pages in Ghostex Flow may be drawn inside the window whatever this setting says: "yes. i think we call this "windowless"??". So an island's page is always windowless, chosen page by page (`CefBrowser::new`, app/islands/pages.rs), and today's window keeps following the setting, which stays off by default as they decided on 2026-12-17. The ways back (1) to (3) above are for that setting; in Flow a page that never draws says so in its island with a button that opens it in Classic (app/islands/page_notice.rs), and after two unfinished starts that showed one its windows open in Classic (start_guard.rs).
//! SEE-ALSO: packages/settings-catalog/src/help/mod.rs (the row's place, CDXC:CefRuntime 2026-12-17 there), main.rs (where it starts), cef/shell/offscreen/mod.rs (CDXC:CefRuntime 2026-12-09, what the windowless path is), app/element/cef_surface.rs (the blank page watchdog), app/windowless_switch_back.rs (the cards), app/window/settings_modal/tabs/general/browser.rs (Restart Now), server/src/ghostex_cli/settings.rs (the closed-app switch).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::start_guard::EVERY_PAGE;

/// The setting's key in the shared settings.
pub(crate) const WINDOWLESS_WEB_VIEWS_KEY: &str = "windowlessWebViews";
/// Starts one run with windowed pages whatever the setting says (`0`, `off`, `false`, `no`), or
/// keeps Windowless on without graphics acceleration (`1`, `on`, `true`, `yes`; for testing in a
/// virtual display or a virtual machine).
const START_OVERRIDE_ENV: &str = "GHOSTEX_WINDOWLESS_WEB_VIEWS";
/// How long after the first Windowless page shows some page must have drawn a frame.
const FIRST_FRAME_DEADLINE: Duration = Duration::from_secs(20);
const SWITCHED_BACK_FILE: &str = "windowless-web-views-switched-back.json";

/// Why this run draws pages windowed although the setting asked for Windowless.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowedReason {
    /// GPUI draws on a software renderer (no graphics acceleration): nothing is saved.
    SoftwareGraphics,
    /// `GHOSTEX_WINDOWLESS_WEB_VIEWS=0` for this run: nothing is saved.
    StartOverride,
    /// The last starts with Windowless on ended without a clean quit: the setting was saved off.
    UnfinishedStarts,
}

/// What `main` read at start: the saved choice (after a closed app's pending one) and what this
/// run asks for before the graphics check.
struct StartChoice {
    saved: bool,
    requested: bool,
    reason: Option<WindowedReason>,
}

static START: OnceLock<StartChoice> = OnceLock::new();
static WINDOWLESS_PAGES: OnceLock<bool> = OnceLock::new();
static SOFTWARE_GRAPHICS: AtomicBool = AtomicBool::new(false);
static ANY_FRAME: AtomicBool = AtomicBool::new(false);
static BLANK_WATCHDOG_ARMED: AtomicBool = AtomicBool::new(false);

pub(super) fn state_dir() -> PathBuf {
    crate::shared_settings::ghostex_storage_paths()
        .state_dir
        .clone()
}

pub(super) fn read_json(path: &std::path::Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub(super) fn write_json(path: &std::path::Path, value: &Value) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(error) = std::fs::write(path, value.to_string()) {
        eprintln!("Ghostex could not save {}: {error}", path.display());
    }
}

/// Saves `windowlessWebViews` into the settings file before the app reads it. Only for `main`,
/// before any window exists, as the other start-up migrations do (shared_settings/). False when it
/// could not be saved.
fn save_setting_at_start(enabled: bool) -> bool {
    let settings_file = crate::shared_settings::shared_sidebar_settings_path();
    let mut object = match ghostex_paths::settings_file::read(&settings_file) {
        Ok(read) => read.object.unwrap_or_default(),
        Err(error) => {
            eprintln!("Ghostex could not read its settings to save Windowless web views: {error}");
            return false;
        }
    };
    object.insert(WINDOWLESS_WEB_VIEWS_KEY.to_string(), Value::Bool(enabled));
    let saved = serde_json::to_vec_pretty(&Value::Object(object))
        .map_err(std::io::Error::other)
        .and_then(|bytes| ghostex_paths::settings_file::save(&settings_file, &bytes));
    match saved {
        Ok(problems) => {
            for problem in problems {
                log::error!("Settings file: {problem}");
            }
            true
        }
        Err(error) => {
            eprintln!("Ghostex could not save Windowless web views: {error}");
            false
        }
    }
}

/// The choice `ghostex settings set windowlessWebViews` left while the app was closed, saved now
/// and removed once saved (kept for the next start when the save fails; this run uses it anyway).
/// `None` when there is none.
fn take_pending_choice() -> Option<bool> {
    let path = ghostex_paths::windowless_pages::pending_choice_file(&state_dir());
    let choice = read_json(&path)?
        .get(WINDOWLESS_WEB_VIEWS_KEY)
        .and_then(Value::as_bool);
    let Some(choice) = choice else {
        let _ = std::fs::remove_file(&path);
        return None;
    };
    if save_setting_at_start(choice) {
        let _ = std::fs::remove_file(&path);
    }
    Some(choice)
}

fn start_override() -> Option<bool> {
    let value = std::env::var(START_OVERRIDE_ENV).ok()?;
    match value.trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Some(false),
        "1" | "on" | "true" | "yes" => Some(true),
        _ => None,
    }
}

fn start_overridden_off() -> bool {
    start_override() == Some(false)
}

/// Whether a start switched Windowless back after unfinished starts and its card has not shown
/// yet; true once (the "Web pages switched back" card).
pub(crate) fn take_switched_back() -> bool {
    let path = state_dir().join(SWITCHED_BACK_FILE);
    let switched = path.exists();
    if switched {
        let _ = std::fs::remove_file(&path);
    }
    switched
}

/// Reads the choice for this run. Called once in `main`, before CEF starts, with the saved
/// setting; later calls are ignored. The graphics check waits for GPUI's GPU (`windowless_pages`).
pub(crate) fn start_windowless_pages(saved_setting: bool) {
    if START.get().is_some() {
        return;
    }
    let saved = take_pending_choice().unwrap_or(saved_setting);
    let choice = if !saved {
        StartChoice {
            saved,
            requested: false,
            reason: None,
        }
    } else if start_overridden_off() {
        StartChoice {
            saved,
            requested: false,
            reason: Some(WindowedReason::StartOverride),
        }
    } else if EVERY_PAGE.gave_up() {
        let _ = save_setting_at_start(false);
        write_json(
            &state_dir().join(SWITCHED_BACK_FILE),
            &json!({ "reason": "unfinishedStarts" }),
        );
        eprintln!(
            "Ghostex: web pages are windowed: the last starts with Windowless web views on did not finish"
        );
        StartChoice {
            saved: false,
            requested: false,
            reason: Some(WindowedReason::UnfinishedStarts),
        }
    } else {
        EVERY_PAGE.begin();
        StartChoice {
            saved,
            requested: true,
            reason: None,
        }
    };
    let _ = START.set(choice);
}

/// Whether GPUI draws on a software renderer. Linux reads GPUI's wgpu adapter and Windows checks
/// `DXGI_ADAPTER_FLAG_SOFTWARE` on GPUI's D3D11 adapter (both exist once a window is open);
/// macOS (Metal) has no software adapter check.
pub(crate) fn gpui_draws_in_software() -> bool {
    #[cfg(target_os = "linux")]
    {
        gpui_wgpu::WgpuContext::current().is_some_and(|context| context.is_software_adapter())
    }
    #[cfg(target_os = "windows")]
    {
        gpui_windows::is_software_adapter().unwrap_or(false)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        false
    }
}

/// Whether every web page renders windowless this run. Fixed the first time it is asked, when CEF
/// starts (after the first window, so GPUI's GPU is known).
pub(crate) fn windowless_pages() -> bool {
    *WINDOWLESS_PAGES.get_or_init(|| {
        let requested = START.get().is_some_and(|start| start.requested);
        if requested && start_override() != Some(true) && gpui_draws_in_software() {
            SOFTWARE_GRAPHICS.store(true, Ordering::Release);
            // Pages are windowed here every run: this start says nothing about Windowless.
            EVERY_PAGE.finish();
            eprintln!(
                "Ghostex: web pages are windowed: this computer draws without graphics acceleration"
            );
            return false;
        }
        requested
    })
}

/// The setting as saved when this run started (after a closed app's pending choice and an
/// automatic switch-back): Settings offers Restart now while the saved value differs.
pub(crate) fn windowless_saved_at_start() -> bool {
    START.get().is_some_and(|start| start.saved)
}

/// Why this run draws pages windowed although the setting asked for Windowless, once decided.
pub(crate) fn windowed_reason() -> Option<WindowedReason> {
    if SOFTWARE_GRAPHICS.load(Ordering::Acquire) {
        return Some(WindowedReason::SoftwareGraphics);
    }
    START.get().and_then(|start| start.reason)
}

/// An app page (not a chat extension slot) painted with a real frame: pages draw in this run.
pub(crate) fn note_windowless_frame() {
    ANY_FRAME.store(true, Ordering::Relaxed);
}

/// The first windowless app page showed on screen: if neither it nor any other app page has drawn
/// a real frame `FIRST_FRAME_DEADLINE` later (`first_page_drew` asks the first one, which may be
/// hidden again by then), pages cannot draw this way here, and `on_blank` runs on the main thread
/// to save the setting off and say so. Only with Windowless web views on (chat extension slots are
/// windowless either way, and do not count).
pub(crate) fn arm_blank_page_watchdog(
    cx: &mut gpui::App,
    first_page_drew: impl Fn() -> bool + 'static,
    on_blank: fn(&mut gpui::App),
) {
    // Every page paint asks: a plain read once it is armed.
    if BLANK_WATCHDOG_ARMED.load(Ordering::Relaxed)
        || !windowless_pages()
        || BLANK_WATCHDOG_ARMED.swap(true, Ordering::AcqRel)
    {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_FRAME_DEADLINE).await;
        if ANY_FRAME.load(Ordering::Relaxed) || first_page_drew() || super::gpu_pages_paused() {
            return;
        }
        eprintln!(
            "Ghostex: no web page drew within {}s with Windowless web views on; switching back",
            FIRST_FRAME_DEADLINE.as_secs()
        );
        let _ = cx.update(on_blank);
    })
    .detach();
}

/// Whether the settings file reads `windowlessWebViews` as `enabled` (a save landed; a file that
/// leaves it out reads off, its default).
pub(crate) fn windowless_setting_saved_as(enabled: bool) -> bool {
    let Ok(read) =
        ghostex_paths::settings_file::read(&crate::shared_settings::shared_sidebar_settings_path())
    else {
        return false;
    };
    let saved = read
        .object
        .and_then(|object| {
            object
                .get(WINDOWLESS_WEB_VIEWS_KEY)
                .and_then(Value::as_bool)
        })
        .unwrap_or(false);
    saved == enabled
}

/// The patch that turns Windowless web views on or off (the app saves it).
pub(crate) fn windowless_patch(enabled: bool) -> Map<String, Value> {
    let mut patch = Map::new();
    patch.insert(WINDOWLESS_WEB_VIEWS_KEY.to_string(), Value::Bool(enabled));
    patch
}
