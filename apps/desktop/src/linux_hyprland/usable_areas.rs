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

/// How Hyprland places the X11 windows it counts on one monitor.
struct Counted {
    /// The monitor's corner as the X server places it, and as Hyprland does.
    x11: (f64, f64),
    desktop: (f64, f64),
    /// The monitor's size in Hyprland's units.
    size: (f64, f64),
    /// The X server's pixels in one of those.
    pixels: f64,
}

/// A place and size on Hyprland's desktop.
type Shown = [f64; 4];

impl Counted {
    /// `known` is one of Hyprland's `j/monitors`, `x11` are the same monitors as the X server's.
    fn on(known: &serde_json::Value, x11: &[Monitor]) -> Option<Self> {
        let x11 = x11.iter().find(|x11| known["name"] == x11.name.as_str())?;
        let (mut width, mut height) = (known["width"].as_f64()?, known["height"].as_f64()?);
        if known["transform"].as_i64().unwrap_or_default() % 2 == 1 {
            std::mem::swap(&mut width, &mut height);
        }
        let scale = known["scale"].as_f64()?.max(0.1);
        Some(Self {
            x11: (x11.x.into(), x11.y.into()),
            desktop: (known["x"].as_f64()?, known["y"].as_f64()?),
            size: (width / scale, height / scale),
            pixels: f64::from(x11.width) * scale / width.max(1.0),
        })
    }

    /// Where a window that has `frame` in the X server's pixels is on the desktop.
    fn shows(&self, frame: Bounds<Pixels>) -> Shown {
        let units = |side: Pixels| f64::from(f32::from(side)) / self.pixels;
        [
            units(frame.origin.x) - self.x11.0 / self.pixels + self.desktop.0,
            units(frame.origin.y) - self.x11.1 / self.pixels + self.desktop.1,
            units(frame.size.width),
            units(frame.size.height),
        ]
    }

    /// Whether enough of the top of a window that is there lies on this monitor to drag it.
    fn holds([x, y, width, _]: Shown, monitor: &Self) -> bool {
        let (left, top) = monitor.desktop;
        let across = (x + width).min(left + monitor.size.0) - x.max(left);
        across >= width.min(160.0) && y >= top - 1.0 && y + 40.0 <= top + monitor.size.1
    }
}

/// What a window needs that has `frame` on the monitor `to` and that Hyprland counts on `from`.
#[derive(Debug, PartialEq)]
enum Needs {
    Nothing,
    /// To be counted on `to`.
    Move,
    /// To be counted on `to`, which changes its size: a pixel is worth something else there.
    MoveAndSize {
        lost: bool,
    },
}

fn needs(
    frame: Bounds<Pixels>,
    to: &serde_json::Value,
    from: &serde_json::Value,
    known: &[serde_json::Value],
    x11: &[Monitor],
) -> Option<Needs> {
    let on = |known| Counted::on(known, x11);
    let (there, here) = (on(to)?, on(from)?);
    let (wanted, shown) = (there.shows(frame), here.shows(frame));
    if wanted.iter().zip(shown).all(|(a, b)| (a - b).abs() <= 2.0) {
        return Some(Needs::Nothing);
    }
    if (there.pixels - here.pixels).abs() < 0.01 {
        return Some(Needs::Move);
    }
    let lost = !known
        .iter()
        .filter_map(on)
        .any(|on| Counted::holds(shown, &on));
    Some(Needs::MoveAndSize { lost })
}

/// Gives the window `native`, the active one, to the monitor `frame` is on and that frame with it,
/// where Hyprland counts it on another one and that shows.
///
/// CDXC:PlatformSupport 2026-12-27 WHY:
/// Hyprland divides the size an X11 window asks for by the scale of the monitor it counts the window on, and a window that moves itself to another monitor stays counted on the first one (0.57.2). So a window told to fill a monitor with a scale of 1.5 came out half as large again as the monitor, its right edge out of sight. Only Hyprland's own move to a workspace of that monitor changes the count.
///
/// CDXC:PlatformSupport 2026-12-29 WHY:
/// GitHub issue #3243: Hyprland lays the monitors out in one row for X11 windows, in the order they appeared, wherever they really stand. A Live page left on the upper of two monitors opened from a main window on the lower one, which Hyprland counts it on, so the page's place was read with the lower monitor's shift: 5120 to the left of both. It showed for a moment and was gone, at every open. So the count matters between monitors of one scale too, wherever their places differ.
pub(crate) fn take_active_window_to(native: u32, frame: Bounds<Pixels>) {
    give_active_window(native, frame, |_| Some(frame));
}

/// The same for a window that is where the reader left it. Returns false while that can't be told
/// yet: the window is not the active one.
///
/// A window on a monitor of another scale stays as it is while it can be seen: its place and size
/// were kept in points, which are worth something else on each monitor, so giving it to the other
/// one made a page larger at every open. One that can't be seen goes to `over_main`.
pub(crate) fn keep_active_window_at(
    native: u32,
    frame: Bounds<Pixels>,
    over_main: Option<Bounds<Pixels>>,
) -> bool {
    give_active_window(native, frame, |needs| match needs {
        Needs::MoveAndSize { lost: false } => None,
        Needs::MoveAndSize { lost: true } => over_main.or(Some(frame)),
        _ => Some(frame),
    })
}

/// `takes` says which frame the window gets for what it needs, `None` to leave it alone. Returns
/// whether the window was the active one.
fn give_active_window(
    native: u32,
    frame: Bounds<Pixels>,
    takes: impl Fn(&Needs) -> Option<Bounds<Pixels>>,
) -> bool {
    let settled = || {
        let shown = |whole: Bounds<Pixels>| {
            let shown = whole.intersect(&frame).size;
            f32::from(shown.width).max(0.0) * f32::from(shown.height).max(0.0)
        };
        let x11 = monitors();
        let to = x11
            .iter()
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
        let needs = needs(frame, to, from, known, &x11)?;
        let Some(gets) = takes(&needs).filter(|_| needs != Needs::Nothing) else {
            return Some(());
        };
        if gets == frame {
            let address = window["address"].as_str()?;
            // Shown on the monitor's workspace but not counted there, it has to leave it first.
            if window["workspace"]["id"] == to["activeWorkspace"]["id"] {
                move_to_workspace(address, from["activeWorkspace"]["id"].as_i64()?);
            }
            move_to_workspace(address, to["activeWorkspace"]["id"].as_i64()?);
        }
        // At once from here: until it has the frame, the window is off the monitor's edge.
        crate::app::ghostex_capture::platform::set_window_frame(native as usize, gets, 1.0);
        Some(())
    };
    settled().is_some()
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn monitor(name: &str, x: i32) -> Monitor {
        Monitor {
            name: name.to_string(),
            x,
            y: 0,
            width: 5120,
            height: 2160,
        }
    }

    fn known(name: &str, x: i32, y: i32, scale: f64) -> Value {
        json!({ "name": name, "x": x, "y": y, "width": 5120, "height": 2160, "scale": scale })
    }

    fn page(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    fn needs_from(known: &[Value; 2], x11: &[Monitor; 2], page: Bounds<Pixels>) -> Needs {
        needs(page, &known[0], &known[1], known, x11).unwrap()
    }

    /// GitHub issue #3243: two monitors one above the other, which X11 windows see in a row. The
    /// main window is on the lower one.
    #[test]
    fn a_page_left_on_the_upper_monitor_is_given_to_it() {
        let x11 = [monitor("A", 0), monitor("B", 5120)];
        let both = [known("A", 0, 0, 1.0), known("B", 0, 2160, 1.0)];
        let left = page(136.0, 131.0, 2054.0, 1967.0);
        // Where the report found it.
        assert_eq!(
            Counted::on(&both[1], &x11).unwrap().shows(left),
            [-4984.0, 2291.0, 2054.0, 1967.0]
        );
        assert_eq!(needs_from(&both, &x11, left), Needs::Move);
    }

    #[test]
    fn monitors_x11_places_as_hyprland_does_need_no_move() {
        let x11 = [monitor("A", 0), monitor("B", 5120)];
        let left = page(136.0, 131.0, 2054.0, 1967.0);
        let both = [known("A", 0, 0, 1.0), known("B", 5120, 0, 1.0)];
        assert_eq!(needs_from(&both, &x11, left), Needs::Nothing);
        // Hyprland's units are twice as large here as X11's pixels, on both.
        let both = [known("A", 0, 0, 2.0), known("B", 2560, 0, 2.0)];
        assert_eq!(needs_from(&both, &x11, left), Needs::Nothing);
    }

    #[test]
    fn a_page_on_a_monitor_of_another_scale_is_lost_only_when_no_monitor_shows_it() {
        // Side by side, the main window on the scaled one: seen, if not quite where it was.
        let x11 = [monitor("A", 5120), monitor("B", 0)];
        let both = [known("A", 3200, 0, 1.0), known("B", 0, 0, 1.6)];
        let seen = page(8667.0, 278.0, 2240.0, 1440.0);
        assert_eq!(
            needs_from(&both, &x11, seen),
            Needs::MoveAndSize { lost: false }
        );
        // The scaled one above the main window's.
        let x11 = [monitor("A", 0), monitor("B", 5120)];
        let both = [known("A", 0, 0, 1.6), known("B", 0, 1350, 1.0)];
        let lost = page(2056.0, 147.0, 1400.0, 900.0);
        assert_eq!(
            needs_from(&both, &x11, lost),
            Needs::MoveAndSize { lost: true }
        );
    }
}
