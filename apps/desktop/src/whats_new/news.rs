//! The words and pictures of the releases, and which of them an update brought. Free of the app, so
//! the dialog preview (src/bin/native_modal_demo.rs) can use it.

use serde::Deserialize;

pub(crate) type Version = (u64, u64, u64);

/// One release's own words and pictures (`whats-new/<version>/whats-new.json`).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReleaseNews {
    pub(crate) version: String,
    #[serde(default)]
    pub(crate) pictures: Vec<Picture>,
    /// Up to five lines of Markdown, as in the changelog: `**What it is.** What it does.`
    #[serde(default)]
    pub(crate) summary: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Picture {
    /// Its file name in the release's folder.
    pub(crate) file: String,
    /// Put in by build.rs, from the file this version is built with. Empty for a version this one
    /// doesn't know yet (coming.rs).
    #[serde(default)]
    pub(crate) sha256: String,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) text: String,
}

/// What the window shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct News {
    /// The release with pictures and a summary; `None` for one with only fixes.
    pub(crate) release: Option<ReleaseNews>,
    /// The changelog as Markdown.
    pub(crate) changelog: String,
}

/// What came after `from`, the version this computer had, up to `to`. Without `from` (opened from
/// Settings on a computer that was never updated) it is that version's own part.
pub(crate) fn news_between(
    from: Option<Version>,
    to: Version,
    changelog: &str,
    releases: &[ReleaseNews],
) -> News {
    let brought = |version: Version| match from {
        Some(from) => from < version && version <= to,
        None => version == to,
    };
    let shown: Vec<_> = sections(changelog)
        .into_iter()
        .filter(|(version, _, _)| brought(*version))
        .collect();
    let changelog = match shown.as_slice() {
        // One version needs no heading over it.
        [(_, _, body)] => body.trim().to_string(),
        many => many
            .iter()
            .map(|(_, heading, body)| format!("{heading}\n\n{}", body.trim()))
            .collect::<Vec<_>>()
            .join("\n\n"),
    };
    // A fix release right after a big one: the big one's pictures are still news to whoever
    // skipped it, and to nobody else.
    let release = releases
        .iter()
        .filter_map(|release| Some((version(&release.version)?, release)))
        .filter(|(version, _)| brought(*version))
        .max_by_key(|(version, _)| *version)
        .map(|(_, release)| release.clone());
    News { release, changelog }
}

/// One version the What's New window can show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Page {
    pub(crate) version: String,
    pub(crate) news: News,
}

/// What the update from `from` to `to` brought, and after it each version before that one, newest
/// first.
pub(crate) fn pages_between(
    from: Option<Version>,
    to: Version,
    changelog: &str,
    releases: &[ReleaseNews],
) -> Vec<Page> {
    let page = |from, version: Version| Page {
        version: named(version),
        news: news_between(from, version, changelog, releases),
    };
    let mut pages = vec![page(from, to)];
    pages.extend(
        sections(changelog)
            .into_iter()
            .map(|(version, _, _)| version)
            .filter(|version| match from {
                Some(from) => *version <= from,
                None => *version < to,
            })
            .map(|version| page(None, version)),
    );
    pages
}

/// `15.1.0` or `v15.1.0`; anything else is no version.
pub(crate) fn version(text: &str) -> Option<Version> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let version = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(version)
}

/// `15.1.0`, as in a tag, a folder or a title.
pub(crate) fn named(version: Version) -> String {
    format!("{}.{}.{}", version.0, version.1, version.2)
}

/// `## 15.1.0 - 2026-12-31` and what is under it.
pub(crate) fn sections(changelog: &str) -> Vec<(Version, &str, &str)> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(changelog.match_indices("\n## ").map(|(at, _)| at + 1))
        .filter(|at| changelog[*at..].starts_with("## "))
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(index, start)| {
            let end = starts.get(index + 1).copied().unwrap_or(changelog.len());
            let part = &changelog[*start..end];
            let (heading, body) = part.split_once('\n').unwrap_or((part, ""));
            let named = heading.trim_start_matches('#').split_whitespace().next()?;
            Some((version(named)?, heading.trim(), body))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "## 15.2.1 - 2027-01-04\n\n- Repaired.\n\n## 15.2.0 - 2027-01-03\n\n- **New.** Text.\n\n### Chat\n\n- More.\n\n## 15.1.0 - 2026-12-31\n\n- Old.\n";

    fn release(version: &str) -> ReleaseNews {
        ReleaseNews {
            version: version.to_string(),
            pictures: Vec::new(),
            summary: Vec::new(),
        }
    }

    #[test]
    fn an_update_shows_every_version_it_skipped_and_the_newest_pictures_among_them() {
        let releases = [release("15.2.0"), release("15.1.0")];
        let both = news_between(Some((15, 1, 0)), (15, 2, 1), LOG, &releases);
        assert!(both.changelog.starts_with("## 15.2.1"));
        assert!(both.changelog.contains("### Chat"));
        assert!(!both.changelog.contains("Old."));
        assert_eq!(both.release.unwrap().version, "15.2.0");

        let one = news_between(Some((15, 2, 0)), (15, 2, 1), LOG, &releases);
        assert_eq!(one.changelog, "- Repaired.");
        assert_eq!(one.release, None);
        assert_eq!(news_between(None, (15, 2, 1), LOG, &releases), one);
    }

    #[test]
    fn the_pages_after_the_update_are_the_versions_before_it_one_by_one() {
        let releases = [release("15.2.0"), release("15.1.0")];
        let named = |from| -> Vec<_> {
            pages_between(from, (15, 2, 1), LOG, &releases)
                .into_iter()
                .map(|page| {
                    (
                        page.version,
                        page.news.release.map(|release| release.version),
                    )
                })
                .collect()
        };
        let is = |version: &str, release: Option<&str>| {
            (version.to_string(), release.map(str::to_string))
        };
        // The update brought 15.2.0 too, so it has no page of its own.
        assert_eq!(
            named(Some((15, 1, 0))),
            [is("15.2.1", Some("15.2.0")), is("15.1.0", Some("15.1.0"))]
        );
        assert_eq!(
            named(None),
            [
                is("15.2.1", None),
                is("15.2.0", Some("15.2.0")),
                is("15.1.0", Some("15.1.0"))
            ]
        );
    }
}
