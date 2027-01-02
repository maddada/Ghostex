#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![recursion_limit = "256"]

/*
CDXC:Build 2026-06-28-17:09:
GPUI still has schema-sized privacy-boundary serde_json::json! payloads outside the removed project-workarea proof chain. Keep the crate recursion limit high enough for those explicit payloads while runtime behavior is owned by direct gates.
*/
mod app;
mod app_icon;
mod app_icon_badge;
#[cfg(any(target_os = "linux", test))]
mod appimage_signature;
mod assets;
#[cfg(any(target_os = "macos", windows, all(test, unix)))]
mod bounded_command;
mod browser_history;
mod cef;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod cef_component_window;
#[cfg(any(target_os = "linux", test))]
mod cef_library_version;
#[cfg(target_os = "macos")]
mod cli_argument_forward;
mod component_store;
mod crash_report;
mod data_url_image;
mod downgrade_report;
mod fold_motion;
#[cfg(all(feature = "freeze-detector", unix))]
mod freeze_detector;
mod ghostty_vt;
mod go_back;
mod heap_counter;
mod host_name;
mod hotkey_label;
#[cfg(target_os = "linux")]
mod linux_display_scale_watch;
#[cfg(target_os = "linux")]
mod linux_hyprland;
#[cfg(any(target_os = "linux", test))]
mod linux_updater;
#[cfg(target_os = "linux")]
mod linux_x11_round_window;
#[cfg(target_os = "linux")]
mod linux_x11_scale;
#[cfg(target_os = "macos")]
mod mac_languages;
mod navigation_history;
mod notification_feed;
mod opened_into_view;
mod plugins_modal;
mod profiling;
#[cfg(any(not(target_os = "macos"), test))]
mod session_link_handoff;
mod shared_settings;
mod spawn_without_fork;
mod support_logs;
mod svg_fonts;
mod terminal_chat_claim;
mod terminal_element;
mod terminal_environment;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod terminal_ghostty_surface;
mod terminal_gpui_engine;
mod terminal_model;
mod terminal_osc_title;
mod terminal_scrollbar_reveal;
mod terminal_wheel;
mod ui_fonts;
mod whats_new;
#[cfg(target_os = "windows")]
mod windows_cli_link;
#[cfg(target_os = "windows")]
mod windows_single_instance;
mod windows_terminal_backend;
#[cfg(target_os = "windows")]
mod windows_updater;
#[cfg(any(target_os = "windows", test))]
mod windows_url_scheme;

#[cfg(test)]
ghostex_paths::isolate_test_process!("ghostex-gpui");

/// What every file of the app may use without naming it. The app's own parts are not in here on purpose: see the note on narrow imports in ai/local-start-performance.md.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use crate::cef::CefBrowser;
    pub(crate) use anyhow::Result;
    pub(crate) use futures::StreamExt as _;
    pub(crate) use futures::channel::mpsc;
    pub(crate) use gpui::Action;
    pub(crate) use gpui::AnyElement;
    pub(crate) use gpui::App;
    pub(crate) use gpui::AppContext as _;
    pub(crate) use gpui::Bounds;
    pub(crate) use gpui::ClipboardEntry;
    pub(crate) use gpui::ClipboardItem;
    pub(crate) use gpui::ContentMask;
    pub(crate) use gpui::DismissEvent;
    pub(crate) use gpui::Element;
    pub(crate) use gpui::ElementId;
    pub(crate) use gpui::Entity;
    pub(crate) use gpui::FocusHandle;
    pub(crate) use gpui::Focusable as _;
    pub(crate) use gpui::FontWeight;
    pub(crate) use gpui::GlobalElementId;
    pub(crate) use gpui::Hitbox;
    pub(crate) use gpui::Hsla;
    pub(crate) use gpui::Image;
    pub(crate) use gpui::InteractiveElement as _;
    pub(crate) use gpui::IntoElement;
    pub(crate) use gpui::KeyBinding;
    pub(crate) use gpui::KeyDownEvent;
    pub(crate) use gpui::Keystroke;
    pub(crate) use gpui::LayoutId;
    pub(crate) use gpui::MouseButton;
    pub(crate) use gpui::MouseDownEvent;
    pub(crate) use gpui::MouseUpEvent;
    pub(crate) use gpui::ParentElement as _;
    pub(crate) use gpui::Pixels;
    pub(crate) use gpui::Point;
    pub(crate) use gpui::Render;
    pub(crate) use gpui::ScrollDelta;
    pub(crate) use gpui::ScrollHandle;
    pub(crate) use gpui::Size;
    pub(crate) use gpui::StatefulInteractiveElement as _;
    pub(crate) use gpui::Style;
    pub(crate) use gpui::Styled as _;
    pub(crate) use gpui::Window;
    pub(crate) use gpui::WindowBounds;
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub(crate) use gpui::WindowControlArea;
    pub(crate) use gpui::WindowOptions;
    pub(crate) use gpui::canvas;
    pub(crate) use gpui::div;
    pub(crate) use gpui::point;
    pub(crate) use gpui::prelude::FluentBuilder as _;
    pub(crate) use gpui::px;
    pub(crate) use gpui::relative;
    pub(crate) use gpui::rgb;
    pub(crate) use gpui::rgba;
    pub(crate) use gpui::size;
    pub(crate) use gpui::svg;
    pub(crate) use gpui_component::Root;
    pub(crate) use gpui_component::h_flex;
    pub(crate) use gpui_component::menu::PopupMenu;
    pub(crate) use gpui_component::scroll::Scrollbar;
    pub(crate) use gpui_component::v_flex;
    pub(crate) use raw_window_handle::HasWindowHandle as _;
    pub(crate) use raw_window_handle::RawWindowHandle;
    pub(crate) use std::cell::RefCell;
    pub(crate) use std::collections::HashMap;
    pub(crate) use std::collections::HashSet;
    pub(crate) use std::env;
    pub(crate) use std::fs;
    pub(crate) use std::ops::Range;
    pub(crate) use std::path::Path;
    pub(crate) use std::path::PathBuf;
    pub(crate) use std::process::Child;
    pub(crate) use std::process::Command;
    pub(crate) use std::process::Stdio;
    pub(crate) use std::rc::Rc;
    pub(crate) use std::sync::Arc;
    pub(crate) use std::sync::atomic::AtomicBool;
    pub(crate) use std::sync::atomic::AtomicU64;
    pub(crate) use std::sync::atomic::Ordering;
    pub(crate) use std::thread;
    pub(crate) use std::time::Duration;
    pub(crate) use std::time::Instant;
    pub(crate) use std::time::SystemTime;
    #[cfg(target_os = "windows")]
    pub(crate) use windows_sys::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG;
    #[cfg(target_os = "windows")]
    pub(crate) use windows_sys::Win32::Security::Cryptography::BCryptGenRandom;
}
#[allow(unused_imports)]
pub(crate) use prelude::*;

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

// C1 wave-1 extraction: brings the stateless helper fns moved into
// app/helpers/* back into scope for all of main.rs's existing call sites.
use crate::app::helpers::*;
// C1 wave-2 extraction: brings the window entities (app/window/*) and the
// CefSurface/CefElement gpui Element impls (app/element/*) back into scope.
use crate::app::element::*;
use crate::app::window::*;
// C1 wave-3 extraction: brings Region A (actions, hotkeys, FFI callback
// bridge, consts, and sub-model/value types) back into scope. These are
// `pub(crate) use` (not plain `use`) because a handful of items
// (TerminalSurfaceMountSlotKey, AgentsTerminalBodyMountSlotId,
// AgentsTerminalRuntimeSessionId) are referenced by sibling modules via
// `crate::ItemName`, which requires a crate-root re-export, not just a
// private import for main.rs's own call sites.
pub(crate) use crate::app::actions::*;
pub(crate) use crate::app::consts::*;
pub(crate) use crate::app::extensions::*;
pub(crate) use crate::app::ffi::*;
pub(crate) use crate::app::hotkeys::*;
pub(crate) use crate::app::model::*;
// C1 wave-4 extraction: the god object itself now lives in app/core.rs; the
// crate-root re-export keeps `crate::GhostexGpuiApp` resolving for main(),
// the sibling modules that hold `Entity<GhostexGpuiApp>`, and the FFI bridge.
pub(crate) use crate::app::core::*;
// CDXC:Extensions 2026-09-18 SEE-ALSO:
// The per-view scope keys are read from workarea.rs and the titlebar modules.
pub(crate) use crate::app::view_scopes::*;

/// Starts one of the startup's background jobs on a thread of its own; when no thread can start,
/// the job is skipped and the reason logged, and the app opens anyway.
fn spawn_startup_thread(name: &str, job: impl FnOnce() + Send + 'static) {
    if let Err(error) = thread::Builder::new().name(name.to_string()).spawn(job) {
        eprintln!("Ghostex could not start its {name} thread: {error}");
    }
}

/// CDXC:ServerDaemon 2026-11-16 WHY: macOS opens the app with a soft limit of 256 open files, and
/// the app holds about 200 of them once its windows, CEF and terminals are up. Every launch logged
/// hundreds of "gxserver is not reachable" in one millisecond with gxserver up and answering
/// (gpui-host-lifecycle.log, 2026-11-16): the sidebar's burst of calls ran out of files, and each
/// connect that found none was reported as gxserver gone. A check firing 442 calls at once at a test
/// gxserver at that limit lost 189 of them with "Too many open files". The soft limit is raised to
/// the hard limit, at most 8,192, as gxserver does for itself (`raise_open_file_limit` in
/// server/src/main.rs).
#[cfg(unix)]
fn raise_open_file_limit() {
    const WANTED: libc::rlim_t = 8192;
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit and setrlimit only read and write `limit`.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 || limit.rlim_cur >= WANTED {
            return;
        }
        limit.rlim_cur = WANTED.min(limit.rlim_max);
        let _ = libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
    }
}

/// Caps glibc's malloc arenas before any thread starts.
///
/// CDXC:Memory 2026-12-14 WHY: glibc gives each thread that meets a busy arena a new 64 MiB one, up
/// to eight per core, and freed memory mostly stays in the arena it came from. With GPUI, Tokio,
/// rayon, CEF and terminal threads on a many-core Linux host, the Ghostex desktop process built up
/// over 1.1 GB in glibc arenas, matching the pattern already fixed in `server/src/main.rs`. Capping
/// at 4 arenas bounds arena fragmentation while leaving `MALLOC_ARENA_MAX` in the environment able
/// to override it without a rebuild.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn cap_malloc_arenas() {
    const DESKTOP_MALLOC_ARENAS: libc::c_int = 4;
    if env::var_os("MALLOC_ARENA_MAX").is_none() {
        // SAFETY: mallopt only changes glibc's allocator settings; called once, before other threads exist.
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, DESKTOP_MALLOC_ARENAS);
        }
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn cap_malloc_arenas() {}

fn main() {
    // `…/Contents/MacOS/ghostex <verb>` is this app on a Mac's case-blind disk: run the CLI.
    #[cfg(target_os = "macos")]
    cli_argument_forward::run_cli_instead_of_app();
    // Ghostex asking itself what macOS allows now (app/mac_permissions/read.rs): prints and ends.
    #[cfg(target_os = "macos")]
    crate::app::mac_permissions::answer_permission_probe_instead_of_app();
    // Ghostex watching the Mac's clipboard for a remote screen (window/remote_screen/local_clipboard/mac.rs).
    #[cfg(target_os = "macos")]
    crate::app::window::remote_screen::run_mac_helper_instead_of_app();
    cap_malloc_arenas();
    support_logs::note_launch();
    #[cfg(unix)]
    raise_open_file_limit();
    #[cfg(windows)]
    if gpui_run_windows_remote_ssh_askpass() {
        return;
    }
    #[cfg(target_os = "windows")]
    windows_updater::run_startup_hooks();

    // Strip inherited color/session blockers before GPUI, gxserver, or the
    // PTY engine can snapshot the process environment.
    //
    // SAFETY: called before GPUI starts background threads or framework-owned
    // environment readers.
    unsafe {
        terminal_environment::remove_color_disabling_from_current_process();
        terminal_environment::remove_session_identity_from_current_process();
        // `--no-analytics`: the analytics launch option (server/src/telemetry/gate.rs). As the
        // environment variable, gxserver started from here inherits it too.
        if env::args_os().skip(1).any(|arg| arg == "--no-analytics") {
            env::set_var("GHOSTEX_TELEMETRY_DISABLED", "1");
        }
        /*
        CDXC:OsIntegration 2026-07-24:
        LaunchServices gives packaged macOS apps a system-only PATH. Normalize
        it once at the process boundary so CLI status, bundled-skill installs,
        Cua Driver checks, and other fixed local-tool actions see the same
        standard user locations as gxserver. This is startup environment
        ownership, not a per-action fallback.
        2026-10-31: this asks the login shell for its PATH and waits at most
        `STARTUP_PROBE_WAIT`; the probe's thread only uses std's environment
        calls, which are locked against this `set_var`.
        */
        #[cfg(target_os = "macos")]
        {
            let current_path = env::var("PATH").ok();
            env::set_var("PATH", gpui_startup_user_tool_path(current_path.as_deref()));
        }
    }
    // Windows and Linux start a new process for a ghostex://session link (session_link_handoff.rs).
    #[cfg(not(target_os = "macos"))]
    let launch_links = session_link_handoff::links_from_launch_args();
    // A second launch brings the running Ghostex forward and exits (see
    // windows_single_instance.rs for why this no longer waits for CEF).
    #[cfg(target_os = "windows")]
    if windows_single_instance::hand_off_to_running_instance(&launch_links) {
        return;
    }
    #[cfg(target_os = "linux")]
    if session_link_handoff::hand_off_to_running_app(&launch_links) {
        return;
    }
    // The Linux app is X11-only for v1 (CEF child-window embedding requires
    // an X11 host window). Probe the X server and steer backend selection
    // before go_back::note_launch() or background threads start, so an
    // unreachable DISPLAY exits cleanly without counting as a crash or racing
    // on process environment mutation (GitHub #1246, #1262).
    #[cfg(target_os = "linux")]
    force_gpui_x11_backend_for_windowed_cef();
    // This launch, for going back after an update that keeps crashing (go_back/mod.rs): the
    // message shows before any window when it is due.
    let go_back_offer = go_back::note_launch();
    #[cfg(target_os = "windows")]
    spawn_startup_thread("ghostex-url-scheme", windows_url_scheme::register_at_launch);
    // Install missing `ghostex`/`gx` PATH wrappers and refresh stale
    // Ghostex-owned ones off the main thread so filesystem probing cannot
    // delay first paint, and only after the PATH normalization above so the
    // scan sees the user's standard tool directories.
    profiling::start();
    // Unpack the 9.15 MB terminal font zstd frame off the main thread while AppKit, settings
    // migrations, and GPUI start up so `register_gpui_terminal_engine_fonts` does not block.
    terminal_gpui_engine::prewarm_gpui_terminal_engine_fonts();
    #[cfg(target_os = "macos")]
    spawn_startup_thread(
        "ghostex-refresh-shell-path",
        gpui_refresh_cached_login_shell_path,
    );
    spawn_startup_thread(
        "ghostex-cli-wrappers",
        gpui_auto_install_ghostex_cli_wrappers,
    );
    // Tunnels a crashed or force-quit Ghostex left running (app/helpers/remote/tunnel_registry.rs).
    spawn_startup_thread("ghostex-reap-tunnels", gpui_reap_orphaned_remote_tunnels);
    // Saved-password helper folders a crashed or force-quit Ghostex left behind
    // (app/helpers/remote/askpass_broker.rs).
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    spawn_startup_thread(
        "ghostex-sweep-askpass",
        gpui_sweep_stale_askpass_directories,
    );
    // Login Items names Ghostex, not the signing developer, for a gxserver job installed before
    // 11.1.2 (GitHub #510); never restarts gxserver.
    #[cfg(target_os = "macos")]
    spawn_startup_thread(
        "ghostex-launch-agent",
        app::helpers::board_gxserver::gpui_name_ghostex_in_gxserver_launch_agent,
    );
    // Only finds the CEF runtime on disk; nothing starts or downloads it here
    // (CDXC:CefRuntime 2026-09-28 in app/helpers/web_runtime.rs).
    // A runtime the user uninstalled (or, on Windows, reinstalled) while it ran is removed first,
    // before anything can load it (app/helpers/web_runtime_pending.rs), and an uninstall is
    // remembered so nothing downloads it again (app/helpers/web_runtime_removed.rs).
    app::helpers::web_runtime_removed::load_web_runtime_removed_at_launch();
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    let web_runtime_usable =
        app::helpers::web_runtime_pending::apply_pending_web_runtime_change_at_launch();
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    if web_runtime_usable && cef_component_window::configure_cef_framework_path_for_process() {
        app::helpers::web_runtime::set_web_runtime_state(
            app::helpers::web_runtime::WebRuntimeState::Installed,
        );
    }
    // Omarchy's Super+C / Super+V reach Ghostex as Ctrl+Insert / Shift+Insert, its dialogs float
    // undecorated, and glass follows Hyprland's blur (linux_hyprland.rs).
    #[cfg(target_os = "linux")]
    linux_hyprland::start_hyprland_integration();
    /*
    CDXC:PlatformSupport 2026-07-25:
    Windowed CEF children are normal child HWNDs. GPUI's DirectComposition
    top-level uses WS_EX_NOREDIRECTIONBITMAP, so DWM cannot composite those
    children and browser/sidebar surfaces remain black. Force GPUI's normal
    redirection-surface path before framework initialization so CEF child
    windows and terminal content share one correctly composited hierarchy.
    */
    #[cfg(target_os = "windows")]
    unsafe {
        std::env::set_var("GPUI_DISABLE_DIRECT_COMPOSITION", "1");
    }
    // Crash reports must capture panics from the very start of the process
    // (GPUI previously lost panics to stderr; macOS counterpart:
    // NativeCrashDiagnostics).
    support_logs::install_panic_hook();
    support_logs::install_uncaught_exception_handler();
    support_logs::install_log_records_sink();
    // A WSL gxserver reads its own copy of the settings file (settings_mirror.rs, GitHub #732).
    #[cfg(target_os = "windows")]
    shared_settings::observe_settings_saved(windows_terminal_backend::settings_file_saved);
    shared_settings::observe_settings_saved(app_icon_badge::on_settings_saved);
    app::gx_store::initialize_client_storage_at_start();
    // Gate the sequential one-time startup migrations behind a single `settingsSchemaVersion`
    // check in the settings file so steady-state launches skip all marker probes and redundant
    // file reads. Bump `CURRENT_SETTINGS_SCHEMA_VERSION` in `shared_settings/startup_migrations.rs`
    // whenever adding a new migration below.
    shared_settings::startup_migrations::run_startup_migrations_if_needed(|| {
        // Before anything reads or writes terminal settings, so the first config Ghostex
        // terminals load is the copied one.
        shared_settings::ghostty_config_migration::migrate_terminal_config_from_ghostty_once();
        // Queue the one-time Native mode announcement modal for existing installs after updating.
        shared_settings::native_mode_intro::migrate_native_mode_intro_once();
        // The steps below are for rails saved before them, not for one gxserver has just started new.
        shared_settings::sidebar_rail_bell::skip_rail_steps_on_a_new_rail();
        // Who used Ghostex before is told about Flow once (shared_settings/flow_hello.rs).
        shared_settings::flow_hello::queue_once_for_this_install();
        // With the rail on, the bell is in the sidebar's top bar; the bell 11.12.0 saved with the
        // rail's pins comes off them once (shared_settings/sidebar_rail_bell.rs).
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_bell_once();
        // The side panel views and Notifications left the rail; their saved pins come off once (the
        // same file).
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_views_once();
        // The Settings gear arrived at the rail's very bottom, on by default; saved pins get it once
        // (the same file), so unpinning it afterwards sticks.
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_settings_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_usage_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_autopilot_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_devices_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_remote_screen_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_freefall_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_storage_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_media_gen_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_docs_once();
        // Docs and Usage left the rail's foot for its upper icons; after both are pinned (the same file).
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_docs_and_usage_up_once();
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_hey_ghostex_once();
        // Classic and Flow are ordinary rail icons; Flow goes first (the same file).
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_flow_once();
        // Flow's overview got its button, right under Flow (the same file).
        shared_settings::sidebar_rail_bell::migrate_sidebar_rail_all_panes_once();
        // A running turn shows as one line with the agent's newest thought
        // (shared_settings/working_line_default.rs).
        shared_settings::working_line_default::show_one_working_line_once();
        // Start connectors only when used starts on; turn it on once where 15.0.0 saved false
        // (shared_settings/connectors_when_used_default.rs).
        shared_settings::connectors_when_used_default::enable_connectors_when_used_once();
        // The 2026-11-21 dark look is the default for a new install; an existing, set-up settings file
        // keeps the look it had (shared_settings/dark_look_default.rs). Before the first settings read too.
        shared_settings::dark_look_default::keep_old_dark_look_once();
        // Move existing default-theme settings off the dark `#5581a9` accent to `#95d7f6` (and `#0c74a6`
        // in light mode) once (shared_settings/dark_look_default.rs).
        shared_settings::dark_look_default::migrate_default_theme_accent_once();
        // A built-in theme's old solid Your messages and Chat box fills move to its see-through ones
        // once (shared_settings/see_through_chat_fills.rs).
        shared_settings::see_through_chat_fills::migrate_see_through_chat_fills_once();
        // The look settings that were one value for both appearances get a Light setup twin holding the
        // same value, once, after the steps above filled in old defaults (shared_settings/setups_split.rs).
        shared_settings::setups_split::split_setups_once();
        // The dark terminal palette Ghostex saved as the light one by mistake is taken back once
        // (shared_settings/light_palette_repair.rs). After the split, before the first settings read.
        shared_settings::light_palette_repair::repair_light_palette_once(
            terminal_gpui_engine::terminal_palette_is_dark,
        );
        // Fresh installs whose preferred view is Chat default Native mode for Antigravity, Claude Code
        // and Codex; existing installs and Terminal-preferred installs keep what they have.
        shared_settings::native_mode_intro::seed_fresh_install_native_mode_once();
        // VS Code, Beads and Automate are opt-in for new installs; existing users keep them
        // (shared_settings/heavy_views_default.rs). Before the first settings read too.
        shared_settings::heavy_views_default::keep_old_heavy_views_once();
        // "How often do you use agents in the terminal?" is answered once for people who already
        // have Ghostex (shared_settings/agents_in_terminal_default.rs). Before the first settings
        // read too.
        shared_settings::agents_in_terminal_default::answer_for_existing_people_once();
        // Cloud Boxes is off for new installs; whoever already set up a box or provider keeps it on
        // (shared_settings/cloud_boxes_default.rs). Before the first settings read too.
        shared_settings::cloud_boxes_default::keep_cloud_boxes_once();
        // Delayed Send and Close After Done are off for everyone, once; whoever turns one back on
        // keeps it (shared_settings/delayed_actions_default.rs). Before the first settings read too.
        shared_settings::delayed_actions_default::turn_off_delayed_actions_once();
        // Session Tags is off by default; whoever already uses tags keeps it on
        // (shared_settings/session_tags_default.rs). Before the first settings read too.
        shared_settings::session_tags_default::keep_session_tags_once();
        // The CLIProxyAPI hub key files join a saved secret-folder list once (shared_settings/hub_secret_folders.rs).
        shared_settings::hub_secret_folders::add_hub_secret_folders_once();
        // Enable Experimental Features becomes one switch each, once (shared_settings/experimental_switches.rs).
        shared_settings::experimental_switches::migrate_experimental_features_switch_once();
        // Dictate's old default chord moves to Ctrl+Alt+Space once (voice_agent/dictate_hotkey.rs).
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        app::voice_agent::dictate_hotkey::move_old_default_chord_once();
    });
    #[cfg(target_os = "windows")]
    shared_settings::wsl_profile::decide_wsl_profile_once();
    // Windowless web views (Settings > Browser > Pages > Draw web pages in the window) is read once, before CEF starts;
    // a closed app's pending choice and the automatic switch-back apply here (cef/windowless_pages.rs).
    cef::start_windowless_pages(
        shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get(cef::WINDOWLESS_WEB_VIEWS_KEY)
            .and_then(serde_json::Value::as_bool)
            == Some(true),
    );
    cef::prepare_application();
    #[cfg(target_os = "macos")]
    reconcile_gpui_managed_ghostty_config();
    #[cfg(target_os = "macos")]
    {
        mac_languages::set_language_variables();
        crash_report::catch_native_crashes();
    }
    // Workspace chrome background follows the `background` color of
    // Ghostex's terminal config (macOS defaultWorkspaceBackgroundColor parity). Read once
    // before the window opens so first paint already uses the real color.
    initialize_workspace_background_color_from_ghostty_config();
    refresh_gpui_visual_settings(&shared_settings::shared_sidebar_settings_snapshot());
    // Faster rendering is gone (CDXC:Settings 2026-12-11 in the settings catalog): every window
    // draws in full, whatever `GPUI_VIEW_RETENTION` says, as when the setting was off.
    gpui::set_default_view_retention(false);

    let application = gpui_platform::application().with_assets(assets::GhostexAssets);
    // OS-integration URL/file opens (ghostex:// + Finder Open With) hook the
    // platform's application:openURLs: delegate before the run loop starts so
    // launch-time opens are buffered until the app entity registers.
    #[cfg(target_os = "macos")]
    application.on_open_urls(queue_gpui_os_integration_urls);
    application.run(move |cx| {
        #[cfg(all(feature = "freeze-detector", unix))]
        freeze_detector::start(cx);
        #[cfg(not(target_os = "macos"))]
        session_link_handoff::start_receiving(launch_links, cx);
        #[cfg(target_os = "windows")]
        cef::register_windows_shutdown(cx);
        #[cfg(target_os = "linux")]
        cef::register_linux_quit_detach(cx);
        // While Display scale is Automatic, follow the desktop's scale live (#1735).
        #[cfg(target_os = "linux")]
        linux_display_scale_watch::start(cx);
        // Before the first window opens, which is placed in zoomed points.
        crate::app::interface_scale_zoom::sync_app_zoom(cx);
        gpui_component::init(cx);
        gpui_component::Theme::update(cx, |theme| {
            theme.cursor_blink = gpui_component::input::CursorBlink::default()
                .with_idle_timeout(std::time::Duration::from_secs(10));
        });
        // A session pill's tooltip is its hover card (native_chat/session_card.rs).
        crate::app::native_chat::session_card::install(cx);
        crate::app::helpers::install_tooltip_backdrop(cx);
        // A tooltip with no room beside a web page covers it (element/page_cover.rs).
        crate::app::element::page_cover::install_tooltip_cover(cx);
        // An agent resizing a page on screen hides it behind its picture (cef/shell/agent_page_size.rs).
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        {
            let async_cx = cx.to_async();
            let foreground = cx.foreground_executor().clone();
            cef::set_agent_page_size_redraw(Box::new(move || {
                let mut async_cx = async_cx.clone();
                foreground
                    .spawn(async move {
                        let _ = async_cx.update(|cx| cx.refresh_windows());
                    })
                    .detach();
            }));
        }
        // Every text field's right-click menu is Ghostex's own (window/text_field_menu.rs).
        crate::app::window::text_field_menu::install(cx);
        // A focused windowless page gets its keys before Ghostex's shortcuts
        // (element/page_keys.rs).
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        crate::app::element::page_keys::install(cx);
        crate::app::element::sign_in_window::install(cx);
        // The code-colouring languages load off the main thread right after `firstFrame`
        // (`code_grammars::install`, workspace_windows/open.rs).
        // CDXC:Clipboard 2026-11-14 WHY: the terminal's copy and paste keys work in every text
        // field as they do in the terminal: the CUA keys (Ctrl+Insert / Shift+Insert) on Windows
        // and Linux, and on Linux Ghostty's Ctrl+Shift+C / Ctrl+Shift+V too. Ghostex tags its
        // window `terminal` for Hyprland (linux_hyprland.rs), so Omarchy's Super+C / Super+V send
        // Ctrl+Shift+C / Ctrl+Shift+V to it (Ctrl+Insert / Shift+Insert before Omarchy changed
        // them), and Superwhisper pastes a dictation with Ctrl+Shift+V; without these the chat
        // box ignored both (CDXC:Clipboard 2026-11-14 DECISION in
        // packages/settings-catalog/src/hotkeys.rs). Supersedes the 2026-10-28 version, which
        // bound the CUA keys only.
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new(
            "ctrl-insert",
            gpui_component::input::Copy,
            Some("Input"),
        )]);
        cx.bind_keys([KeyBinding::new(
            "shift-insert",
            gpui_component::input::Paste,
            Some("Input"),
        )]);
        #[cfg(target_os = "linux")]
        cx.bind_keys([
            KeyBinding::new("ctrl-shift-c", gpui_component::input::Copy, Some("Input")),
            KeyBinding::new("ctrl-shift-v", gpui_component::input::Paste, Some("Input")),
        ]);
        // CDXC:Clipboard 2026-11-19 WHY: the same copy keys copy a selection in the floating ask
        // panel (native_chat/dock_ask_modal.rs, key context `DockAskPanel`): its `Root` copies
        // the window's selection on `Copy`, but gpui-component binds only Ctrl+C there, so on
        // Omarchy, whose Super+C sends Ctrl+Shift+C (or Ctrl+Insert) to Ghostex's
        // `terminal`-tagged windows, a selection in the panel never reached the clipboard.
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new(
            "ctrl-insert",
            gpui_component::input::Copy,
            Some("DockAskPanel"),
        )]);
        #[cfg(target_os = "linux")]
        cx.bind_keys([KeyBinding::new(
            "ctrl-shift-c",
            gpui_component::input::Copy,
            Some("DockAskPanel"),
        )]);
        ui_fonts::register(cx);
        crate::app::window::frosted_host::register_frosted_tooltip_root_plugin(cx);
        crate::app::window::modal_popover_host::install_frosted_modal_popover_host();
        crate::app::path_links::install_path_links(cx);
        apply_gpui_component_theme(cx);
        ui_fonts::apply_fonts(
            shared_settings::shared_sidebar_settings_snapshot().object(),
            cx,
        );
        // A saved Ghostty list draws in its first installed entry, which only this read can tell.
        let read_fonts = ui_fonts::read_installed_families(cx);
        cx.spawn(async move |cx| {
            read_fonts.await;
            cx.update(|cx| {
                ui_fonts::apply_fonts(
                    shared_settings::shared_sidebar_settings_snapshot().object(),
                    cx,
                );
            });
        })
        .detach();
        #[cfg(target_os = "macos")]
        {
            let source_id = app_icon::source_id_from_settings(
                shared_settings::shared_sidebar_settings_snapshot().object(),
            );
            let _ = app_icon::apply_persisted_source_id(&source_id);
        }
        // The vendored JetBrains Mono Nerd Font faces (~8.7 MB unpacked off-thread by
        // `prewarm_gpui_terminal_engine_fonts` above) are registered with the OS text system after
        // `firstFrame` (workspace_windows/open.rs) and on demand before the first Terminal, Chat,
        // or Docs view renders, keeping ~6 ms of CoreText registration off the pre-window path.
        // Native app menu bar (macOS installMainMenu parity); menu actions
        // dispatch through the focused window's normal action chain.
        cx.set_menus(ghostex_gpui_main_menus_for_source_focus(false));
        // The Language's file, from gxserver (CDXC:Languages 2026-12-03 in packages/i18n).
        crate::app::gx_store::language_files::start(cx);
        /*
        CDXC:Hotkeys 2026-08-03:
        Do not bind Cmd+A in CEF_KEY_CONTEXT. Source must receive the original
        trusted chord so Monaco can run its editor-owned Select All command;
        Browser and other CEF surfaces keep their native AppKit selectAll:
        bridge in GpuiCefAppKitHooks.m.
        */
        let shell_key_bindings = vec![
            KeyBinding::new("f12", OpenCommandPane, None),
            KeyBinding::new("f5", ReloadFocusedBrowser, Some(BROWSER_KEY_CONTEXT)),
            KeyBinding::new(
                "escape",
                TitlebarDropdownCancel,
                Some(TITLEBAR_DROPDOWN_KEY_CONTEXT),
            ),
            KeyBinding::new("escape", TitlebarDropdownCancel, Some(CEF_KEY_CONTEXT)),
            KeyBinding::new(
                "tab",
                gpui::NoAction {},
                Some(terminal_element::TERMINAL_KEY_CONTEXT),
            ),
            KeyBinding::new(
                "shift-tab",
                gpui::NoAction {},
                Some(terminal_element::TERMINAL_KEY_CONTEXT),
            ),
        ];
        #[cfg(target_os = "macos")]
        let shell_key_bindings = {
            let mut bindings = shell_key_bindings;
            bindings.extend([
                KeyBinding::new("cmd-q", QuitGhostexGpui, None),
                KeyBinding::new("cmd-h", HideGhostexGpui, None),
                KeyBinding::new("alt-cmd-h", HideGhostexGpuiOthers, None),
                KeyBinding::new("cmd-m", MinimizeGhostexGpuiWindow, None),
                KeyBinding::new("cmd-`", CycleGhostexGpuiWindows, None),
            ]);
            bindings
        };
        cx.bind_keys(shell_key_bindings);
        // Paste, find, zoom, close and the other app-action keys bind at the chord Settings gives
        // them (app/shell_hotkeys.rs, which also keeps Ctrl+Shift+V terminal paste), then the
        // user's configured hotkey table binds after them so configured chords win conflicts.
        // Ids dispatch through the shared runGhostexHotkeyAction route regardless of which
        // surface has focus.
        crate::app::shell_hotkeys::gpui_bind_hotkeys_from_settings(cx);
        crate::app::first_use::note_install();
        gpui_prewarm_ghostex_editor_daemon();
        crate::app::interface_scale_zoom::answer_zoom_keys_everywhere(cx);
        cx.on_action(|_: &NewGhostexGpuiWindow, cx| {
            // A key press dispatches while its window is mid-update; the new window reads that
            // window's frame and project, so it opens on the next turn.
            cx.defer(crate::app::workspace_windows::open_new_workspace_window);
        });
        cx.on_action(|action: &ActivateGhostexGpuiWindow, cx| {
            let number = action.number;
            cx.defer(move |cx| {
                crate::app::workspace_windows::activate_workspace_window(number, cx)
            });
        });
        cx.on_action(|_: &CycleGhostexGpuiWindows, cx| {
            cx.defer(crate::app::workspace_windows::activate_next_workspace_window);
        });
        // Window frame persistence (macOS persistMainWindowChrome parity): every
        // window open at the last quit reopens at its saved frame with the
        // multi-monitor rules, else the historical centered default.
        // A clean quit tells the next launch this one didn't crash (go_back/mod.rs).
        cx.on_app_quit(|_| {
            go_back::note_clean_quit();
            // A clean quit is no unfinished Windowless start (cef/windowless_pages.rs).
            cef::note_finished_start();
            async {}
        })
        .detach();
        match go_back_offer {
            Some(offer) => go_back::window::open(
                offer,
                Box::new(crate::app::workspace_windows::open_saved_workspace_windows),
                cx,
            ),
            None => crate::app::workspace_windows::open_saved_workspace_windows(cx),
        }
        /*
        CDXC:PlatformSupport 2026-10-01 WHY:
        The workspace windows own application lifetime. App-modal, toast,
        and titlebar child windows can still be registered when the user closes
        the last workspace window, so waiting for `cx.windows()` to become empty
        leaves a headless Ghostex process holding CEF's persistent-profile
        singleton. A subsequent Ghostex.exe then reaches `cef_initialize` while
        that stale owner is alive and exits with "CEF initialization returned
        false". Quit when the last workspace window closes (File > New Window
        can open more than one, app/workspace_windows/); keep the
        empty-window arm for defensive parity if a platform closes every child
        before this observer. Supersedes the 2026-08-02 rule that quit on the
        main window's close.
        */
        cx.on_window_closed(move |cx, window_id| {
            #[cfg(target_os = "linux")]
            cef::detach_native_views_of_closing_window(window_id);
            let closed = crate::app::workspace_windows::workspace_window_closed(window_id, cx);
            if matches!(
                closed,
                crate::app::workspace_windows::WorkspaceWindowClosed::Last
            ) || cx.windows().is_empty()
            {
                GPUI_APP_QUIT_IN_PROGRESS.store(true, Ordering::Release);
                cx.quit();
            }
        })
        .detach();
        #[cfg(target_os = "linux")]
        install_linux_sigterm_handler(cx);
    });
    cef::shutdown();
}

#[cfg(target_os = "linux")]
static LINUX_INHERITED_WAYLAND_DISPLAY: std::sync::OnceLock<Option<String>> =
    std::sync::OnceLock::new();

/// The Wayland socket name the process inherited before main() removed it
/// from the environment to force gpui's X11 backend. Terminal child
/// processes get it back (terminal_gpui_engine spawn env) so user-launched
/// GUI apps keep running native Wayland even though this app is X11.
#[cfg(target_os = "linux")]
pub(crate) fn linux_inherited_wayland_display() -> Option<&'static str> {
    LINUX_INHERITED_WAYLAND_DISPLAY
        .get()
        .and_then(|value| value.as_deref())
}

/// CDXC:PlatformSupport 2026-10-28 WHY:
/// The Linux app hides `WAYLAND_DISPLAY` from its own environment to run as an X11 client (`force_gpui_x11_backend_for_windowed_cef` below), and every program it started inherited the gap. On Omarchy `xdg-open` started Chromium, which is set to run on Wayland only, and it quit at once with "Failed to connect to Wayland display" while `xdg-open` still reported success: the onboarding's YouTube link, Settings links, Open In and Reveal did nothing, and gxserver handed the gap to every agent session (browser sign-ins, `wl-copy`). Programs Ghostex starts get the inherited value back, as terminals already do (terminal_gpui_engine.rs); the app process itself stays X11.
pub(crate) fn restore_wayland_display_for_process_command(command: &mut std::process::Command) {
    #[cfg(target_os = "linux")]
    if let Some(wayland_display) = linux_inherited_wayland_display() {
        command.env("WAYLAND_DISPLAY", wayland_display);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = command;
}

#[cfg(target_os = "linux")]
fn linux_wayland_socket_reachable(wayland_display: &str) -> bool {
    let socket_path = if wayland_display.starts_with('/') {
        PathBuf::from(wayland_display)
    } else {
        let Some(runtime_dir) = env::var_os("XDG_RUNTIME_DIR").filter(|value| !value.is_empty())
        else {
            return false;
        };
        PathBuf::from(runtime_dir).join(wayland_display)
    };
    // A hung compositor with a full listen queue blocks the connect. Every caller is about to exit
    // the process, so a connect left waiting on the thread ends with it.
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        sender
            .send(std::os::unix::net::UnixStream::connect(&socket_path).is_ok())
            .ok();
    });
    receiver
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn exit_without_linux_display(
    reason: &str,
    display: Option<&str>,
    wayland_display: Option<&str>,
    connect_error: Option<&str>,
) -> ! {
    let wayland_reachable = wayland_display.is_some_and(linux_wayland_socket_reachable);
    match (display, connect_error, wayland_reachable) {
        (Some(display), Some(error), true) => {
            eprintln!(
                "Ghostex could not connect to the X11 display {display:?} ({error}). On Linux, Ghostex currently requires X11 or XWayland for its embedded views. Check that XWayland is enabled and running, or check your DISPLAY setting."
            );
        }
        (Some(display), Some(error), false) => {
            eprintln!(
                "Ghostex could not connect to the X11 display {display:?} ({error}). Start Ghostex from a graphical session with an X11 or XWayland display running."
            );
        }
        (None, _, true) => {
            eprintln!(
                "Ghostex could not open because DISPLAY is not set. On Linux, Ghostex currently requires X11 or XWayland for its embedded views. Enable XWayland or set DISPLAY before starting Ghostex."
            );
        }
        _ => {
            eprintln!(
                "Ghostex could not open because no display server is available (DISPLAY is not set). Start Ghostex from a graphical session with an X11 or XWayland display running."
            );
        }
    }
    support_logs::append_always(
        support_logs::GpuiSupportLog::HostLifecycle,
        "gpui.host.displayUnavailable",
        serde_json::json!({
            "reason": reason,
            "display": display.unwrap_or(""),
            "hasWaylandDisplay": wayland_display.is_some(),
            "waylandReachable": wayland_reachable,
            "error": connect_error.unwrap_or(""),
        }),
    );
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
fn force_gpui_x11_backend_for_windowed_cef() {
    /*
    CDXC:PlatformSupport 2026-07-04:
    Linux v1 runs the whole app as an X11 client (XWayland on Wayland
    desktops): CEF child-browser windows can only be reparented into an X11
    window, and that constraint is app-wide because the host GPUI window
    itself must be X11. gpui exposes no explicit backend constructor
    (LinuxPlatform/X11Client are crate-private); its selection input is
    guess_compositor()'s WAYLAND_DISPLAY/DISPLAY environment probe, the same
    mechanism Zed documents as `WAYLAND_DISPLAY='' zed`. Removing the
    variable here — before any thread can read the environment — is therefore
    the intended API, not a workaround.
    Chromium's Ozone side of the same constraint lives in
    cef/linux_x11.rs (`--ozone-platform=x11`). Accepted v1 trade-offs,
    revisited when browser OSR unlocks native Wayland (plan Phase 4):
    fractional-scaling sharpness and weaker IME under XWayland.

    CDXC:PlatformSupport 2026-12-06 WHY:
    Checking only that DISPLAY is non-empty let a stale or unreachable DISPLAY
    (such as `:0` after XWayland closed, GitHub #1246 and #1262) pass through
    into GPUI, where LinuxPlatform::connect_initially panicked on the main
    thread at platform.rs:381 and recorded a crash report. Connecting via
    x11rb here verifies the X server answers before go_back::note_launch() or
    GPUI starts, exiting with a plain message on stderr and an entry in
    gpui-host-lifecycle.log when no X11 display answers.
    */
    let inherited = env::var("WAYLAND_DISPLAY")
        .ok()
        .filter(|value| !value.is_empty());
    let _ = LINUX_INHERITED_WAYLAND_DISPLAY.set(inherited);
    let inherited_wayland = linux_inherited_wayland_display();

    let display = env::var("DISPLAY")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let Some(display) = display else {
        exit_without_linux_display("missingDisplay", None, inherited_wayland, None);
    };

    let (connection, screen_index) = match connect_x11_display_with_timeout(&display) {
        Ok(connection) => connection,
        Err((reason, error)) => {
            exit_without_linux_display(reason, Some(&display), inherited_wayland, Some(&error));
        }
    };

    // SAFETY: called before GPUI or any other background thread starts, so no
    // concurrent environment access is possible.
    unsafe { env::remove_var("WAYLAND_DISPLAY") };

    linux_x11_scale::pin_gpui_x11_scale_factor(&connection, screen_index);
}

/// CDXC:PlatformSupport 2026-12-17 WHY:
/// When XWayland crashes under Hyprland, Hyprland keeps listening on the X socket (`/tmp/.X11-unix/X0`) and never accepts or restarts the server, so `x11rb::connect` sat forever waiting for the setup reply and a relaunched Ghostex showed no window and no error (m7-arch, 2026-12-17). The connect runs on a short-lived thread with a deadline; on timeout main() exits through `exit_without_linux_display` before it touches the environment, so the thread still blocked in the connect never races `remove_var`.
#[cfg(target_os = "linux")]
fn connect_x11_display_with_timeout(
    display: &str,
) -> Result<(x11rb::rust_connection::RustConnection, usize), (&'static str, String)> {
    // Long enough for a compositor that starts XWayland on the first connection (GNOME, KDE).
    const X11_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
    let (sender, receiver) = std::sync::mpsc::channel();
    let display_name = display.to_string();
    let probe = std::thread::Builder::new()
        .name("x11-display-probe".into())
        .spawn(move || {
            // The receiver is gone only after main() gave up and is exiting.
            sender.send(x11rb::connect(Some(&display_name))).ok();
        })
        .map_err(|error| ("x11ConnectFailed", error.to_string()))?;
    match receiver.recv_timeout(X11_CONNECT_TIMEOUT) {
        Ok(result) => {
            // The probe has sent its result and is finishing; join it so no thread is left when
            // main() edits the environment.
            probe.join().ok();
            result.map_err(|error| ("x11ConnectFailed", error.to_string()))
        }
        Err(_) => Err((
            "x11ConnectTimedOut",
            format!(
                "the X server did not answer within {} seconds; XWayland may have crashed, and logging out and back in restarts it",
                X11_CONNECT_TIMEOUT.as_secs()
            ),
        )),
    }
}

/// The X11 class (`WM_CLASS`) of every Ghostex window on Linux. Every window passes it as
/// `WindowOptions::app_id`, pop-ups and other override-redirect windows included.
///
/// CDXC:PlatformSupport 2026-11-17 WHY:
/// User, on Omarchy: "im not able to click on this on arch … it closes the usage pop up as soon as i try to. works on mac tho". Omarchy ships a Hyprland rule that sets `no_focus` on every floating XWayland window with an empty class and an empty title (default/hypr/windows.lua, "Fix some dragging issues with XWayland"). The work area and sidebar dropdowns (the usage pop-up, Notifications, Jobs, Share, the Start, Git and ⋯ menus), the hub and links hover cards and the modal close button opened without a class or title, so Hyprland's hit test skipped them, took a click on one for a click on the Ghostex window under it and raised that window over the pop-up: the usage pop-up's Rate limit resets list seemed to close the pop-up, which was only hidden behind the window. A window with the class is never matched by that rule.
fn gpui_platform_window_app_id() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        Some("ghostex".to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn gpui_platform_window_icon() -> Option<Arc<image::RgbaImage>> {
    #[cfg(target_os = "linux")]
    {
        Some(
            GPUI_LINUX_WINDOW_ICON
                .get_or_init(|| {
                    let source = image::load_from_memory_with_format(
                        assets::APP_ICON_PNG,
                        image::ImageFormat::Png,
                    )
                    .expect("the embedded Ghostex Linux window icon must be a valid PNG")
                    .into_rgba8();
                    let (mut left, mut top) = (source.width(), source.height());
                    let (mut right, mut bottom) = (0, 0);
                    let mut found_visible_pixel = false;
                    for (x, y, pixel) in source.enumerate_pixels() {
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
                        "the embedded Ghostex Linux window icon must contain visible pixels"
                    );
                    Arc::new(
                        image::imageops::crop_imm(
                            &source,
                            left,
                            top,
                            right - left + 1,
                            bottom - top + 1,
                        )
                        .to_image(),
                    )
                })
                .clone(),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn reconcile_gpui_managed_ghostty_config() {
    let snapshot = shared_settings::shared_sidebar_settings_snapshot();
    let settings = snapshot.gpui_terminal_engine_settings();
    /*
    CDXC:Clipboard 2026-08-06:
    Older Ghostex managed blocks set `mouse-shift-capture = always`. When a
    full-screen application enables mouse reporting, that sends Shift-drag to
    the PTY too, leaving no gesture that can create the local selection Cmd-C
    requires. Reconcile the managed key to `false` so Shift keeps the standard
    terminal selection override for local and SSH-attached sessions. The same
    startup pass repairs the historical explicit theme color overrides while
    preserving user-authored lines outside Ghostex's marked block.
    */
    let mut keys = vec!["mouse-shift-capture"];
    if !settings.ghostty_theme.is_empty() {
        keys.push("theme");
    }
    let _ = shared_settings::write_ghostty_terminal_config_from_settings_object(
        snapshot.object(),
        &keys,
    );
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
#[derive(Clone, Copy)]
enum GpuiWindowCaptionControl {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl GpuiWindowCaptionControl {
    fn element_id(self) -> &'static str {
        match self {
            Self::Minimize => "ghostex-gpui-titlebar-window-minimize",
            Self::Maximize => "ghostex-gpui-titlebar-window-maximize",
            Self::Restore => "ghostex-gpui-titlebar-window-restore",
            Self::Close => "ghostex-gpui-titlebar-window-close",
        }
    }

    fn icon_path(self) -> &'static str {
        match self {
            Self::Minimize => TITLEBAR_ICON_WINDOW_MINIMIZE,
            Self::Maximize => TITLEBAR_ICON_WINDOW_MAXIMIZE,
            Self::Restore => TITLEBAR_ICON_WINDOW_RESTORE,
            Self::Close => TITLEBAR_ICON_WINDOW_CLOSE,
        }
    }

    fn icon_size(self) -> f32 {
        match self {
            Self::Close => 14.0,
            Self::Minimize | Self::Maximize | Self::Restore => 12.0,
        }
    }

    #[cfg(target_os = "windows")]
    fn window_control_area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Maximize | Self::Restore => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }
}

/// CDXC:CefRuntime 2026-12-25 WHY:
/// On Linux, `cargo xtask start`, `ghostex app-update restart`, and test-copy scripts terminate
/// Ghostex with `SIGTERM`. With the default disposition the process exited immediately without
/// running `cef::shutdown()`, leaking a `/tmp/org.chromium.Chromium.*` singleton socket directory
/// on every restart. Turning the first `SIGTERM` into a clean `cx.quit()` runs GPUI's quit hooks
/// and `cef::shutdown()`; a second `SIGTERM` or a 5-second hang falls back to `_exit(143)`.
#[cfg(target_os = "linux")]
static LINUX_SIGTERM_PIPE_WRITE: std::sync::atomic::AtomicI32 =
    std::sync::atomic::AtomicI32::new(-1);
#[cfg(target_os = "linux")]
static LINUX_SIGTERM_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(target_os = "linux")]
extern "C" fn on_linux_sigterm(_signal: libc::c_int) {
    let count = LINUX_SIGTERM_COUNT.fetch_add(1, Ordering::SeqCst) + 1;
    if count >= 2 {
        // SAFETY: `_exit` is async-signal-safe; exit immediately on a second SIGTERM.
        unsafe { libc::_exit(128 + libc::SIGTERM) };
    }
    let write_fd = LINUX_SIGTERM_PIPE_WRITE.load(Ordering::Acquire);
    if write_fd >= 0 {
        let byte: u8 = 1;
        // SAFETY: `write` on a non-blocking pipe fd is async-signal-safe; saving and restoring
        // `errno` avoids clobbering the interrupted thread's `errno` if `write` fails.
        unsafe {
            let errno_ptr = libc::__errno_location();
            let saved_errno = *errno_ptr;
            let _ = libc::write(write_fd, (&byte as *const u8).cast(), 1);
            *errno_ptr = saved_errno;
        }
    }
}

#[cfg(target_os = "linux")]
fn set_linux_sigterm_action() -> bool {
    // SAFETY: `on_linux_sigterm` uses only async-signal-safe operations (atomics, errno
    // save/restore, write, _exit).
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_linux_sigterm as extern "C" fn(libc::c_int) as usize;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut()) == 0
    }
}

/// Re-installs Ghostex's Linux `SIGTERM` handler onto the existing self-pipe after
/// `cef::initialize()` succeeds. Chromium's `InstallShutdownSignalHandlers()` overwrites `SIGTERM`
/// during lazy CEF startup, which would otherwise bypass GPUI's clean quit and `cef::shutdown()`.
/// No-op if the handler was not installed.
#[cfg(target_os = "linux")]
pub(crate) fn reinstall_linux_sigterm_handler() {
    if LINUX_SIGTERM_PIPE_WRITE.load(Ordering::Acquire) < 0 {
        return;
    }
    let _ = set_linux_sigterm_action();
}

#[cfg(target_os = "linux")]
fn install_linux_sigterm_handler(cx: &App) {
    let mut fds = [-1 as libc::c_int; 2];
    // SAFETY: `fds` is a valid 2-element buffer for `pipe2`.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return;
    }
    let (read_fd, write_fd) = (fds[0], fds[1]);
    // SAFETY: `write_fd` is a valid open descriptor returned by `pipe2`.
    unsafe {
        let flags = libc::fcntl(write_fd, libc::F_GETFL);
        if flags >= 0 {
            let _ = libc::fcntl(write_fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
    LINUX_SIGTERM_PIPE_WRITE.store(write_fd, Ordering::Release);

    if !set_linux_sigterm_action() {
        LINUX_SIGTERM_PIPE_WRITE.store(-1, Ordering::Release);
        // SAFETY: closing our own descriptors after `sigaction` failed.
        unsafe {
            libc::close(read_fd);
            libc::close(write_fd);
        }
        return;
    }

    let (tx, rx) = futures::channel::oneshot::channel::<()>();
    cx.spawn(async move |cx| {
        if rx.await.is_ok() {
            GPUI_APP_QUIT_IN_PROGRESS.store(true, Ordering::Release);
            cx.update(|cx| cx.quit());
        }
    })
    .detach();

    spawn_startup_thread("ghostex-sigterm", move || {
        let mut pollfd = libc::pollfd {
            fd: read_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            // SAFETY: `pollfd` points to a valid single-element `pollfd`.
            let rc = unsafe { libc::poll(&mut pollfd, 1, -1) };
            if rc > 0 {
                let mut byte = 0u8;
                // SAFETY: draining the 1-byte wakeup marker from our own pipe.
                unsafe {
                    let _ = libc::read(read_fd, (&mut byte as *mut u8).cast(), 1);
                    libc::close(read_fd);
                }
                break;
            }
            if rc < 0 {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                // SAFETY: closing our own descriptor on unexpected `poll` error.
                unsafe { libc::close(read_fd) };
                return;
            }
        }
        let _ = tx.send(());
        // Fall back to immediate exit if GPUI or `cef::shutdown()` hangs past 5 seconds.
        thread::sleep(Duration::from_secs(5));
        // SAFETY: `_exit` terminates immediately after graceful shutdown timed out.
        unsafe { libc::_exit(128 + libc::SIGTERM) };
    });
}
