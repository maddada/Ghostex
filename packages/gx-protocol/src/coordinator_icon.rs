//! The one icon that means "coordinator", for every Ghostex app and page.
//!
//! CDXC:Coordinators 2026-12-26 DECISION:
//! User, of the Control panel pill's filled crown beside the sidebar's outline one: "this icon for the control panel is wrong doesn't match the one in the sidebar basically we need 1 icon for coordinator everywhere". The sidebar's three-point outline crown (picked on 2026-11-12, native_sidebar/threads.rs `coordinator_icon`) is that icon. Everything that marks a coordinator takes it from here, never from a path of its own. The filled crown (`titlebar/crown-filled.svg`) is left to Ask Ghostex AI and to the lead of a GBots department, which are not coordinators.
//! SEE-ALSO: `COORDINATOR_CROWN_PATHS` in apps/mobile/app/src/components/sessions/icons.tsx (the phone's copy of the drawing), `CROWN_ICON` in server/src/visual_pages/kit/mentions.js (the Live pages').

/// Its icon name, as menus, cards and tips name an icon.
pub const COORDINATOR_ICON: &str = "coordinator-crown-points";

/// Its drawing among the desktop's assets (apps/desktop/assets).
pub const COORDINATOR_ICON_PATH: &str = "titlebar/coordinator-crown-points.svg";
