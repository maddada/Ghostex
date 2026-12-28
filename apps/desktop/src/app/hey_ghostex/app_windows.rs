//! The windows of the apps on the screens, front to back, and which part of the screen a picture of
//! something the user drew shows.
//!
//! CDXC:HeyGhostex 2026-12-26 DECISION: User (Q3005, "The whole window, with your circle on it"): the picture was cut close around the circle, which "just shows me what's in the circle not some thing outside of it a bit or maybe the window". And, afraid that a window on top gets lost (Q3009, "Around all windows of that app"): the part goes around every window of that app that overlaps, such as Settings over Ghostex. It is always cut out of the picture of the whole screen, so what lies over a window is in it. A picture of one window, asked for from the system, would leave that out.

use gpui::{Bounds, Pixels, Point, point, px, size};

use crate::app::ghostex_capture::placement::Screen;

/// Where the windows can't be read, this much around a drawing, and at least this much.
const AROUND: f32 = 160.0;
const LEAST: (f32, f32) = (900.0, 600.0);
/// Around a drawing that reaches out of its window.
const BESIDE: f32 = 16.0;
/// A window that shows this little isn't worth a bigger picture.
const SHOWS: f32 = 0.06;
/// Points a side that are looked at to tell how much of a window shows.
const LOOKS: u32 = 14;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct AppWindow {
    /// The same for every window of an app: its process, or its name.
    pub(super) app: String,
    /// "Chrome — Ghostex website".
    pub(super) name: String,
    /// In GPUI's global space.
    pub(super) bounds: Bounds<Pixels>,
}

/// The windows there are, the front one first. Blocking, a few milliseconds. Empty when the system
/// doesn't say.
pub(super) fn read(screens: &[Screen], scale: f32) -> Vec<AppWindow> {
    system::read(screens, scale)
        .into_iter()
        .filter(|window| window.bounds.size.width > px(1.0) && window.bounds.size.height > px(1.0))
        .collect()
}

pub(super) fn at(windows: &[AppWindow], place: Point<Pixels>) -> Option<&AppWindow> {
    windows.iter().find(|window| window.bounds.contains(&place))
}

/// How much of `window` shows, other windows of its app counted as itself: from 0 to 1.
fn shows(windows: &[AppWindow], window: &AppWindow, screen: Bounds<Pixels>) -> f32 {
    let steps = 0..LOOKS;
    let share = |step: u32| (step as f32 + 0.5) / LOOKS as f32;
    let seen = steps
        .clone()
        .flat_map(|x| steps.clone().map(move |y| (share(x), share(y))))
        .filter(|(x, y)| {
            let bounds = window.bounds;
            let place = bounds.origin + point(bounds.size.width * *x, bounds.size.height * *y);
            screen.contains(&place)
                && at(windows, place).is_some_and(|front| front.app == window.app)
        })
        .count();
    seen as f32 / (LOOKS * LOOKS) as f32
}

/// `window` and every window of its app that overlaps it, or one of those, and shows.
fn whole_app(windows: &[AppWindow], window: &AppWindow, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let mut left: Vec<&AppWindow> = windows
        .iter()
        .filter(|other| other.app == window.app && *other != window)
        .filter(|other| shows(windows, other, screen) >= SHOWS)
        .collect();
    let mut taken = vec![window.bounds];
    while let Some(next) = left
        .iter()
        .position(|other| taken.iter().any(|taken| taken.intersects(&other.bounds)))
    {
        taken.push(left.swap_remove(next).bounds);
    }
    let first = taken[0];
    taken.into_iter().fold(first, |all, one| all.union(&one))
}

/// The part of `screen` a picture of something `drawn` shows, which is about the window at `place`.
/// All in GPUI's global space.
pub(super) fn part(
    windows: &[AppWindow],
    drawn: Bounds<Pixels>,
    place: Point<Pixels>,
    screen: Bounds<Pixels>,
) -> Bounds<Pixels> {
    if windows.is_empty() {
        return roomy(drawn, screen);
    }
    // The desktop itself: what is meant can be anywhere on it.
    let Some(window) = at(windows, place) else {
        return screen;
    };
    let app = whole_app(windows, window, screen);
    let beside = drawn.dilate(px(BESIDE));
    let reaches_out = !app.contains(&drawn.origin) || !app.contains(&drawn.bottom_right());
    let part = if reaches_out { app.union(&beside) } else { app };
    part.intersect(&screen)
}

fn roomy(drawn: Bounds<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let extent = |drawn: Pixels, least: f32, most: Pixels| {
        (drawn + px(2.0 * AROUND)).max(px(least)).min(most)
    };
    let wide = extent(drawn.size.width, LEAST.0, screen.size.width);
    let high = extent(drawn.size.height, LEAST.1, screen.size.height);
    let center = drawn.center();
    let left = (center.x - wide / 2.0).clamp(screen.left(), screen.right() - wide);
    let top = (center.y - high / 2.0).clamp(screen.top(), screen.bottom() - high);
    Bounds::new(point(left, top), size(wide, high))
}

#[cfg(target_os = "macos")]
mod system {
    use gpui::{Bounds, point, px, size};

    use super::{AppWindow, Screen};

    const MOST: usize = 128;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Found {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        pid: i32,
        name: [std::ffi::c_char; 512],
    }

    unsafe extern "C" {
        fn GhostexGpuiAppWindows(found: *mut Found, capacity: u32) -> u32;
    }

    pub(super) fn read(_: &[Screen], _: f32) -> Vec<AppWindow> {
        let nothing = Found {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            pid: 0,
            name: [0; 512],
        };
        let mut found = vec![nothing; MOST];
        // SAFETY: the shim fills at most `MOST` entries and ends every name with a zero.
        let count = unsafe { GhostexGpuiAppWindows(found.as_mut_ptr(), MOST as u32) } as usize;
        found
            .iter()
            .take(count)
            .map(|found| AppWindow {
                app: found.pid.to_string(),
                // SAFETY: as above.
                name: unsafe { std::ffi::CStr::from_ptr(found.name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned(),
                bounds: Bounds::new(
                    point(
                        px(crate::app::app_zoom::from_system_points(found.x)),
                        px(crate::app::app_zoom::from_system_points(found.y)),
                    ),
                    size(
                        px(crate::app::app_zoom::from_system_points(found.width)),
                        px(crate::app::app_zoom::from_system_points(found.height)),
                    ),
                ),
            })
            .collect()
    }
}

#[cfg(target_os = "windows")]
mod system {
    use gpui::{Bounds, point, px, size};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };

    use super::{AppWindow, Screen};

    unsafe extern "system" fn found(hwnd: HWND, list: LPARAM) -> i32 {
        // SAFETY: `read` hands over its list and waits for the end of the enumeration.
        unsafe { (*(list as *mut Vec<HWND>)).push(hwnd) };
        1
    }

    fn attribute<T>(hwnd: HWND, which: u32, mut value: T) -> Option<T> {
        // SAFETY: `value` is as big as the size that goes with it.
        let read = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                which,
                (&mut value as *mut T).cast(),
                std::mem::size_of::<T>() as u32,
            )
        };
        (read == 0).then_some(value)
    }

    fn describe(hwnd: HWND, scale: f32) -> Option<AppWindow> {
        // SAFETY: a window that is gone by now makes these answer nothing.
        let (shows, style, mut pid) = unsafe {
            (
                IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0,
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
                0u32,
            )
        };
        if !shows || style & WS_EX_TRANSPARENT != 0 {
            return None;
        }
        // One on another virtual desktop, or a suspended store app.
        if attribute(hwnd, DWMWA_CLOAKED as u32, 0u32).unwrap_or(0) != 0 {
            return None;
        }
        // SAFETY: as above.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        // The card, the tab and the capture button float over everything.
        if pid == unsafe { GetCurrentProcessId() } && style & WS_EX_TOPMOST != 0 {
            return None;
        }
        let nothing = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let frame = attribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, nothing)?;
        let mut title = [0u16; 512];
        // SAFETY: writes at most `title.len()` characters.
        let length = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
        let at = |value: i32| px(value as f32 / scale);
        Some(AppWindow {
            app: pid.to_string(),
            name: String::from_utf16_lossy(&title[..length.max(0) as usize]),
            bounds: Bounds::new(
                point(at(frame.left), at(frame.top)),
                size(at(frame.right - frame.left), at(frame.bottom - frame.top)),
            ),
        })
    }

    pub(super) fn read(_: &[Screen], scale: f32) -> Vec<AppWindow> {
        let mut windows: Vec<HWND> = Vec::new();
        // SAFETY: `found` gets this list and nothing else uses it meanwhile. The front one comes first.
        unsafe { EnumWindows(Some(found), (&mut windows as *mut Vec<HWND>) as LPARAM) };
        windows
            .into_iter()
            .filter_map(|hwnd| describe(hwnd, scale))
            .collect()
    }
}

#[cfg(target_os = "linux")]
mod system {
    use gpui::{Bounds, Pixels, point, px, size};
    use serde_json::Value;

    use super::super::floating::{CARD_TITLE, TITLE};
    use super::super::front_window::{answer, joined};
    use super::{AppWindow, Screen};

    pub(super) fn read(screens: &[Screen], scale: f32) -> Vec<AppWindow> {
        if crate::linux_inherited_wayland_display().is_none() {
            return x11(scale).unwrap_or_default();
        }
        hyprland(screens)
            .or_else(|| sway(screens))
            .unwrap_or_default()
    }

    /// `[x, y, width, height]` on the desktop, in the desktop's own points. Those of the monitor it
    /// is on are not GPUI's, which asks X11, so it is placed by its share of that monitor.
    fn placed(frame: [f32; 4], monitor: [f32; 4], screen: Bounds<Pixels>) -> Bounds<Pixels> {
        let (across, down) = (
            f32::from(screen.size.width) / monitor[2].max(1.0),
            f32::from(screen.size.height) / monitor[3].max(1.0),
        );
        Bounds::new(
            point(
                screen.left() + px((frame[0] - monitor[0]) * across),
                screen.top() + px((frame[1] - monitor[1]) * down),
            ),
            size(px(frame[2] * across), px(frame[3] * down)),
        )
    }

    fn number(value: &Value) -> f32 {
        value.as_f64().unwrap_or_default() as f32
    }

    fn text(value: &Value) -> &str {
        value.as_str().unwrap_or_default()
    }

    fn hyprland(screens: &[Screen]) -> Option<Vec<AppWindow>> {
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        let monitors = answer("hyprctl", &["monitors", "-j"])?;
        let clients = answer("hyprctl", &["clients", "-j"])?;
        let mut found = Vec::new();
        for monitor in monitors.as_array()? {
            let Some(screen) = screens
                .iter()
                .find(|screen| screen.key == text(&monitor["name"]))
            else {
                continue;
            };
            let scale = number(&monitor["scale"]).max(0.1);
            let (mut wide, mut high) = (
                number(&monitor["width"]) / scale,
                number(&monitor["height"]) / scale,
            );
            // Turned on its side.
            if monitor["transform"].as_i64().unwrap_or_default() % 2 == 1 {
                std::mem::swap(&mut wide, &mut high);
            }
            let frame = [number(&monitor["x"]), number(&monitor["y"]), wide, high];
            for client in clients.as_array()? {
                let special = client["workspace"]["id"] == monitor["specialWorkspace"]["id"];
                let here = client["monitor"] == monitor["id"]
                    && client["mapped"] == true
                    && client["hidden"] != true
                    && (special
                        || client["pinned"] == true
                        || client["workspace"]["id"] == monitor["activeWorkspace"]["id"]);
                if !here || [TITLE, CARD_TITLE].contains(&text(&client["title"]).as_ref()) {
                    continue;
                }
                let bounds = placed(
                    [
                        number(&client["at"][0]),
                        number(&client["at"][1]),
                        number(&client["size"][0]),
                        number(&client["size"][1]),
                    ],
                    frame,
                    screen.bounds,
                );
                // Hyprland tells no order. The scratchpad lies over everything, then what is full
                // screen, then what floats, and the one used last in front.
                let full = client["fullscreen"].as_i64().unwrap_or_default() > 0;
                let floats = client["floating"] == true;
                let used = client["focusHistoryID"].as_i64().unwrap_or(i64::MAX);
                found.push((
                    (!special, !full, !floats, used),
                    AppWindow {
                        app: text(&client["class"]).to_string(),
                        name: joined(text(&client["class"]), text(&client["title"]))
                            .unwrap_or_default(),
                        bounds,
                    },
                ));
            }
        }
        found.sort_by_key(|(order, _)| *order);
        Some(found.into_iter().map(|(_, window)| window).collect())
    }

    fn sway(screens: &[Screen]) -> Option<Vec<AppWindow>> {
        fn rect(node: &Value) -> [f32; 4] {
            let rect = &node["rect"];
            ["x", "y", "width", "height"].map(|part| number(&rect[part]))
        }
        /// Floating ones last, the way they are drawn.
        fn windows<'a>(node: &'a Value, found: &mut Vec<&'a Value>) {
            if node["pid"].is_number() && node["visible"] == true {
                found.push(node);
            }
            for list in ["nodes", "floating_nodes"] {
                let nodes = node[list].as_array();
                nodes
                    .into_iter()
                    .flatten()
                    .for_each(|node| windows(node, found));
            }
        }
        std::env::var_os("SWAYSOCK")?;
        let tree = answer("swaymsg", &["-t", "get_tree"])?;
        let mut all = Vec::new();
        for output in tree["nodes"].as_array()? {
            let Some(screen) = screens
                .iter()
                .find(|screen| screen.key == text(&output["name"]))
            else {
                continue;
            };
            let mut found = Vec::new();
            windows(output, &mut found);
            found.retain(|node| ![TITLE, CARD_TITLE].contains(&text(&node["name"]).as_ref()));
            all.extend(found.into_iter().rev().map(|node| {
                let class = &node["window_properties"]["class"];
                let app = node["app_id"].as_str().unwrap_or_else(|| text(class));
                AppWindow {
                    app: app.to_string(),
                    name: joined(app, text(&node["name"])).unwrap_or_default(),
                    bounds: placed(rect(node), rect(output), screen.bounds),
                }
            }));
        }
        Some(all)
    }

    fn x11(scale: f32) -> Option<Vec<AppWindow>> {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, MapState};
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let atom = |name: &str| {
            let asked = connection.intern_atom(false, name.as_bytes()).ok()?;
            Some(asked.reply().ok()?.atom)
        };
        let read = |window: u32, property: u32| {
            let asked = connection
                .get_property(false, window, property, AtomEnum::ANY, 0, 4096)
                .ok()?;
            asked.reply().ok()
        };
        let numbers = |window: u32, property: u32| -> Vec<u32> {
            read(window, property)
                .and_then(|answer| answer.value32().map(Iterator::collect))
                .unwrap_or_default()
        };
        let (state, hidden) = (atom("_NET_WM_STATE")?, atom("_NET_WM_STATE_HIDDEN")?);
        let (desktop, shown) = (atom("_NET_WM_DESKTOP")?, atom("_NET_CURRENT_DESKTOP")?);
        let (edges, shadow) = (atom("_NET_FRAME_EXTENTS")?, atom("_GTK_FRAME_EXTENTS")?);
        let title = atom("_NET_WM_NAME")?;
        let shown = numbers(root, shown).first().copied();
        // The lowest one comes first.
        let stack = numbers(root, atom("_NET_CLIENT_LIST_STACKING")?);
        let describe = |window: u32| {
            let attributes = connection
                .get_window_attributes(window)
                .ok()?
                .reply()
                .ok()?;
            let on = numbers(window, desktop).first().copied();
            // On every desktop.
            let here = on.is_none() || on == Some(u32::MAX) || on == shown;
            if attributes.map_state != MapState::VIEWABLE
                || !here
                || numbers(window, state).contains(&hidden)
            {
                return None;
            }
            let frame = connection.get_geometry(window).ok()?.reply().ok()?;
            let origin = connection.translate_coordinates(window, root, 0, 0).ok()?;
            let origin = origin.reply().ok()?;
            // Left, right, top, bottom: what the window manager draws around it, and the shadow a GTK
            // app draws inside.
            let side = |of: &[u32], side: usize| of.get(side).copied().unwrap_or(0) as f32;
            let (around, inside) = (numbers(window, edges), numbers(window, shadow));
            let grows = |which: usize| side(&around, which) - side(&inside, which);
            let at = |value: f32| px(value / scale);
            let name = read(window, title).map(|title| title.value);
            // WM_CLASS is "instance\0Class\0".
            let class = read(window, AtomEnum::WM_CLASS.into()).map(|class| class.value);
            let class = String::from_utf8_lossy(&class.unwrap_or_default()).into_owned();
            let class = class.trim_end_matches('\0').rsplit('\0').next()?;
            Some(AppWindow {
                app: class.to_string(),
                name: joined(class, &String::from_utf8_lossy(&name.unwrap_or_default()))
                    .unwrap_or_default(),
                bounds: Bounds::new(
                    point(
                        at(f32::from(origin.dst_x) - grows(0)),
                        at(f32::from(origin.dst_y) - grows(2)),
                    ),
                    size(
                        at(f32::from(frame.width) + grows(0) + grows(1)),
                        at(f32::from(frame.height) + grows(2) + grows(3)),
                    ),
                ),
            })
        };
        Some(stack.into_iter().rev().filter_map(describe).collect())
    }
}
