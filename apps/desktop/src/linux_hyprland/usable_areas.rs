//! The part of each monitor windows can fill, without the panels, in the X server's pixels, whether
//! a window is minimised, and showing one where the app put it (`see_window_at`). Read over sockets, so never from the main thread.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use gpui::{Bounds, Pixels, Point, point, px, size};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, GetPropertyReply,
    GetWindowAttributesReply, Gravity, MapState,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::app::ghostex_capture::grab_wayland::{Monitor, monitors};
use crate::app::ghostex_capture::platform::place_x11_window;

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
#[derive(PartialEq)]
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

    /// Where Hyprland opens a window on this monitor that asks for `frame` on the monitor `to`: at
    /// the same spot of this one.
    fn opens(&self, frame: Bounds<Pixels>, to: &Self) -> Shown {
        let [x, y, _, _] = to.shows(frame);
        let [_, _, width, height] = self.shows(frame);
        [
            x - to.desktop.0 + self.desktop.0,
            y - to.desktop.1 + self.desktop.1,
            width,
            height,
        ]
    }
}

/// Whether Hyprland opened a window at `shown` that asked for `asked`: there, or as far inside the
/// monitor `on` as it takes to fit beside the panels.
fn opened_at(asked: Shown, shown: Shown, on: &Counted) -> bool {
    /// The most a panel and the gap beside it take of an edge.
    const EDGE: f64 = 120.0;
    let inside = |asked: f64, shown: f64, length: f64, start: f64, end: f64| {
        (asked - shown).abs() <= 2.0
            || (shown < asked && asked + length > end - EDGE)
            || (shown > asked && asked < start + EDGE)
    };
    let ([x, y, width, height], (left, top)) = (asked, on.desktop);
    alike([0.0, 0.0, width, height], [0.0, 0.0, shown[2], shown[3]])
        && inside(x, shown[0], width, left, left + on.size.0)
        && inside(y, shown[1], height, top, top + on.size.1)
}

/// The same place and size, but for rounding.
fn alike(one: Shown, other: Shown) -> bool {
    one.iter().zip(other).all(|(a, b)| (a - b).abs() <= 2.0)
}

/// The monitor that holds most of `frame`; none holds one that is off all of them.
fn holding(monitors: &[Monitor], frame: Bounds<Pixels>) -> Option<&Monitor> {
    monitors
        .iter()
        .filter(|monitor| held(monitor, frame) > 0.0)
        .max_by(|a, b| held(a, frame).total_cmp(&held(b, frame)))
}

/// Where Hyprland shows one of its `j/clients`.
fn shown_client(client: &serde_json::Value) -> Option<Shown> {
    let [at, size] = [&client["at"], &client["size"]];
    Some([
        at[0].as_f64()?,
        at[1].as_f64()?,
        size[0].as_f64()?,
        size[1].as_f64()?,
    ])
}

/// How much of `frame` a monitor holds.
fn held(monitor: &Monitor, frame: Bounds<Pixels>) -> f32 {
    let held = bounds(monitor).intersect(&frame).size;
    f32::from(held.width).max(0.0) * f32::from(held.height).max(0.0)
}

/// The windows waiting for `show_window_at`, for the thread that sees to them.
static WAITING: OnceLock<Sender<(u32, Bounds<Pixels>)>> = OnceLock::new();
/// How long Hyprland may take to list a window that opens or was just moved.
const LISTED_WITHIN: Duration = Duration::from_millis(1200);
const LOOKS_EVERY: Duration = Duration::from_millis(60);
/// How long Hyprland may take to show a window where the X server was told to place it.
const HEARD_WITHIN: Duration = Duration::from_millis(100);

/// Sees to it that Hyprland shows the window `native` at `frame` (in the X server's pixels), which
/// the app has just given it (`show_window_at`). Of several frames in a row only the last counts,
/// so a drag may ask for each step. Does nothing anywhere else.
pub(crate) fn see_window_at(native: u32, frame: Bounds<Pixels>) {
    if !super::running_on_hyprland() {
        return;
    }
    let waiting = WAITING.get_or_init(|| {
        let (sender, asked) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("hyprland-window-places".into())
            .spawn(move || see_to_windows(&asked));
        sender
    });
    let _ = waiting.send((native, frame));
}

fn see_to_windows(asked: &Receiver<(u32, Bounds<Pixels>)>) {
    let mut open: HashMap<u32, (Bounds<Pixels>, Instant)> = HashMap::new();
    loop {
        let first = if open.is_empty() {
            asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            asked.recv_timeout(LOOKS_EVERY)
        };
        match first {
            Ok((native, frame)) => {
                open.insert(native, (frame, Instant::now()));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        for (native, frame) in asked.try_iter() {
            open.insert(native, (frame, Instant::now()));
        }
        open.retain(|native, (frame, since)| {
            !show_window_at(*native, *frame, since.elapsed() > HEARD_WITHIN)
                && since.elapsed() < LISTED_WITHIN
        });
    }
}

/// Gives the window `native` to the monitor that holds most of `frame`, and that frame with it,
/// where Hyprland counts it on another one and that shows. A frame off every monitor stays there:
/// a capture puts Ghostex's own windows aside that way. Returns false while Hyprland doesn't list
/// the window as the X server has it.
///
/// CDXC:PlatformSupport 2026-12-27 WHY:
/// Hyprland divides the size an X11 window asks for by the scale of the monitor it counts the window on, and a window that moves itself to another monitor stays counted on the first one (0.57.2). So a window told to fill a monitor with a scale of 1.5 came out half as large again as the monitor, its right edge out of sight. Only Hyprland's own move to a workspace of that monitor changes the count.
///
/// CDXC:PlatformSupport 2026-12-29 WHY:
/// GitHub issue #3243: Hyprland lays the monitors out in one row for X11 windows, in the order they appeared, wherever they really stand. A Live page left on the upper of two monitors opened from a main window on the lower one, which Hyprland counts it on, so the page's place was read with the lower monitor's shift: 5120 to the left of both. It showed for a moment and was gone, at every open. So the count matters between monitors of one scale too, wherever their places differ. The same went for a session's own window, Ghostex Capture's button and a main window that floats, so every window the app places goes this way (`platform::set_window_frame`).
///
/// Ghostex Capture's windows have no window manager, so Hyprland hears of their place only when it changes. One that asked for the other monitor opened on the monitor in use, with the right place for the X server all along: the picture of an area covered one monitor. `unheard` says that Hyprland had its time, and then the window is placed anew.
///
/// CDXC:GhostexCapture 2026-12-30 WHY:
/// Hyprland gives such a window another workspace by its place, but its layout keeps it on the one it opened on. That workspace goes with an unplugged monitor, and from then on Hyprland drops every place the window asks for: Capture's button stayed past the edge of the monitor that was left, about one time in four, or on a workspace that no monitor shows. Only a move to a workspace it isn't on gives it a home again, so it goes round by an empty one. The workspace of a monitor that goes away can also move to another one with the button on it, out of sight at the right place.
pub(crate) fn show_window_at(native: u32, frame: Bounds<Pixels>, unheard: bool) -> bool {
    let settled = || {
        let x11 = monitors();
        let Some(to) = holding(&x11, frame) else {
            return Some(());
        };
        let known = ask_hyprland("j/monitors")?;
        let known = known.as_array()?;
        let window = OwnWindow::find(native, known, &x11)?;
        let to = known
            .iter()
            .find(|known| known["name"] == to.name.as_str())?;
        let there = Counted::on(to, &x11)?.shows(frame);
        let here = window.client["workspace"]["id"] == to["activeWorkspace"]["id"];
        // The one with the keyboard keeps it, so it leaves its workspace only when that is hidden.
        let own = looked_after_by_nobody(native) && !(here && window.active);
        if window.client["floating"] != true
            || ((here || !own) && alike(there, shown_client(&window.client)?))
        {
            return Some(());
        }
        if !unheard && alike(there, Counted::on(&window.monitor, &x11)?.shows(frame)) {
            return None;
        }
        // Minimised to Omarchy's dock, it stays there.
        if window.client["workspace"]["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("special:"))
        {
            return Some(());
        }
        let address = window.client["address"].as_str()?;
        let counted = window.monitor["id"] == to["id"];
        if !counted || own {
            // Shown on the monitor's workspace but not at home there, it has to leave it first.
            if here && counted {
                move_to_workspace(address, "empty", false);
            } else if here {
                let from = window.monitor["activeWorkspace"]["id"].as_i64()?;
                move_to_workspace(address, &from.to_string(), window.active);
            }
            let to = to["activeWorkspace"]["id"].as_i64()?;
            move_to_workspace(address, &to.to_string(), window.active);
        }
        // At once from here: until it has the frame, the window is off the monitor's edge. Aside
        // first, by more than the 2 units Hyprland overlooks: at the same place it hears nothing.
        let aside = Bounds::new(frame.origin + point(px(16.0), px(0.0)), frame.size);
        place_x11_window(native as usize, aside, 1.0);
        place_x11_window(native as usize, frame, 1.0);
        Some(())
    };
    settled().is_some()
}

/// One of this app's windows as Hyprland lists it.
struct OwnWindow {
    client: serde_json::Value,
    monitor: serde_json::Value,
    /// It has the keyboard.
    active: bool,
}

impl OwnWindow {
    /// Hyprland names no X11 window, so it is the active one while the X server says so too, or
    /// else the only one with its title, or where the X server has it: that place isn't Hyprland's
    /// while the window opens.
    fn find(native: u32, known: &[serde_json::Value], x11: &[Monitor]) -> Option<Self> {
        let own =
            |window: &serde_json::Value| window["pid"].as_u64() == Some(std::process::id().into());
        let on = |client: &serde_json::Value| {
            known
                .iter()
                .find(|known| known["id"] == client["monitor"])
                .cloned()
        };
        let active = ask_hyprland("j/activewindow").filter(own);
        let title = title(native);
        // Asked after Hyprland was: once a window closes, the active one is the main window, and
        // when two windows open together X11 and Hyprland can name different ones.
        if active_window() == Some(native)
            && let Some(client) = active.as_ref()
            && active_matches_title(client, title.as_deref())
        {
            let monitor = on(client)?;
            return Some(Self {
                client: client.clone(),
                monitor,
                active: true,
            });
        }
        let clients = ask_hyprland("j/clients")?;
        let all: Vec<_> = clients.as_array()?.iter().filter(|it| own(it)).collect();
        let mut same: Vec<_> = all
            .iter()
            .copied()
            .filter(|client| title.is_some() && client["title"].as_str() == title.as_deref())
            .collect();
        if same.len() != 1 {
            let frame = window_frame(native)?;
            let there = |client: &serde_json::Value| {
                on(client)
                    .and_then(|monitor| Counted::on(&monitor, x11))
                    .zip(shown_client(client))
                    .is_some_and(|(counted, shown)| alike(counted.shows(frame), shown))
            };
            if same.is_empty() {
                same = all
                    .into_iter()
                    .filter(|client| fallback_matches_title(client, title.as_deref()))
                    .collect();
            }
            same.retain(|client| there(client));
        }
        let [client] = same[..] else {
            return None;
        };
        let client = client.clone();
        Some(Self {
            monitor: on(&client)?,
            active: active.is_some_and(|active| active["address"] == client["address"]),
            client,
        })
    }
}

/// Whether Hyprland's active client can be the X11 window with `title`: when X11 has a title,
/// Hyprland's active window must carry the same one, or two windows opening together get swapped.
fn active_matches_title(client: &serde_json::Value, title: Option<&str>) -> bool {
    title.is_none_or(|name| client["title"].as_str() == Some(name))
}

/// Whether `client` may be matched by geometry when Hyprland doesn't list a window under `title`
/// yet: an untitled client may still be that window, but one with another title is not.
fn fallback_matches_title(client: &serde_json::Value, title: Option<&str>) -> bool {
    title.is_none_or(|name| {
        client["title"]
            .as_str()
            .is_none_or(|known| known.is_empty() || known == name)
    })
}

/// The workspace in use, before a window opens on it (`return_opened_window`).
pub(crate) fn workspace_in_use() -> Option<i64> {
    ask_hyprland("j/activeworkspace")?["id"].as_i64()
}

/// How long a window of the app's own may take to open.
const OPENS_WITHIN: Duration = Duration::from_secs(10);

/// Shows a main window, a session's own window or one of Ghostex Capture's, which opened from the
/// workspace `in_use`, at `frame`, where it was last (in the X server's pixels).
///
/// CDXC:Workarea 2026-12-29 WHY:
/// Hyprland opens a window on the monitor in use and takes the place it asks for as one on that monitor, so a floating window left on the other monitor came back at the same spot of the wrong one, against the 2026-09-19 decision (app/helpers/os_cli/app_state_persistence.rs). A tiled one, and one that a rule of the reader's or Omarchy's floating workspaces put somewhere else, stay where they are.
pub(crate) fn return_opened_window(native: u32, frame: Bounds<Pixels>, in_use: i64) {
    let _ = std::thread::Builder::new()
        .name("hyprland-opened-window".into())
        .spawn(move || {
            let start = Instant::now();
            while start.elapsed() < OPENS_WITHIN {
                if window_shows(native)
                    && let Some(moved) = opened_on_another_monitor(native, frame, in_use)
                {
                    if moved {
                        show_window_at(native, frame, true);
                    }
                    return;
                }
                std::thread::sleep(LOOKS_EVERY);
            }
        });
}

/// Whether Hyprland opened the window where it asked to be but for the monitor. `None` while
/// Hyprland doesn't list it yet.
fn opened_on_another_monitor(native: u32, frame: Bounds<Pixels>, in_use: i64) -> Option<bool> {
    let x11 = monitors();
    let known = ask_hyprland("j/monitors")?;
    let known = known.as_array()?;
    let window = OwnWindow::find(native, known, &x11)?;
    let Some(to) = holding(&x11, frame)
        .and_then(|to| known.iter().find(|known| known["name"] == to.name.as_str()))
    else {
        return Some(false);
    };
    if to["id"] == window.monitor["id"] || window.client["floating"] != true {
        return Some(false);
    }
    let (from, to) = (Counted::on(&window.monitor, &x11)?, Counted::on(to, &x11)?);
    let shown = shown_client(&window.client)?;
    // It took the place in the X server for one on that monitor: past its edge, where another
    // monitor and the workspace there may be.
    if alike(from.shows(frame), shown) {
        return Some(true);
    }
    let here = window.client["workspace"]["id"].as_i64() == Some(in_use);
    Some(here && opened_at(from.opens(frame, &to), shown, &from))
}

/// The monitors by name as last read, for the main thread, which waits for no answer about them.
static KNOWN: Mutex<Vec<(String, Counted)>> = Mutex::new(Vec::new());
static WATCHERS: Mutex<Vec<UnboundedSender<()>>> = Mutex::new(Vec::new());

/// A message each time a monitor came, went or moved, for the X server too.
pub(crate) fn watch_monitors() -> UnboundedReceiver<()> {
    let (sender, receiver) = futures::channel::mpsc::unbounded();
    let mut watchers = WATCHERS.lock().unwrap_or_else(|poison| poison.into_inner());
    watchers.push(sender);
    receiver
}

/// Reads the monitors for `known_screen`, `screen_of` and `pointer`: at the start and whenever Hyprland
/// says they changed. Read again a little later: the X server learns of a new monitor after that.
pub(crate) fn read_monitors_now_and_later() {
    let _ = std::thread::Builder::new()
        .name("hyprland-monitors".into())
        .spawn(|| {
            for wait in [0, 300, 1500] {
                std::thread::sleep(Duration::from_millis(wait));
                read_monitors();
            }
        });
}

pub(crate) fn read_monitors() {
    let x11 = monitors();
    let Some(known) = ask_hyprland("j/monitors") else {
        return;
    };
    let read: Vec<_> = known
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|known| {
            Some((
                known["name"].as_str()?.to_string(),
                Counted::on(known, &x11)?,
            ))
        })
        .collect();
    let mut known = KNOWN.lock().unwrap_or_else(|poison| poison.into_inner());
    if *known == read {
        return;
    }
    *known = read;
    drop(known);
    let mut watchers = WATCHERS.lock().unwrap_or_else(|poison| poison.into_inner());
    watchers.retain(|watcher| watcher.unbounded_send(()).is_ok());
}

/// The monitor `name`: the X server's pixels in one of Hyprland's units there, which is the scale
/// the app takes, and its corner in those pixels.
pub(crate) fn known_screen(name: &str) -> Option<(f32, Point<Pixels>)> {
    let known = KNOWN.lock().unwrap_or_else(|poison| poison.into_inner());
    let (_, on) = known.iter().find(|(known, _)| known == name)?;
    let corner = point(px(on.x11.0 as f32), px(on.x11.1 as f32));
    Some((on.pixels as f32, corner))
}

/// The name of the monitor that holds most of `frame` (in the X server's pixels).
pub(crate) fn screen_of(frame: Bounds<Pixels>) -> Option<String> {
    Some(holding(&monitors(), frame)?.name.clone())
}

/// The name of the monitor in use.
pub(crate) fn screen_in_use() -> Option<String> {
    let monitors = ask_hyprland("j/monitors")?;
    let used = monitors
        .as_array()?
        .iter()
        .find(|it| it["focused"] == true)?;
    Some(used["name"].as_str()?.to_string())
}

/// Where the mouse is, in the X server's pixels.
///
/// CDXC:GhostexCapture 2026-12-29 WHY:
/// The X server hears of the mouse only while it is over an X11 window, and in the shift of the monitor that window is counted on, so Ghostex Capture's button could not be dragged onto another monitor: it stopped at the edge and was gone.
pub(crate) fn pointer() -> Option<(f32, f32)> {
    let at = ask_hyprland("j/cursorpos")?;
    let (x, y) = (at["x"].as_f64()?, at["y"].as_f64()?);
    let known = KNOWN.lock().unwrap_or_else(|poison| poison.into_inner());
    let (_, on) = known.iter().find(|(_, on)| {
        let (left, top) = on.desktop;
        (left..left + on.size.0).contains(&x) && (top..top + on.size.1).contains(&y)
    })?;
    Some((
        (on.x11.0 + (x - on.desktop.0) * on.pixels) as f32,
        (on.x11.1 + (y - on.desktop.1) * on.pixels) as f32,
    ))
}

/// Puts the window `native` over Ghostex's others.
///
/// CDXC:SessionChat 2027-01-02 WHY:
/// Hyprland takes no stacking request from an X11 window, and a click brings the clicked one to the front, so the Chat Resources list stayed over the page that one of its rows opened.
pub(crate) fn raise_own_window(native: u32) {
    let raise = move || {
        let hyprland = crate::linux_x11_scale::HyprlandSocket::find()?;
        // A page that just took the window's place names it in the next moment.
        for _ in 0..10 {
            let title = title(native)?;
            let clients: serde_json::Value =
                serde_json::from_str(hyprland.request("j/clients")?.trim()).ok()?;
            let mut named = clients.as_array()?.iter().filter(|client| {
                client["pid"].as_u64() == Some(std::process::id().into())
                    && client["mapped"] == true
                    && client["title"].as_str() == Some(title.as_str())
            });
            if let (Some(client), None) = (named.next(), named.next()) {
                let window = format!("address:{}", client["address"].as_str()?);
                let lua = format!(
                    r#"eval hl.dispatch(hl.dsp.window.alter_zorder({{ mode = "top", window = "{window}" }}))"#
                );
                if hyprland
                    .request(&lua)
                    .is_none_or(|answer| answer.trim() != "ok")
                {
                    hyprland.request(&format!("dispatch alterzorder top,{window}"))?;
                }
                return Some(());
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        None
    };
    let _ = std::thread::Builder::new()
        .name("hyprland-raise".into())
        .spawn(raise);
}

/// Moves the window there with the mouse left where it is (0.56 and later). `follow`: it is the
/// active one and stays it.
///
/// CDXC:PlatformSupport 2026-12-28 WHY:
/// Hyprland takes the mouse along to the window it moves. Putting the mouse back afterwards gave the keyboard to the window under it: a Live page that opened on the other screen lost it to the main window, and Escape and typing missed the page. So the mouse must not move at all, which only `cursor.no_warps` does. It is set and put back within one request, which Hyprland runs in one go.
fn move_to_workspace(address: &str, workspace: &str, follow: bool) {
    let Some(directory) = super::instance_directory() else {
        return;
    };
    let lua = format!(
        r#"eval local kept = hl.get_config("cursor.no_warps"); hl.config({{ cursor = {{ no_warps = true }} }}); local moved, problem = pcall(function() hl.dispatch(hl.dsp.window.move({{ workspace = "{workspace}", follow = {follow}, window = "address:{address}" }})) end); hl.config({{ cursor = {{ no_warps = kept }} }}); if not moved then error(problem) end"#
    );
    if !super::send_request(&directory, &lua).is_ok_and(|answer| answer.trim() == "ok") {
        let how = if follow { "" } else { "silent" };
        let _ = super::send_request(
            &directory,
            &format!("dispatch movetoworkspace{how} {workspace},address:{address}"),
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

/// The window's title as the X server has it.
fn title(native: u32) -> Option<String> {
    let (connection, _) = x11rb::connect(None).ok()?;
    let title = property(&connection, native, "_NET_WM_NAME")?.value;
    String::from_utf8(title).ok().filter(|it| !it.is_empty())
}

fn numbers(connection: &RustConnection, window: u32, name: &str) -> Option<Vec<u32>> {
    Some(property(connection, window, name)?.value32()?.collect())
}

fn property(connection: &RustConnection, window: u32, name: &str) -> Option<GetPropertyReply> {
    let property = connection
        .intern_atom(true, name.as_bytes())
        .ok()?
        .reply()
        .ok()?
        .atom;
    if property == 0 {
        return None;
    }
    connection
        .get_property(false, window, property, AtomEnum::ANY, 0, 1024)
        .ok()?
        .reply()
        .ok()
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
    attributes(native).is_some_and(|window| window.map_state == MapState::VIEWABLE)
}

/// Whether no window manager looks after the window, as Ghostex Capture's button.
fn looked_after_by_nobody(native: u32) -> bool {
    attributes(native).is_some_and(|window| window.override_redirect)
}

fn attributes(native: u32) -> Option<GetWindowAttributesReply> {
    let (connection, _) = x11rb::connect(None).ok()?;
    let asked = connection.get_window_attributes(native).ok()?;
    asked.reply().ok()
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

    fn shown_by(known: &Value, x11: &[Monitor; 2], page: Bounds<Pixels>) -> Shown {
        Counted::on(known, x11).unwrap().shows(page)
    }

    /// GitHub issue #3243: two monitors one above the other, which X11 windows see in a row. The
    /// main window is on the lower one.
    #[test]
    fn a_page_left_on_the_upper_monitor_shows_elsewhere_while_counted_on_the_lower() {
        let x11 = [monitor("A", 0), monitor("B", 5120)];
        let [upper, lower] = [known("A", 0, 0, 1.0), known("B", 0, 2160, 1.0)];
        let left = page(136.0, 131.0, 2054.0, 1967.0);
        // Where the report found it.
        assert_eq!(
            shown_by(&lower, &x11, left),
            [-4984.0, 2291.0, 2054.0, 1967.0]
        );
        assert_eq!(shown_by(&upper, &x11, left), [136.0, 131.0, 2054.0, 1967.0]);
        assert!(held(&x11[0], left) > 0.0 && held(&x11[1], left) == 0.0);
    }

    #[test]
    fn monitors_x11_places_as_hyprland_does_show_a_window_alike() {
        let x11 = [monitor("A", 0), monitor("B", 5120)];
        let left = page(136.0, 131.0, 2054.0, 1967.0);
        // One scale, then Hyprland's units twice as large as X11's pixels, on both.
        for (second, scale) in [(5120, 1.0), (2560, 2.0)] {
            let [one, other] = [known("A", 0, 0, scale), known("B", second, 0, scale)];
            assert!(alike(
                shown_by(&one, &x11, left),
                shown_by(&other, &x11, left)
            ));
        }
    }

    /// Found on Hyprland 0.57: 700x640 left at 130, 120 of the upper monitor.
    #[test]
    fn a_window_left_on_the_other_monitor_opens_at_the_same_spot_of_the_one_in_use() {
        let x11 = [monitor("A", 0), monitor("B", 5120)];
        let [upper, lower] = [known("A", 0, 0, 1.0), known("B", 0, 2160, 1.0)]
            .map(|known| Counted::on(&known, &x11));
        let (upper, lower) = (upper.unwrap(), lower.unwrap());
        assert_eq!(
            lower.opens(page(130.0, 120.0, 700.0, 640.0), &upper),
            [130.0, 2280.0, 700.0, 640.0]
        );
    }

    /// Found on Hyprland 0.57: 2100x1350 left at 130, 120 opened at 130, 1530 of a monitor that
    /// ends at 2880, where 1560 would be the same spot. A place a rule gave it is another one.
    #[test]
    fn hyprland_opens_a_window_inside_the_monitor() {
        let x11 = [monitor("A", 0), monitor("B", 3840)];
        let on = Counted::on(&known("B", 0, 1440, 1.0), &x11).unwrap();
        let on = Counted {
            size: (2560.0, 1440.0),
            ..on
        };
        let asked = [130.0, 1560.0, 2100.0, 1350.0];
        assert!(opened_at(asked, asked, &on));
        assert!(opened_at(asked, [130.0, 1530.0, 2100.0, 1350.0], &on));
        assert!(!opened_at(asked, [230.0, 1530.0, 2100.0, 1350.0], &on));
        assert!(!opened_at(asked, [130.0, 1530.0, 1400.0, 900.0], &on));
        let small = [600.0, 1800.0, 700.0, 640.0];
        assert!(!opened_at(small, [930.0, 1840.0, 700.0, 640.0], &on));
    }

    #[test]
    fn a_monitor_of_another_scale_shows_another_size() {
        let x11 = [monitor("A", 5120), monitor("B", 0)];
        let [plain, scaled] = [known("A", 3200, 0, 1.0), known("B", 0, 0, 1.6)];
        let left = page(5320.0, 160.0, 1600.0, 800.0);
        assert_eq!(shown_by(&plain, &x11, left), [3400.0, 160.0, 1600.0, 800.0]);
        assert!(!alike(
            shown_by(&plain, &x11, left),
            shown_by(&scaled, &x11, left)
        ));
    }

    #[test]
    fn active_window_fast_path_rejects_a_client_with_another_title() {
        let screen_1 = json!({ "title": "Ghostex Capture, screen 1" });
        let screen_2 = json!({ "title": "Ghostex Capture, screen 2" });
        let untitled = json!({ "title": "" });
        assert!(active_matches_title(
            &screen_2,
            Some("Ghostex Capture, screen 2")
        ));
        assert!(!active_matches_title(
            &screen_1,
            Some("Ghostex Capture, screen 2")
        ));
        assert!(!active_matches_title(
            &untitled,
            Some("Ghostex Capture, screen 2")
        ));
        assert!(active_matches_title(&screen_1, None));
        assert!(fallback_matches_title(
            &untitled,
            Some("Ghostex Capture, screen 2")
        ));
        assert!(!fallback_matches_title(
            &screen_1,
            Some("Ghostex Capture, screen 2")
        ));
    }
}
