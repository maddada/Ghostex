use crate::rows::{row, section, Page};

/// Settings > Broadcast Mode, the Interface group's last page (CDXC:ScreenshotMode 2026-12-23 in
/// apps/desktop/src/app/screenshot_mode.rs).
pub(crate) fn page() -> Page {
    Page {
        id: "broadcastMode",
        title: "Broadcast Mode",
        sections: vec![section(
            "broadcastMode",
            "Broadcast Mode",
            vec![
                row("screenshotMode", "Broadcast mode", "Hide emails, keys, IPs, hosts, pairing codes, account names and your home folder on screen while you stream, record or take screenshots, and cover web pages and the Code tab until you allow them. Agents still get the real text and Copy copies it. A Broadcasting pill shows while it is on. It syncs to your other computers and your phone. It can't catch everything: pictures, other apps and passwords that look like words still show."),
                row("broadcastAutoOn", "Turn on Broadcast mode automatically", "Broadcast mode turns on by itself while Ghostex shares this computer's screen or your phone records its screen, and off again when that stops. Off: only you turn it on. It syncs to your other computers and your phone."),
                row("agentsHideInPictures", "Agents hide private things in pictures", "On, agents blur or cover names, emails and keys in the pictures they show you. Off, pictures stay as they are, which saves tokens. It syncs to your other computers and your phone."),
                row("hideAccountEmails", "Hide emails", "Mask your account email addresses in Ghostex, also while Broadcast mode is off. Account names stay."),
            ],
        )],
    }
}
