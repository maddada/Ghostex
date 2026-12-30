//! The same words and pictures for a version that is still to be installed, for the update window
//! (app/window/update_available_modal.rs): everything the update from this version to that one
//! brings, as What's New shows it afterwards.

use std::time::{Duration, Instant};

use super::{News, ReleaseNews, Version, fetch, named, news_between, sections, version};
use crate::go_back::THIS_VERSION;

/// The window waits this long (`NEWS_TIMEOUT` in update_available_modal.rs), so nothing here goes
/// on for longer.
const NEWS_TIMEOUT: Duration = Duration::from_secs(6);

/// Somebody who skipped more versions than this sees no pictures of the ones before.
const LOOKS_FOR_PICTURES: usize = 6;
const WORDS_MAX_BYTES: u64 = 64 * 1024;
/// As many as a release may have (whats-new/README.md).
const MOST: usize = 5;

/// What the update to `to` brings. Blocking: call it off the main thread.
pub(crate) fn news(to: &str) -> Result<News, String> {
    let from = version(THIS_VERSION).ok_or("this build has no version")?;
    let to = version(to).ok_or("not a version")?;
    let until = Instant::now() + NEWS_TIMEOUT;
    let left = || match until.saturating_duration_since(Instant::now()) {
        Duration::ZERO => Err("it took too long".to_string()),
        left => Ok(left),
    };
    let changelog = fetch::changelog(to, left()?)?;
    Ok(news_from(from, to, &changelog, |release| {
        fetch::file(
            to,
            &format!("whats-new/{release}/whats-new.json"),
            WORDS_MAX_BYTES,
            left()?,
        )
    }))
}

fn news_from(
    from: Version,
    to: Version,
    changelog: &str,
    words: impl Fn(&str) -> Result<Option<Vec<u8>>, String>,
) -> News {
    let mut releases = Vec::new();
    for (number, _, _) in sections(changelog)
        .into_iter()
        .filter(|(number, _, _)| from < *number && *number <= to)
        .take(LOOKS_FOR_PICTURES)
    {
        let name = named(number);
        // Without them the changelog is still there to read.
        if let Ok(Some(bytes)) = words(&name)
            && let Some(release) = read(&name, &bytes)
        {
            releases.push(release);
            break;
        }
    }
    news_between(Some(from), to, changelog, &releases)
}

/// A release's own file as it is in the repository, which names neither the version nor checksums.
fn read(name: &str, bytes: &[u8]) -> Option<ReleaseNews> {
    let mut release: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    release
        .as_object_mut()?
        .insert("version".into(), name.into());
    let mut release: ReleaseNews = serde_json::from_value(release).ok()?;
    release.pictures.truncate(MOST);
    release.summary.truncate(MOST);
    Some(release)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "# Changelog\n\n## 15.2.1 - 2027-01-04\n\n- Repaired.\n\n## 15.2.0 - 2027-01-03\n\n- New.\n\n## 15.1.0 - 2026-12-31\n\n- Old.\n";
    const WORDS: &str =
        r#"{ "pictures": [{ "file": "1-new.webp", "title": "New" }], "summary": ["One."] }"#;

    #[test]
    fn a_fix_release_shows_the_pictures_of_the_big_one_it_brings_along() {
        let words = |release: &str| Ok((release == "15.2.0").then(|| WORDS.as_bytes().to_vec()));
        let news = news_from((15, 1, 0), (15, 2, 1), LOG, words);
        let release = news.release.unwrap();
        assert_eq!(release.version, "15.2.0");
        assert_eq!(release.pictures[0].file, "1-new.webp");
        assert!(news.changelog.contains("Repaired.") && news.changelog.contains("New."));
        assert!(!news.changelog.contains("Old."));

        // Whoever has 15.2.0 already saw them.
        let news = news_from((15, 2, 0), (15, 2, 1), LOG, words);
        assert_eq!(
            (news.release, news.changelog.as_str()),
            (None, "- Repaired.")
        );
    }

    #[test]
    fn words_that_cannot_be_read_leave_the_changelog() {
        for words in [Err("no internet".to_string()), Ok(Some(b"<html>".to_vec()))] {
            let news = news_from((15, 1, 0), (15, 2, 1), LOG, |_| words.clone());
            assert_eq!(news.release, None);
            assert!(news.changelog.contains("Repaired."));
        }
    }
}
