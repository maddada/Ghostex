//! First-use parts: pieces of Ghostex left out of the download that arrive the first time they are
//! needed (the screen helper, the drawing editor, the prompt editor and so on; the list is
//! `parts.json`).
//!
//! CDXC:FirstUseParts 2026-12-26 DECISION: User: "for the desktop app i wanna be max around 55mb
//! so i can advertise that the app does so much while remaining small"; of the list of parts to
//! download the first time they are used, "all the above sound good to me". The coordinator's
//! brief adds the rules every part keeps: it shows progress, works after a failed or offline
//! attempt, is checked before use, and nobody who already has the app loses one after an update.
//!
//! How a part behaves, whichever program needs it:
//! - The release seals each part's version, size, SHA-256 and Ghostex's signature into the app's
//!   `on-demand-resources.json` (tooling/first-use-parts/parts.mjs), like every other
//!   component. Nothing unpacks before all three match ([`signature`]).
//! - A part in use is marked wanted. When an app update seals a new version of a wanted part, it
//!   downloads in the background at the next start and the old one stays in use until then
//!   ([`Parts::keep`]). A computer that ran Ghostex before parts existed had all of them in the
//!   app, so all of them are wanted there from the first start.
//! - An old version is used only when its `contract` is the one this build expects: the number in
//!   `parts.json`, raised whenever the app and the part would no longer understand each other.
//! - A part that is damaged on the disk counts as missing and downloads again; it is never loaded
//!   ([`Parts::checked`]).
//! - A failed download says why, tries again by itself ([`RETRY_DELAYS`]) and at once on Try again.
//! - A build with no sealed record (`cargo xtask start`) carries the parts inside the app, where
//!   they always were, so each caller looks there first.
//!
//! The process that uses a part owns its download: gxserver for the screen helper and the video
//! converter, the desktop for the rest, because a Windows desktop can run its gxserver inside WSL,
//! whose store holds Linux files. Both keep them in the component store,
//! `<store>/<part>/<version>/<platform>/`.
//! SEE-ALSO: server/src/first_use.rs and apps/desktop/src/app/first_use.rs (the two hosts),
//! tooling/first-use-parts/ (builds, signs and seals them).

mod catalog;
mod engine;
mod install;
pub mod packing;
mod sealed;
pub mod signature;

pub use catalog::{find, Part};
pub use engine::{Failure, Host, NotReady, Parts, Phase, Status, RETRY_DELAYS};
pub use install::{platform, InstalledPart, PART_FILE};
pub use sealed::SealedPart;

pub use ghostex_gx_protocol::download_failure::DownloadFailureReason;

/// The part another program keeps in the store at `root`: its newest version this build
/// understands. For a program that only uses what the owner downloaded, such as the `ghostex`
/// command opening the prompt editor.
pub fn installed_in(root: &std::path::Path, name: &str) -> Option<InstalledPart> {
    install::installed(root, find(name), None, &|_| true)
}
