//! What a viewer is told when a computer's screen could not be shown, as whole sentences.
//!
//! CDXC:RemoteScreen 2026-12-24 WHY: gxserver works out why a screen failed and sends the words in
//! English, and the viewer shows them in its own language by looking the sentence up (`ghostex-i18n`
//! names a translation by its English text). A sentence with a computer's name in it can't be looked
//! up, so these say "that computer". Here because gxserver writes them, the desktop draws them and
//! tooling/i18n/extract-strings.mjs lists them for the translators.
//! SEE-ALSO: server/src/remote_screen/diagnose.rs, and the phone's `RemoteScreenProblemWords` in its
//! src/copy.ts, which must hold the same sentences.

/// The desktop hands its picture over in a format the capture can't read.
pub const PICTURE_FORMAT_TITLE: &str = "Picture format not supported";
pub const PICTURE_FORMAT_STEPS: &str = "That computer's desktop hands over its screen in a picture format Ghostex can't read. Copy the report to send it to us, or give it to your agent.";

/// The helper ended or never answered, for a reason its log does not name.
pub const FAILED_TITLE: &str = "The screen didn't open";
pub const FAILED_STEPS: &str = "Screen sharing on that computer failed to start. Try again, or copy the report to send it to us or give it to your agent.";

/// The helper ended while someone watched.
pub const STOPPED_TITLE: &str = "The screen stopped";
pub const STOPPED_STEPS: &str = "Screen sharing on that computer ended unexpectedly. Open the screen again, or copy the report to send it to us or give it to your agent.";

pub const NO_DESKTOP_TITLE: &str = "No desktop to share";
pub const NO_DESKTOP_STEPS: &str = "Ghostex can't find a signed-in desktop on that computer. Sign in to its desktop, quit Ghostex there and open it again, then try again.";

pub const NEEDS_PIPEWIRE_TITLE: &str = "PipeWire is missing";
pub const NEEDS_PIPEWIRE_STEPS: &str = "Screen sharing on Linux needs PipeWire and the desktop portal. Install pipewire and xdg-desktop-portal with the portal for its desktop on that computer, sign out and back in, then try again.";

pub const PORTAL_REFUSED_TITLE: &str = "Screen sharing wasn't allowed";
pub const PORTAL_REFUSED_STEPS: &str = "The desktop on that computer refused or closed its screen sharing dialog. Someone there needs to allow it when it appears. If no dialog appears, install the desktop portal for its desktop, sign out and back in, then try again.";

pub const INPUT_UNAVAILABLE_TITLE: &str = "You can watch but not control";
pub const INPUT_UNAVAILABLE_STEPS: &str = "Ghostex could not take over the mouse and keyboard on that computer. Copy the fix steps and give them to your agent.";

/// The helper downloads the first time a computer's screen is opened.
pub const HELPER_DOWNLOADING_TITLE: &str = "Screen sharing is still downloading";
pub const HELPER_DOWNLOADING_STEPS: &str =
    "That computer is still downloading the part of Ghostex that shares its screen. Try again in a minute.";
pub const HELPER_NOT_DOWNLOADED_TITLE: &str = "Screen sharing didn't download";
pub const HELPER_NOT_DOWNLOADED_NETWORK_STEPS: &str = "That computer couldn't download the part of Ghostex that shares its screen. Check its internet connection, or Download proxy in its Settings > Updates, then try again.";
pub const HELPER_NOT_DOWNLOADED_STEPS: &str = "That computer couldn't download the part of Ghostex that shares its screen. Try again in a few minutes. If it keeps failing, copy the report to send it to us or give it to your agent.";

pub const HELPER_MISSING_TITLE: &str = "Screen sharing isn't included";
pub const HELPER_MISSING_STEPS: &str =
    "The Ghostex on that computer has no screen sharing. Update Ghostex there and try again.";
