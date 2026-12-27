//! Single-source Settings search engine shared by the desktop Settings modal and catalog parity
//! tests.
//!
//! CDXC:Settings 2026-11-15 DECISION:
//! Word-by-word matching: a text matches when every query word finds one of its words from the
//! start, as the plural of a word in a name (never in prose descriptions), or (for query words
//! of `MIN_TYPO_WORD_LEN` letters and more) at most one edit apart with matching first letter.
//!
//! CDXC:Settings 2026-12-21 WHY (W748 P7):
//! Centralizes the canonical `SearchPattern`, `item_matches_with`, `match_reason_with`, and
//! `section_search_with` engine inside `packages/settings-catalog` so the desktop Settings modal
//! and catalog tests share one implementation.

use std::collections::HashSet;

/// The shortest query word a single typo is forgiven in. Shorter words would let one typo reach
/// a different word: "spaces" is one letter from "SpaceO", "theme" from "there".
pub const MIN_TYPO_WORD_LEN: usize = 7;

/// JavaScript `String.prototype.trim` (whitespace + BOM).
pub fn js_trim(value: &str) -> &str {
    value.trim_matches(|character: char| character.is_whitespace() || character == '\u{feff}')
}

/// The lower-cased words of a text: runs of letters and digits.
pub fn words_of(text: &str) -> Vec<Vec<char>> {
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.chars().collect())
        .collect()
}

/// Whether two words are at most one edit apart (one letter added, dropped, changed, or two
/// neighbours swapped).
pub fn within_one_edit(a: &[char], b: &[char]) -> bool {
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if long.len() - short.len() > 1 {
        return false;
    }
    let prefix = short.iter().zip(long).take_while(|(x, y)| x == y).count();
    if short.len() == long.len() {
        let rest = prefix + 1;
        short[rest..] == long[rest..]
            || (rest < short.len()
                && short[prefix] == long[rest]
                && short[rest] == long[prefix]
                && short[rest + 1..] == long[rest + 1..])
    } else {
        short[prefix..] == long[prefix + 1..]
    }
}

/// Whether query word `query` finds text word `word`: prefix match, plural of a name when
/// `plural` is true, or one edit apart (same initial letter) for words of at least
/// `MIN_TYPO_WORD_LEN` characters.
pub fn word_matches(query: &[char], word: &[char], plural: bool) -> bool {
    if word.starts_with(query) {
        return true;
    }
    if plural && query.len() > 3 && query.last() == Some(&'s') {
        let singular = &query[..query.len() - 1];
        if word == singular
            || (singular.last() == Some(&'e') && word == &singular[..singular.len() - 1])
        {
            return true;
        }
    }
    if query.len() < MIN_TYPO_WORD_LEN || query.first() != word.first() {
        return false;
    }
    (query.len() - 1..=query.len() + 1)
        .filter(|len| *len <= word.len())
        .any(|len| within_one_edit(query, &word[..len]))
}

/// A Settings search query split into normalized words plus its lower-cased raw text (for
/// punctuation-only queries such as `"+"` or `"/"` and CJK substring matches).
#[derive(Clone, Debug)]
pub struct SearchPattern {
    words: Vec<Vec<char>>,
    raw: String,
}

impl SearchPattern {
    pub fn new(query: &str) -> Self {
        Self {
            words: words_of(query),
            raw: query.to_lowercase(),
        }
    }

    pub fn words(&self) -> &[Vec<char>] {
        &self.words
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Whether `text` matches this pattern directly (without translation).
    pub fn matches_text(&self, text: &str, prose: bool) -> bool {
        if self.words.is_empty() {
            return !self.raw.is_empty() && text.to_lowercase().contains(&self.raw);
        }
        let text_words = words_of(text);
        self.words.iter().all(|query| {
            text_words
                .iter()
                .any(|word| word_matches(query, word, !prose))
        })
    }

    /// Whether `text` matches in English or in the active translation returned by `tr`.
    pub fn matches_with<F>(&self, text: &str, prose: bool, tr: &F) -> bool
    where
        F: for<'a> Fn(&'a str) -> &'a str,
    {
        if self.matches_text(text, prose) {
            return true;
        }
        let translated = tr(text);
        !std::ptr::eq(translated, text)
            && (self.matches_text(translated, prose)
                || (!self.raw.is_empty() && translated.to_lowercase().contains(&self.raw)))
    }
}

/// A borrowed view of a searchable Settings row (decoupled from both static catalog rows and
/// deserialized desktop `SettingRowDef` structs).
pub struct SearchableRow<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub options: &'a [&'a str],
    pub keywords: &'a [&'a str],
}

/// Whether a single Settings item matches `pattern` across its title, subtitle, options, and
/// hidden search keywords.
pub fn item_matches_with<F>(
    pattern: &SearchPattern,
    title: &str,
    subtitle: &str,
    options: &[&str],
    keywords: &[&str],
    tr: &F,
) -> bool
where
    F: for<'a> Fn(&'a str) -> &'a str,
{
    let name = |text: &str| !js_trim(text).is_empty() && pattern.matches_with(text, false, tr);
    name(title)
        || (!js_trim(subtitle).is_empty() && pattern.matches_with(subtitle, true, tr))
        || keywords.iter().copied().any(name)
        || options.iter().copied().any(name)
}

/// Whether a row's whole title matches `query_words` (in English or via `tr`).
pub fn row_matches_exact_name_with<F>(query_words: &[Vec<char>], title: &str, tr: &F) -> bool
where
    F: for<'a> Fn(&'a str) -> &'a str,
{
    !query_words.is_empty()
        && (words_of(title) == query_words || words_of(tr(title)) == query_words)
}

/// Result of searching one Settings section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SectionSearchResult {
    pub is_searching: bool,
    pub section_matches: bool,
    pub group_title_matches: bool,
    pub visible_keys: HashSet<String>,
}

impl SectionSearchResult {
    pub fn has_visible(&self) -> bool {
        self.section_matches || !self.visible_keys.is_empty()
    }
}

/// Evaluates a section search against a slice of `SearchableRow`s.
pub fn section_search_with<F>(
    query: &str,
    section_title: &str,
    rows: &[SearchableRow<'_>],
    tr: &F,
) -> SectionSearchResult
where
    F: for<'a> Fn(&'a str) -> &'a str,
{
    let trimmed = js_trim(query);
    if trimmed.is_empty() {
        return SectionSearchResult {
            is_searching: false,
            section_matches: true,
            group_title_matches: false,
            visible_keys: rows.iter().map(|row| row.key.to_string()).collect(),
        };
    }
    let pattern = SearchPattern::new(trimmed);
    let section_matches = item_matches_with(&pattern, section_title, "", &[], &[], tr);
    let visible_keys = rows
        .iter()
        .filter(|row| {
            item_matches_with(
                &pattern,
                row.title,
                row.subtitle,
                row.options,
                row.keywords,
                tr,
            )
        })
        .map(|row| row.key.to_string())
        .collect();
    SectionSearchResult {
        is_searching: true,
        section_matches,
        group_title_matches: false,
        visible_keys,
    }
}

/// Combines child section search results under a group or page title.
pub fn grouped_search_with<F>(
    query: &str,
    title: &str,
    sections: &[&SectionSearchResult],
    tr: &F,
) -> SectionSearchResult
where
    F: for<'a> Fn(&'a str) -> &'a str,
{
    let group = section_search_with(query, title, &[], tr);
    let mut visible_keys = group.visible_keys.clone();
    for section in sections {
        visible_keys.extend(section.visible_keys.iter().cloned());
    }
    SectionSearchResult {
        group_title_matches: group.section_matches,
        is_searching: group.is_searching || sections.iter().any(|section| section.is_searching),
        section_matches: group.section_matches
            || sections.iter().any(|section| section.section_matches),
        visible_keys,
    }
}

/// Explains why a row matched `query` when its title itself did not match (used for hidden
/// extension search hits).
pub fn match_reason_with<F>(
    query: &str,
    title: &str,
    subtitle: &str,
    options: &[&str],
    keywords: &[&str],
    tr: &F,
) -> String
where
    F: for<'a> Fn(&'a str) -> &'a str,
{
    let trimmed = js_trim(query);
    if trimmed.is_empty() {
        return String::new();
    }
    let pattern = SearchPattern::new(trimmed);
    if pattern.matches_with(title, false, tr) {
        return String::new();
    }
    if pattern.matches_with(subtitle, true, tr) {
        let translated = tr(subtitle);
        let text = if pattern.matches_text(translated, true) {
            translated
        } else {
            subtitle
        };
        let tokens: Vec<_> = text
            .split_inclusive(|c: char| !c.is_alphanumeric())
            .filter(|w| w.starts_with(char::is_alphanumeric))
            .collect();
        let words: Vec<_> = tokens
            .iter()
            .map(|w| w.trim_end_matches(|c: char| !c.is_alphanumeric()))
            .collect();
        let mut positions: Vec<_> = pattern
            .words()
            .iter()
            .filter_map(|q| {
                words.iter().position(|w| {
                    word_matches(q, &w.to_lowercase().chars().collect::<Vec<_>>(), false)
                })
            })
            .collect();
        positions.sort_unstable();
        positions.dedup();
        if positions.is_empty() {
            return query.to_owned();
        }
        return positions
            .into_iter()
            .take(4)
            .map(|i| {
                let range = if i + 1 == words.len() || tokens[i].ends_with([',', '.', ';', ':']) {
                    i.saturating_sub(3)..i + 1
                } else {
                    i..i + 2
                };
                format!("“{}”", words[range].join(" "))
            })
            .collect::<Vec<_>>()
            .join(" · ");
    }
    options
        .iter()
        .chain(keywords.iter())
        .copied()
        .find(|s| pattern.matches_with(s, false, tr))
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{extra_pages, general_sections, Platform};

    fn id(s: &str) -> &str {
        s
    }

    #[test]
    fn word_matching_rules_prefix_plural_and_single_typo() {
        let finds =
            |query: &str, text: &str| SearchPattern::new(query).matches_with(text, false, &id);
        assert!(finds("notif", "Notifications"));
        assert!(finds("notifcations", "Notifications"));
        assert!(finds("spaces", "Go to Space 1"));
        assert!(!SearchPattern::new("spaces").matches_with("empty sidebar space", true, &id));
        assert!(!finds("spaces", "Workspaces"));
        assert!(!finds("spaces", "SpaceO"));
        assert!(!finds("theme", "Show them there"));
        assert!(finds("font family", "Font family for terminals"));
        assert!(!finds("font zebra", "Font family for terminals"));
        assert!(finds("+", "Cmd+K"));
    }

    #[test]
    fn match_reason_extracts_subtitle_and_keyword_context() {
        assert_eq!(
            match_reason_with("", "Voice Agent", "Talk to agents", &[], &[], &id),
            ""
        );
        assert_eq!(
            match_reason_with("voice", "Voice Agent", "Talk to agents", &[], &[], &id),
            ""
        );
        assert_eq!(
            match_reason_with(
                "transcribe",
                "Dictation",
                "Press to transcribe speech locally.",
                &[],
                &[],
                &id
            ),
            "“transcribe speech”"
        );
        assert_eq!(
            match_reason_with(
                "ghostty",
                "Monospace font",
                "Font for terminals",
                &[],
                &["ghostty font"],
                &id
            ),
            "ghostty font"
        );
    }

    #[test]
    fn all_catalog_rows_have_keys_and_titles_and_match_canonical_search() {
        for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
            for section in general_sections(platform) {
                for row in section.settings {
                    assert!(!row.key.trim().is_empty(), "empty key in {}", section.id);
                    assert!(
                        !row.title.trim().is_empty(),
                        "empty title for {} in {}",
                        row.key,
                        section.id
                    );
                }
            }
            for page in extra_pages(platform) {
                for section in page.sections {
                    for row in section.settings {
                        assert!(
                            !row.key.trim().is_empty(),
                            "empty key in {}.{}",
                            page.id,
                            section.id
                        );
                        assert!(
                            !row.title.trim().is_empty(),
                            "empty title for {} in {}.{}",
                            row.key,
                            page.id,
                            section.id
                        );
                    }
                }
            }
        }
        let pattern = SearchPattern::new("monospace font");
        let found = general_sections(Platform::MacOs)
            .into_iter()
            .any(|section| {
                section.settings.into_iter().any(|row| {
                    let option_refs: Vec<&str> = row
                        .options
                        .iter()
                        .flat_map(|o| [o.label.as_str(), o.value.as_str()])
                        .collect();
                    row.key == "terminalFontFamily"
                        && item_matches_with(
                            &pattern,
                            &row.title,
                            &row.subtitle,
                            &option_refs,
                            &row.keywords,
                            &id,
                        )
                })
            });
        assert!(found);
    }

    #[test]
    fn canonical_search_finds_all_remote_screen_settings_rows() {
        let queries = [
            ("allow remote screen", "remoteScreenEnabled"),
            ("screen capture permission", "remoteScreenCapture"),
            ("picture while things move", "remoteScreenQuality"),
            ("sound", "remoteScreenSound"),
            ("phone microphone", "remoteScreenMic"),
            ("ghostex microphone", "remoteScreenMicDriver"),
            ("clipboard sharing", "remoteScreenClipboard"),
            ("file transfers", "remoteScreenFileTransfer"),
            ("allow agents to use this screen", "remoteScreenAgentAccess"),
            ("waiting window", "remoteScreenNotificationTarget"),
            (
                "lock this computer when sharing ends",
                "remoteScreenLockOnEnd",
            ),
            ("always allowed devices", "remoteScreenApprovedDevices"),
            ("map keys", "remoteScreenKeys"),
            ("shared clipboard", "remoteScreenShareClipboard"),
            ("reverse mouse scrolling", "remoteScreenReverseMouseScroll"),
            ("invert scrolling", "remoteScreenReverseTrackpadScroll"),
        ];
        let remote_page = extra_pages(Platform::MacOs)
            .into_iter()
            .find(|page| page.id == "remote")
            .expect("remote page exists");
        for (query, expected_key) in queries {
            let pattern = SearchPattern::new(query);
            let found = remote_page.sections.iter().any(|section| {
                section.settings.iter().any(|row| {
                    let option_refs: Vec<&str> = row
                        .options
                        .iter()
                        .flat_map(|o| [o.label.as_str(), o.value.as_str()])
                        .collect();
                    row.key == expected_key
                        && item_matches_with(
                            &pattern,
                            &row.title,
                            &row.subtitle,
                            &option_refs,
                            &row.keywords,
                            &id,
                        )
                })
            });
            assert!(
                found,
                "canonical settings-catalog search did not find {expected_key} for query {query:?}"
            );
        }
    }
}
