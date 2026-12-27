//! The part of each monitor windows can fill, without the panels, in the X server's pixels, and
//! whether a window is minimised. Read over sockets, so never from the main thread.

use gpui::{Bounds, Pixels, point, px, size};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, Gravity, MapState,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::app::ghostex_capture::grab_wayland::{Monitor, monitors};

pub(crate) fn screens() -> Vec<Bounds<Pixels>> {
    let monitors = monitors();
    if let Some(panels) = hyprland_panels() {
        return monitors
            .iter()
            .map(|monitor| {
                let whole = bounds(monitor);
                match panels.iter().find(|panels| panels.monitor == monitor.name) {
                    Some(panels) => panels.leave(whole),
                    None => whole,
                }
            })
            .collect();
    }
    let areas = work_areas().unwrap_or_default();
    monitors
        .iter()
        .map(|monitor| {
            let whole = bounds(monitor);
            // One area for each monitor (GNOME), or one around all of them.
            areas
                .iter()
                .map(|area| area.intersect(&whole))
                .filter(|area| area.size.width > px(0.0) && area.size.height > px(0.0))
                .max_by(|a, b| {
                    let covers = |area: &Bounds<Pixels>| {
                        f32::from(area.size.width) * f32::from(area.size.height)
                    };
                    covers(a).total_cmp(&covers(b))
                })
                .unwrap_or(whole)
        })
        .collect()
}

fn bounds(monitor: &Monitor) -> Bounds<Pixels> {
    Bounds::new(
        point(px(monitor.x as f32), px(monitor.y as f32)),
        size(px(monitor.width as f32), px(monitor.height as f32)),
    )
}

/// What Hyprland keeps free on a monitor for bars and docks.
struct Panels {
    monitor: String,
    /// The monitor's width in Hyprland's own units, which are not the X server's while XWayland is
    /// left unscaled (`xwayland:force_zero_scaling`).
    width: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Panels {
    fn leave(&self, whole: Bounds<Pixels>) -> Bounds<Pixels> {
        let ratio = f32::from(whole.size.width) / self.width.max(1.0);
        let side = |side: f32| px((side * ratio).round());
        Bounds::from_corners(
            whole.origin + point(side(self.left), side(self.top)),
            whole.bottom_right() - point(side(self.right), side(self.bottom)),
        )
    }
}

/// Gives the window `native`, the active one, to the monitor `frame` is on and that frame with it.
/// Nothing on a monitor with the same scale.
///
/// CDXC:PlatformSupport 2026-12-27 WHY:
/// Hyprland divides the size an X11 window asks for by the scale of the monitor it counts the window on, and a window that moves itself to another monitor stays counted on the first one (0.57.2). So a window told to fill a monitor with a scale of 1.5 came out half as large again as the monitor, its right edge out of sight. Only Hyprland's own move to a workspace of that monitor changes the count.
pub(crate) fn take_active_window_to(native: u32, frame: Bounds<Pixels>) {
    let moved = || {
        let shown = |whole: Bounds<Pixels>| {
            let shown = whole.intersect(&frame).size;
            f32::from(shown.width).max(0.0) * f32::from(shown.height).max(0.0)
        };
        let to = monitors()
            .into_iter()
            .max_by(|a, b| shown(bounds(a)).total_cmp(&shown(bounds(b))))?;
        let window = ask_hyprland("j/activewindow")?;
        // Asked after Hyprland was: once the window closes, the active one is the main window.
        if window["pid"].as_u64() != Some(std::process::id().into())
            || active_window() != Some(native)
        {
            return None;
        }
        let known = ask_hyprland("j/monitors")?;
        let known = known.as_array()?;
        let to = known
            .iter()
            .find(|known| known["name"] == to.name.as_str())?;
        let from = known
            .iter()
            .find(|known| known["id"] == window["monitor"])?;
        if to["scale"] == from["scale"] {
            return None;
        }
        let address = window["address"].as_str()?;
        // Shown on the monitor's workspace but not counted there, it has to leave it first.
        if window["workspace"]["id"] == to["activeWorkspace"]["id"] {
            move_to_workspace(address, from["activeWorkspace"]["id"].as_i64()?);
        }
        move_to_workspace(address, to["activeWorkspace"]["id"].as_i64()?);
        // At once from here: until it has the frame, the window is off the monitor's edge.
        crate::app::ghostex_capture::platform::set_window_frame(native as usize, frame, 1.0);
        Some(())
    };
    moved();
}

/// Moves the window there and keeps it the active one, with the mouse left where it is (0.56 and
/// later).
///
/// CDXC:PlatformSupport 2026-12-28 WHY:
/// Hyprland takes the mouse along to the window it moves. Putting the mouse back afterwards gave the keyboard to the window under it: a Live page that opened on the other screen lost it to the main window, and Escape and typing missed the page. So the mouse must not move at all, which only `cursor.no_warps` does. It is set and put back within one request, which Hyprland runs in one go.
fn move_to_workspace(address: &str, workspace: i64) {
    let Some(directory) = super::instance_directory() else {
        return;
    };
    let lua = format!(
        r#"eval local kept = hl.get_config("cursor.no_warps"); hl.config({{ cursor = {{ no_warps = true }} }}); local moved, problem = pcall(function() hl.dispatch(hl.dsp.window.move({{ workspace = "{workspace}", follow = true, window = "address:{address}" }})) end); hl.config({{ cursor = {{ no_warps = kept }} }}); if not moved then error(problem) end"#
    );
    if !super::send_request(&directory, &lua).is_ok_and(|answer| answer.trim() == "ok") {
        let _ = super::send_request(
            &directory,
            &format!("dispatch movetoworkspace {workspace},address:{address}"),
        );
    }
}

fn ask_hyprland(request: &str) -> Option<serde_json::Value> {
    let answer = super::send_request(&super::instance_directory()?, request).ok()?;
    serde_json::from_str(answer.trim()).ok()
}

fn hyprland_panels() -> Option<Vec<Panels>> {
    let answer = ask_hyprland("j/monitors")?;
    let panels = answer.as_array()?.iter().filter_map(|monitor| {
        let number = |value: &serde_json::Value| value.as_f64().map(|value| value as f32);
        let turned = monitor["transform"].as_i64().unwrap_or_default() % 2 == 1;
        let across = number(&monitor[if turned { "height" } else { "width" }])?;
        let kept = &monitor["reserved"];
        Some(Panels {
            monitor: monitor["name"].as_str()?.to_string(),
            width: across / number(&monitor["scale"])?.max(0.1),
            left: number(&kept[0])?,
            top: number(&kept[1])?,
            right: number(&kept[2])?,
            bottom: number(&kept[3])?,
        })
    });
    Some(panels.collect())
}

fn numbers(connection: &RustConnection, window: u32, property: &str) -> Option<Vec<u32>> {
    let property = connection
        .intern_atom(true, property.as_bytes())
        .ok()?
        .reply()
        .ok()?
        .atom;
    if property == 0 {
        return None;
    }
    let answer = connection
        .get_property(false, window, property, AtomEnum::ANY, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    Some(answer.value32()?.collect())
}

/// The areas the window manager leaves for windows on the desktop shown now.
fn work_areas() -> Option<Vec<Bounds<Pixels>>> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let desktop = numbers(&connection, root, "_NET_CURRENT_DESKTOP")
        .and_then(|desktop| desktop.first().copied())
        .unwrap_or(0);
    let read = |values: &[u32]| {
        let [x, y, width, height] = values else {
            return None;
        };
        Some(Bounds::new(
            point(px(*x as i32 as f32), px(*y as i32 as f32)),
            size(px(*width as f32), px(*height as f32)),
        ))
    };
    if let Some(each) = numbers(&connection, root, &format!("_GTK_WORKAREAS_D{desktop}"))
        && !each.is_empty()
    {
        return Some(each.chunks(4).filter_map(read).collect());
    }
    let around_all = numbers(&connection, root, "_NET_WORKAREA")?;
    let shown = around_all
        .chunks(4)
        .nth(desktop as usize)
        .or_else(|| around_all.chunks(4).next())
        .and_then(read)?;
    Some(vec![shown])
}

/// The window's frame on the X screen.
pub(crate) fn window_frame(native: u32) -> Option<Bounds<Pixels>> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let size_of = connection.get_geometry(native).ok()?;
    let place_of = connection.translate_coordinates(native, root, 0, 0).ok()?;
    let (geometry, at) = (size_of.reply().ok()?, place_of.reply().ok()?);
    Some(Bounds::new(
        point(px(at.dst_x.into()), px(at.dst_y.into())),
        size(px(geometry.width.into()), px(geometry.height.into())),
    ))
}

/// The window the window manager says is active.
fn active_window() -> Option<u32> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    numbers(&connection, root, "_NET_ACTIVE_WINDOW")?
        .first()
        .copied()
}

/// Whether the X server shows the window.
pub(crate) fn window_shows(native: u32) -> bool {
    let attributes = || {
        let (connection, _) = x11rb::connect(None).ok()?;
        let asked = connection.get_window_attributes(native).ok()?;
        asked.reply().ok()
    };
    attributes().is_some_and(|window| window.map_state == MapState::VIEWABLE)
}

/// What a window that grows shows until it is drawn at its new size: what it showed, and `color`
/// (0xRRGGBB) around that. `None` once it is drawn.
///
/// CDXC:PlatformSupport 2026-12-27 WHY:
/// An X11 window that grows is empty until its next frame, and Xwayland shows that black: a Live page filling the screen flashed black for up to half a second in a development build. The web view's windows inside flash on their own, so they take the color too; one that only takes input refuses it, which changes nothing. The color can't stay: when the web view hides behind its picture (a tooltip over the page), X11 paints it over the page at once, and the page was blank until the picture was drawn.
pub(crate) fn fill_while_growing(native: u32, color: Option<u32>) {
    let Ok((connection, _)) = x11rb::connect(None) else {
        return;
    };
    let fill = match color {
        Some(color) => ChangeWindowAttributesAux::new()
            .background_pixel(0xff00_0000 | color)
            .bit_gravity(Gravity::NORTH_WEST),
        None => ChangeWindowAttributesAux::new().background_pixmap(x11rb::NONE),
    };
    let mut windows = vec![native];
    while let Some(window) = windows.pop() {
        if let Ok(request) = connection.change_window_attributes(window, &fill) {
            request.ignore_error();
        }
        let inside = connection
            .query_tree(window)
            .ok()
            .and_then(|request| request.reply().ok());
        windows.extend(inside.into_iter().flat_map(|tree| tree.children));
    }
    let _ = connection.sync();
}

/// Whether the window is minimised: by the window manager, or to Omarchy's dock, which keeps it on
/// a hidden workspace.
pub(crate) fn window_put_away(window: u64, native: u32) -> bool {
    if let Some(address) = super::minimize_places::address_of(window) {
        return ask_hyprland("j/clients").is_some_and(|clients| {
            clients.as_array().is_some_and(|clients| {
                clients.iter().any(|client| {
                    client["address"] == address.as_str()
                        && client["workspace"]["name"] == "special:minimized"
                })
            })
        });
    }
    let minimised = || {
        let (connection, _) = x11rb::connect(None).ok()?;
        let hidden = connection
            .intern_atom(true, b"_NET_WM_STATE_HIDDEN")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let state = numbers(&connection, native, "_NET_WM_STATE")?;
        Some(hidden != 0 && state.contains(&hidden))
    };
    minimised().unwrap_or(false)
}
