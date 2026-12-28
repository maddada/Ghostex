use crate::rows::{row, section, Page};
use crate::{swipe_keys, Platform};

/// Settings > Flow, in the Interface group: turning Ghostex Flow on and every
/// setting that only counts in it. It is there wherever Flow can be turned on, also while it is off.
///
/// CDXC:Islands 2026-12-26 DECISION:
/// User: "in flow mode we don't show the back and forward buttons / let's add setting toggle to show them / i want a new settings page in settings under interface called flow and we add this toggle there under power user flags". Flow's own settings live here: its switch and the keys held to move around it (they were on Hotkeys). A setting that also counts in Classic stays where it is. The switch is on Settings > Extensions as well, the same setting: that page can turn Flow on for another computer, this one only here.
/// SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/flow.rs (the page), apps/desktop/src/app/islands/back_forward.rs (the buttons).
pub(crate) fn page(platform: Platform) -> Page {
    Page {
        id: super::FLOW_PAGE,
        title: "Flow",
        sections: vec![
            section(
                "flow",
                "Flow",
                vec![
                    row("islandsEnabled", "Ghostex Flow", "Your chats, terminals and web pages sit side by side, and you swipe through them. Every project in the sidebar has a strip of its own. Turn it off for Classic, the window with one chat and its tabs."),
                    // CDXC:Islands 2026-12-28 DECISION in apps/desktop/src/app/islands/close_window.rs: on by default. Where Ghostex draws the X itself (availability.rs).
                    row(super::FLOW_ASK_BEFORE_WINDOW_CLOSE, "Ask before closing the window", "When panes are open and you press the X in the window's corner, Ghostex asks if you mean the window or only the pane. Alt+F4 and the taskbar close the window at once."),
                    row(super::FLOW_BACK_FORWARD, "Back and forward buttons", "Show Back and Forward in Flow, as in Classic. They go to the pane you were in before, in any project. They are at the top of the sidebar, or of the pane you are in while the sidebar is closed."),
                ],
            ),
            swipe_keys::flow_group(platform),
        ],
    }
}
