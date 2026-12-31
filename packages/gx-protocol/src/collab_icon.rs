//! The one icon that means Ghostex Collab (sharing a chat live), for every Ghostex app and page.
//!
//! CDXC:Collab 2026-12-31 DECISION:
//! User: "The icon for collab and for the workers is pretty similar. Give me another icon for collab, please." They picked "Joined dots" on the page "Collab: a new icon" (Q4062), so Collab has no heads like the workers' icon (`titlebar/users-group.svg`). Everything that marks Collab or a chat's Share takes it from here, never from a path of its own; `titlebar/users.svg` stays for people, accounts and subagents.
//! SEE-ALSO: `COLLAB_ICON_PATHS` in apps/mobile/app/src/components/sessions/icons.tsx (the phone's copy of the drawing).

/// Its drawing among the desktop's assets (apps/desktop/assets), Tabler `share`.
pub const COLLAB_ICON_PATH: &str = "titlebar/share.svg";
