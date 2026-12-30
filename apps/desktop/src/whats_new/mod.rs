//! What a release brought: the words and pictures behind the What's New button
//! (app/islands/bar_signs.rs) and its window (app/window/whats_new_modal.rs).
//!
//! A release has `whats-new/<version>/whats-new.json` in the repository: up to five lines of summary
//! and up to five pictures beside it. build.rs puts the newest of these files, and the newest
//! versions' own parts of CHANGELOG.md, into the build, so the text is there without internet. The
//! pictures stay out of the download: the window fetches them from the release's tag when it opens
//! (pictures.rs) and shows only one that has the checksum the build knows.
//!
//! What the user decided is in app/whats_new_lifecycle.rs; whats-new/README.md says how a release's
//! file is made.

mod news;
pub(crate) mod pictures;
pub(crate) mod seen;

pub(crate) use news::*;

use crate::go_back::THIS_VERSION;

/// The newest versions' parts of CHANGELOG.md, newest first, as written there.
const CHANGELOG: &str = include_str!(concat!(env!("OUT_DIR"), "/whats_new_changelog.md"));
/// The newest `whats-new.json` files as one list, with each picture's checksum.
const RELEASES: &str = include_str!(concat!(env!("OUT_DIR"), "/whats_new_releases.json"));

/// What the update to this version brought ([`seen::updated_from`] says from which one).
pub(crate) fn news() -> News {
    let Some(to) = version(THIS_VERSION) else {
        return News::default();
    };
    let from = seen::updated_from().as_deref().and_then(version);
    let releases: Vec<ReleaseNews> = serde_json::from_str(RELEASES).unwrap_or_default();
    news_between(from, to, CHANGELOG, &releases)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_this_build_carries_can_be_read() {
        let releases: Vec<ReleaseNews> = serde_json::from_str(RELEASES).unwrap();
        for release in releases {
            assert!(version(&release.version).is_some());
            assert!(release.pictures.len() <= 5 && release.summary.len() <= 5);
        }
        assert!(!sections(CHANGELOG).is_empty());
    }
}
