//! The name of each window that is not a main window, as the taskbar, Alt+Tab, the Dock's menu and
//! Mission Control list it.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{App, Window, WindowId};

struct NamedWindow {
    name: String,
    /// The first name still waits for the window manager (`first_name_wait`).
    waiting: bool,
}

thread_local! {
    static NAMED: RefCell<HashMap<WindowId, NamedWindow>> = RefCell::new(HashMap::new());
}

/// Names `window`, which may be done on every draw: it costs a comparison while the name is the
/// same.
///
/// CDXC:AppWindows 2026-12-28 DECISION:
/// User, of the macOS taskbar app that lists every window by its title: "when I launch a live page it's not showing up with a different name in my taskbar ... I would like the live page to actually mention, like, has the title of the live page showing there. And maybe the same thing if I pop out a window or pop out one of our panes ... it shows me the name of the selected tab in that popped-out pane". Every separate window carries what it shows as its real title on every system, without "Ghostex" in front and never cut: a Live page its title, a popped-out window its selected tab, a dialog its name, a picture its file. Menus, tooltips, toasts and other floating helpers get none. Broadcast mode masks it (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs). The main window's name is `retitle_workspace_windows` in app/workspace_windows/registry.rs.
pub(crate) fn name_window(window: &mut Window, name: &str, cx: &mut App) {
    // One browser tab holds every window of the web build, and it keeps the app's name.
    if cfg!(ghostex_web) {
        return;
    }
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return;
    }
    let name = crate::app::screenshot_mode::masked_string(name);
    let id = window.window_handle().window_id();
    let wait = NAMED.with_borrow_mut(|named| match named.get_mut(&id) {
        Some(known) if known.name == name => None,
        Some(known) => {
            known.name = name;
            // The wait going on sets the newest name.
            (!known.waiting).then_some(None)
        }
        None => {
            let open = cx.windows();
            named.retain(|id, _| open.iter().any(|window| window.window_id() == *id));
            let wait = first_name_wait();
            named.insert(
                id,
                NamedWindow {
                    name,
                    waiting: wait.is_some(),
                },
            );
            Some(wait)
        }
    });
    match wait {
        None => {}
        // On the next turn rather than inside the draw.
        Some(None) => window.defer(cx, move |window, _| apply(id, window)),
        Some(Some(wait)) => {
            let handle = window.window_handle();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(wait).await;
                let _ = handle.update(cx, |_, window, _| apply(id, window));
            })
            .detach();
        }
    }
}

fn apply(id: WindowId, window: &mut Window) {
    let name = NAMED.with_borrow_mut(|named| {
        named.get_mut(&id).map(|known| {
            known.waiting = false;
            known.name.clone()
        })
    });
    if let Some(name) = name {
        window.set_window_title(&name);
    }
}

/// How long a new window keeps the title it opened with.
///
/// CDXC:AppWindows 2026-12-28 WHY:
/// Ghostex's Hyprland rules (linux_hyprland.rs) tell its main windows, dialogs and menus apart by the title a window first shows up with. A page or tab called "Beads …" would be tiled as a main window, and a picture or a Live page would lose its rule against the open animation, so there the name follows once Hyprland has the window.
fn first_name_wait() -> Option<std::time::Duration> {
    #[cfg(all(target_os = "linux", not(ghostex_web)))]
    if crate::linux_hyprland::running_on_hyprland() {
        return Some(std::time::Duration::from_millis(600));
    }
    None
}

/// The last part of a path, `/` or `\`.
pub(crate) fn file_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}
