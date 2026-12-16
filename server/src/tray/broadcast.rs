//! Broadcast mode in the tray and menu bar menu: its switch, its icon, and session titles and
//! project names masked while it is on.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY: the plan puts the switch in the tray or menu bar menu too, changes the tray icon while it is on, and masks what the menu lists (session titles and project names an agent or a shell wrote can hold a host, a path or a key). The menu is drawn by the tray helper from this status, so gxserver masks the words before handing them over, with the one detector (gx-chat-core `screen_mask`). Computer names stay (OrcDev: "Hide the user name and home folder; computer names stay").
//! SEE-ALSO: apps/tray-helper/src/model.rs (the menu row and the icon), apps/desktop/src/app/screenshot_mode.rs (the switch).

use std::sync::Once;

use ghostex_gx_chat_core::screen_mask::{mask_text, set_known_values, KnownValue};

/// Whether Broadcast mode is on, read fresh from the shared settings file.
pub(super) fn broadcast_on() -> bool {
    crate::session_chat_notice::screenshot_mode_on()
}

/// `text` as the menu may show it while Broadcast mode is on.
pub(super) fn masked(text: &str) -> String {
    register_home_once();
    mask_text(text).into_owned()
}

/// This computer's home folder and user name: the private values gxserver knows on its own (the
/// detector finds emails, keys and addresses by their shape).
fn register_home_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(home) = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|home| {
                home.to_string_lossy()
                    .trim_end_matches(['/', '\\'])
                    .to_string()
            })
            .filter(|home| home.len() > 1)
        else {
            return;
        };
        let user = home
            .rsplit(['/', '\\'])
            .next()
            .map(str::to_string)
            .filter(|user| user.chars().count() >= 3);
        set_known_values(
            std::iter::once(KnownValue::home_folder(home)).chain(user.map(KnownValue::value)),
        );
    });
}
