//! Follows the desktop's display scale while Ghostex runs (Linux, Display scale Automatic).
//!
//! CDXC:PlatformSupport 2026-12-17 WHY:
//! Issue #1735 (GNOME 46 Wayland, a 100% laptop panel and a 200% primary 5K screen): the scale was read once at launch, so making the other screen primary, or moving to it, left the sidebar, chat, header and menus at the old size until a restart. X11 has no per-window scale event, so while Display scale is Automatic and the launch scale came from the desktop (not `GPUI_X11_SCALE_FACTOR`, not a plain X11 session where GPUI picks it), Ghostex watches what that scale is read from and re-reads it on a change: the root window's `RESOURCE_MANAGER` (`Xft.dpi`) and the XSettings manager's `_XSETTINGS_SETTINGS`, which GNOME, KDE, COSMIC and Xfce rewrite when a scale or the primary monitor changes (so no Mutter D-Bus listener is needed), and Hyprland's event socket, where a window moving to another monitor or a monitor change re-reads the scale of the monitor Ghostex's window is on. A new scale is applied live through `gpui_platform::set_x11_scale_factor`: windows keep their size in pixels and lay out again, and (since 2026-12-21, issue #2025) the pointer is loaded again when the desktop's cursor theme or size changed with the scale (`XCURSOR_SIZE`, `Xcursor.size`, `Xft.dpi`, read as at launch), so it matches what a launch at the new scale shows instead of keeping the launch size. Windowed web pages keep the scale Chromium started with (`--force-device-scale-factor` is fixed per process); windowless pages follow the window.
//! SEE-ALSO: linux_x11_scale.rs (`automatic_scale_now`, the launch picker), .dependencies/zed/crates/gpui_linux/src/linux/x11/client.rs (`set_x11_scale_factor`).

use std::io::{BufRead as _, BufReader};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use futures::StreamExt as _;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask};
use x11rb::rust_connection::RustConnection;

use crate::linux_x11_scale::{
    HyprlandSocket, ScaleSource, automatic_scale_now, detected_scale, fixed_display_scale,
    note_live_automatic_scale,
};

/// How long a burst of changes (a monitor hot-plug rewrites several properties) settles before
/// the scale is read again.
const SETTLE: Duration = Duration::from_millis(300);

/// Starts following the desktop's scale, when the launch scale was an automatic one.
pub(crate) fn start(cx: &mut gpui::App) {
    let Some(found) = detected_scale() else {
        return;
    };
    if found.fixed.is_some() || matches!(found.source, ScaleSource::Environment | ScaleSource::Gpui)
    {
        return;
    }
    let (connection, screen_index) = match x11rb::connect(None) {
        Ok(connection) => connection,
        Err(error) => {
            log::warn!("Display scale: could not watch the X server for scale changes: {error}");
            return;
        }
    };
    let connection = Arc::new(connection);
    let (trigger, triggers) = mpsc::channel::<()>();
    let (sender, mut receiver) = futures::channel::mpsc::unbounded::<f32>();

    let spawned = std::thread::Builder::new()
        .name("display-scale-x11".into())
        .spawn({
            let connection = connection.clone();
            let trigger = trigger.clone();
            move || watch_x_server(&connection, screen_index, trigger)
        })
        .and_then(|_| {
            std::thread::Builder::new()
                .name("display-scale-hyprland".into())
                .spawn(move || watch_hyprland(trigger))
        })
        .and_then(|_| {
            std::thread::Builder::new()
                .name("display-scale-read".into())
                .spawn(move || read_on_change(&connection, screen_index, triggers, sender))
        });
    if let Err(error) = spawned {
        log::warn!("Display scale: could not start watching for scale changes: {error}");
        return;
    }

    cx.spawn(async move |cx| {
        while let Some(scale) = receiver.next().await {
            let before = detected_scale().and_then(|detected| detected.automatic);
            note_live_automatic_scale(scale);
            cx.update(|cx| {
                if !gpui_platform::set_x11_scale_factor(scale) {
                    log::warn!("Display scale: no X11 client took the new scale {scale}");
                }
                // Capture's button and prompt box keep their frames in points of their own.
                if let Some(before) = before {
                    for app in crate::app::workspace_windows::workspace_window_apps() {
                        app.update(cx, |app, cx| app.zoom_ghostex_capture(scale / before, cx));
                    }
                }
            });
        }
    })
    .detach();
}

/// Re-reads the scale after each settled burst of changes and sends it on when it differs from the
/// last one read. The baseline is this reader's own first answer, so a launch scale chosen a little
/// differently (GPUI's own picker, Hyprland's focused monitor) never causes a change by itself.
fn read_on_change(
    connection: &RustConnection,
    screen_index: usize,
    triggers: mpsc::Receiver<()>,
    sender: futures::channel::mpsc::UnboundedSender<f32>,
) {
    let mut last = automatic_scale_now(connection, screen_index);
    while triggers.recv().is_ok() {
        // Let the burst settle, then take everything it queued.
        std::thread::sleep(SETTLE);
        while triggers.try_recv().is_ok() {}
        // A fixed Display scale chosen in Settings since launch applies at the next launch; until
        // then the app stays where it is rather than following the desktop.
        if fixed_display_scale().is_some() {
            continue;
        }
        let Some(scale) = automatic_scale_now(connection, screen_index) else {
            continue;
        };
        if last.is_some_and(|last| (last - scale).abs() < 0.001) {
            continue;
        }
        log::info!("Display scale: the desktop's scale changed to {scale}");
        last = Some(scale);
        if sender.unbounded_send(scale).is_err() {
            return;
        }
    }
}

/// Watches the root window (`RESOURCE_MANAGER`, a new XSettings manager announcing itself) and
/// the XSettings manager's window (`_XSETTINGS_SETTINGS`).
fn watch_x_server(connection: &RustConnection, screen_index: usize, trigger: mpsc::Sender<()>) {
    let Some(root) = connection
        .setup()
        .roots
        .get(screen_index)
        .map(|screen| screen.root)
    else {
        return;
    };
    let select = |window, mask: EventMask| {
        connection
            .change_window_attributes(window, &ChangeWindowAttributesAux::new().event_mask(mask))
            .ok()
            .and_then(|cookie| cookie.check().ok())
            .is_some()
    };
    if !select(
        root,
        EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY,
    ) {
        log::warn!("Display scale: could not watch the root window");
        return;
    }
    let selection = intern(connection, &format!("_XSETTINGS_S{screen_index}"));
    let manager = intern(connection, "MANAGER");
    let xsettings_settings = intern(connection, "_XSETTINGS_SETTINGS");
    let resource_manager = u32::from(x11rb::protocol::xproto::AtomEnum::RESOURCE_MANAGER);
    let mut owner = watch_xsettings_owner(connection, selection, &select);
    if connection.flush().is_err() {
        return;
    }
    loop {
        let event = match connection.wait_for_event() {
            Ok(event) => event,
            Err(error) => {
                log::warn!("Display scale: lost the X server connection: {error}");
                return;
            }
        };
        let changed = match event {
            // Window managers rewrite other root properties (the active window, the client
            // list) all the time; only these two carry a scale.
            Event::PropertyNotify(property) => {
                (property.window == root && property.atom == resource_manager)
                    || (Some(property.window) == owner && Some(property.atom) == xsettings_settings)
            }
            Event::ClientMessage(message) if manager.is_some_and(|atom| message.type_ == atom) => {
                owner = watch_xsettings_owner(connection, selection, &select);
                true
            }
            Event::DestroyNotify(destroyed) if Some(destroyed.window) == owner => {
                owner = watch_xsettings_owner(connection, selection, &select);
                true
            }
            _ => false,
        };
        if changed && trigger.send(()).is_err() {
            return;
        }
    }
}

/// Selects property and destroy events on the current XSettings manager's window, if one runs.
fn watch_xsettings_owner(
    connection: &RustConnection,
    selection: Option<u32>,
    select: &impl Fn(u32, EventMask) -> bool,
) -> Option<u32> {
    let owner = connection
        .get_selection_owner(selection?)
        .ok()?
        .reply()
        .ok()?
        .owner;
    (owner != x11rb::NONE
        && select(
            owner,
            EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY,
        ))
    .then_some(owner)
}

fn intern(connection: &RustConnection, name: &str) -> Option<u32> {
    connection
        .intern_atom(false, name.as_bytes())
        .ok()?
        .reply()
        .ok()
        .map(|reply| reply.atom)
}

/// Reads Hyprland's event socket and asks for a re-read on events that can move Ghostex to a
/// monitor with another scale or change a monitor's scale. Ends quietly where Hyprland doesn't run.
fn watch_hyprland(trigger: mpsc::Sender<()>) {
    let Some(path) = HyprlandSocket::find().and_then(|socket| socket.event_socket_path()) else {
        return;
    };
    let stream = match std::os::unix::net::UnixStream::connect(&path) {
        Ok(stream) => stream,
        Err(error) => {
            log::warn!("Display scale: could not open Hyprland's event socket: {error}");
            return;
        }
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else {
            return;
        };
        let event = line
            .split_once(">>")
            .map_or(line.as_str(), |(name, _)| name);
        // Title and plain focus events come often and never change a monitor or its scale
        // (`focusedmon` and `movewindow` carry those).
        if matches!(
            event,
            "windowtitle" | "windowtitlev2" | "activewindow" | "activewindowv2" | "urgent"
        ) {
            continue;
        }
        if trigger.send(()).is_err() {
            return;
        }
    }
}
