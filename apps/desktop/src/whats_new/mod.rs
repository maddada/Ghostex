//! What a release brought: the words and pictures behind the What's New button
//! (app/islands/bar_signs.rs) and its window (app/window/whats_new_modal.rs).
//!
//! A release has `whats-new/<version>/whats-new.json` in the repository: up to five lines of summary
//! and up to five pictures beside it. build.rs puts the newest of these files, and the newest
//! versions' own parts of CHANGELOG.md, into the build, so the text is there without internet. The
//! pictures stay out of the download: the window fetches them from the release's tag when it opens
//! (pictures.rs) and shows only one that has the checksum the build knows.
//!
//! The update window shows the same of the version that is coming, which this build can't know:
//! coming.rs fetches its words too.
//!
//! What the user decided is in app/whats_new_lifecycle.rs; whats-new/README.md says how a release's
//! file is made.

pub(crate) mod coming;
mod fetch;
mod news;
pub(crate) mod pictures;
pub(crate) mod seen;

pub(crate) use news::*;

use crate::go_back::THIS_VERSION;

/// The newest versions' parts of CHANGELOG.md, newest first, as written there.
static CHANGELOG: &str = include_str!(concat!(env!("OUT_DIR"), "/whats_new_changelog.md"));
/// The newest `whats-new.json` files as one list, with each picture's checksum.
const RELEASES: &str = include_str!(concat!(env!("OUT_DIR"), "/whats_new_releases.json"));

/// What the update to this version brought ([`seen::updated_from`] says from which one), and after
/// it the versions before that one this build has the words of.
pub(crate) fn pages() -> Vec<Page> {
    pages_of(CHANGELOG)
}

/// The same with every version there ever was. Blocking: call it off the main thread.
pub(crate) fn all_pages() -> Result<Vec<Page>, String> {
    let this = version(THIS_VERSION).ok_or("this build has no version")?;
    Ok(pages_of(&fetch::changelog(this, fetch::TIMEOUT)?))
}

fn pages_of(changelog: &str) -> Vec<Page> {
    let Some(to) = version(THIS_VERSION) else {
        return vec![Page {
            version: THIS_VERSION.to_string(),
            news: News::default(),
        }];
    };
    let from = seen::updated_from().as_deref().and_then(version);
    let releases: Vec<ReleaseNews> = serde_json::from_str(RELEASES).unwrap_or_default();
    pages_between(from, to, changelog, &releases)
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
