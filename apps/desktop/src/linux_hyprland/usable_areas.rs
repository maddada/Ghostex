//! The part of each monitor windows can fill, without the panels, in the X server's pixels, and
//! whether a window is minimised. Read over sockets, so never from the main thread.

use gpui::{Bounds, Pixels, point, px, size};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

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
