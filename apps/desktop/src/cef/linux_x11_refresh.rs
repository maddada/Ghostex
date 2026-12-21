//! The refresh rate of the monitor an X11 window is on, for windowless pages' frame rate
//! (shell/offscreen/frame_rate.rs).
//!
//! CDXC:CefRuntime 2026-12-10 WHY:
//! The Linux app is an X11 client (XWayland on Wayland desktops, main.rs
//! `force_gpui_x11_backend_for_windowed_cef`), and GPUI's X11 display reports no refresh rate
//! because one X screen spans every monitor. XRandR still knows each monitor's mode (XWayland
//! mirrors the Wayland outputs' modes), so this reads the CRTC under the window's centre. Asked
//! at most every two seconds per window, so a page notices a move to another monitor within that
//! time without a round trip on every frame.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

const RECHECK_AFTER: Duration = Duration::from_secs(2);

/// The time between refreshes of the monitor under the centre of X11 window `window`.
pub(crate) fn x11_window_refresh_interval(window: u32) -> Option<Duration> {
    static CACHE: Mutex<Option<HashMap<u32, (Instant, Option<Duration>)>>> = Mutex::new(None);
    let now = Instant::now();
    let mut cache = CACHE.lock().unwrap_or_else(|poison| poison.into_inner());
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some((checked, interval)) = cache.get(&window)
        && now.duration_since(*checked) < RECHECK_AFTER
    {
        return *interval;
    }
    let interval = query(window);
    cache.retain(|_, (checked, _)| now.duration_since(*checked) < RECHECK_AFTER * 30);
    cache.insert(window, (now, interval));
    interval
}

fn query(window: u32) -> Option<Duration> {
    static CONNECTION: OnceLock<Option<(RustConnection, usize)>> = OnceLock::new();
    let (connection, screen) = CONNECTION
        .get_or_init(|| x11rb::connect(None).ok())
        .as_ref()?;
    let root = connection.setup().roots.get(*screen)?.root;
    let geometry = connection.get_geometry(window).ok()?.reply().ok()?;
    let origin = connection
        .translate_coordinates(window, root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let centre_x = i32::from(origin.dst_x) + i32::from(geometry.width) / 2;
    let centre_y = i32::from(origin.dst_y) + i32::from(geometry.height) / 2;
    let resources = connection
        .randr_get_screen_resources_current(root)
        .ok()?
        .reply()
        .ok()?;
    let mut first_active = None;
    for crtc in &resources.crtcs {
        let Some(info) = connection
            .randr_get_crtc_info(*crtc, resources.config_timestamp)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            continue;
        };
        if info.mode == 0 {
            continue;
        }
        let Some(interval) = resources
            .modes
            .iter()
            .find(|mode| mode.id == info.mode)
            .and_then(|mode| {
                let frame = u64::from(mode.htotal) * u64::from(mode.vtotal);
                (mode.dot_clock != 0 && frame != 0)
                    .then(|| Duration::from_secs_f64(frame as f64 / f64::from(mode.dot_clock)))
            })
        else {
            continue;
        };
        first_active.get_or_insert(interval);
        let inside_x =
            (i32::from(info.x)..i32::from(info.x) + i32::from(info.width)).contains(&centre_x);
        let inside_y =
            (i32::from(info.y)..i32::from(info.y) + i32::from(info.height)).contains(&centre_y);
        if inside_x && inside_y {
            return Some(interval);
        }
    }
    first_active
}
