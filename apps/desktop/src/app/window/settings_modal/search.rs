//! Settings search, backed by the canonical `ghostex_settings_catalog::search` matcher: the same
//! section, group and page results (a row matches when its title, subtitle, one of its choices or
//! one of its hidden `keywords` matches), and the same Show Advanced visibility rules.
use super::catalog::{SearchSectionDef, SettingRowDef, settings_catalog};
use ghostex_settings_catalog::search::{
    SearchPattern, SearchableRow, grouped_search_with, match_reason_with,
    row_matches_exact_name_with, section_search_with, words_of,
};
pub(crate) use ghostex_settings_catalog::search::{SectionSearchResult as SectionSearch, js_trim};
use std::collections::HashMap;

fn tr_text(text: &str) -> &str {
    ghostex_i18n::tr(text)
}

/// `getSettingsSectionSearch(query, sectionTitle, settings)`.
pub(crate) fn section_search(
    query: &str,
    section_title: &str,
    rows: &[SettingRowDef],
) -> SectionSearch {
    if js_trim(query).is_empty() {
        return SectionSearch {
            is_searching: false,
            section_matches: true,
            group_title_matches: false,
            visible_keys: rows.iter().map(|row| row.key.clone()).collect(),
        };
    }
    let options_per_row: Vec<Vec<&str>> = rows
        .iter()
        .map(|row| {
            row.options
                .iter()
                .flat_map(|option| [option.label.as_str(), option.value.as_str()])
                .collect()
        })
        .collect();
    let keywords_per_row: Vec<Vec<&str>> = rows
        .iter()
        .map(|row| row.keywords.iter().map(String::as_str).collect())
        .collect();
    let searchable: Vec<SearchableRow<'_>> = rows
        .iter()
        .enumerate()
        .map(|(idx, row)| SearchableRow {
            key: row.key.as_str(),
            title: row.title.as_str(),
            subtitle: row.subtitle.as_str(),
            options: &options_per_row[idx],
            keywords: &keywords_per_row[idx],
        })
        .collect();
    section_search_with(query, section_title, &searchable, &tr_text)
}

/// `getSettingsSectionSearch(query, title, []).sectionMatches`: whether a page or group title matches.
pub(crate) fn title_matches(query: &str, title: &str) -> bool {
    section_search(query, title, &[]).section_matches
}

/// `getGroupedSettingsSectionSearch(query, sectionTitle, sections)`.
pub(crate) fn grouped_search(
    query: &str,
    title: &str,
    sections: &[&SectionSearch],
) -> SectionSearch {
    grouped_search_with(query, title, sections, &tr_text)
}

/// CDXC:Settings 2026-10-29 DECISION:
/// User: "we should remove show advanced from bottom left, would be good idea to move to group
/// advanced settings at the bottom of each page together", in "a new section that's collapsed by
/// default at the bottom ... called Advanced". The rail's Show Advanced switch and the
/// `showAdvancedSettings` key are gone. This supersedes Q6 ("keep mode") of the same day.
/// CDXC:Settings 2026-11-27 DECISION: that fold is now "Power User Flags" and holds only the rows
/// the user picked (`ghostex_settings_catalog::power_user_flags` has their words). They render in a
/// second pass into the collapsed fold at the bottom of their page (tabs/general/mod.rs), for
/// everyone since 2026-12-27. A search shows every matching row in its own section, and the fold
/// stays out.
/// The fold's row is plain muted text with a chevron (CDXC:Settings 2026-12-07 DECISION in
/// fields/advanced.rs), so it doesn't invite a click.
///
/// CDXC:Coordinators 2026-12-04 DECISION:
/// User (Q402): the coordinator rows (playbook, board view, Quiet View for coordinators) live on Settings > Coordinators, not in a Chat page fold. Supersedes the 2026-11-27 "keep coordinator rows as is".
///
/// Which rows a render pass draws: the everyday rows (the page body) or the Power User Flags
/// (their fold). `None` draws all, for the search's own
/// bookkeeping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowTier {
    Everyday,
    PowerUserFlags,
}

impl RowTier {
    /// One of the folds at the bottom of the page, not its body.
    fn is_fold(self) -> bool {
        matches!(self, Self::PowerUserFlags)
    }
}

/// `shouldShowSettingsSection(result, tier)`: whether a section has a row for this pass.
pub(crate) fn should_show_section(result: &SectionSearch, tier: Option<RowTier>) -> bool {
    if !result.has_visible() {
        return false;
    }
    if result.is_searching {
        return !tier.is_some_and(RowTier::is_fold);
    }
    let catalog = settings_catalog();
    match tier {
        None => true,
        Some(RowTier::Everyday) => result
            .visible_keys
            .iter()
            .any(|key| !catalog.is_power_user_flag(key)),
        Some(RowTier::PowerUserFlags) => result
            .visible_keys
            .iter()
            .any(|key| catalog.is_power_user_flag(key)),
    }
}

/// `shouldShowSetting(result, settingKey, tier)`: whether a row belongs to this pass.
pub(crate) fn should_show_setting(
    result: &SectionSearch,
    key: &str,
    tier: Option<RowTier>,
) -> bool {
    if result.is_searching {
        return !tier.is_some_and(RowTier::is_fold)
            && (result.section_matches || result.visible_keys.contains(key));
    }
    let catalog = settings_catalog();
    match tier {
        None => true,
        Some(RowTier::Everyday) => !catalog.is_power_user_flag(key),
        Some(RowTier::PowerUserFlags) => catalog.is_power_user_flag(key),
    }
}

/// `SettingsTabSearch` for the pages other than General, Theme and Hotkeys.
#[derive(Clone, Debug, Default)]
pub(crate) struct TabSearch {
    pub(crate) sections: HashMap<String, SectionSearch>,
    pub(crate) tab: SectionSearch,
}

impl TabSearch {
    /// `settingsTabSearchHasMatches`.
    pub(crate) fn has_matches(&self) -> bool {
        self.tab.has_visible()
    }

    /// The search result of one of this page's sections; everything visible when it is unknown.
    pub(crate) fn section(&self, id: &str) -> SectionSearch {
        self.sections.get(id).cloned().unwrap_or(SectionSearch {
            section_matches: true,
            ..SectionSearch::default()
        })
    }

    /// A page's row visibility: `result.isSearching ? shouldShowSetting(result, key) : true`.
    pub(crate) fn row_visible(&self, section: &str, key: &str) -> bool {
        let result = self.section(section);
        !result.is_searching || result.section_matches || result.visible_keys.contains(key)
    }
}

/// `getExtraSettingsTabSearch(query, tab, debuggingMode)`.
/// `hidden_keys` are rows a search leaves out on every page (a built-in extension's rows while it
/// is off, such as the voice agent's call rows on Settings > Voice Agent).
pub(crate) fn extra_tab_search(
    query: &str,
    tab: &str,
    debugging_mode: bool,
    hidden_keys: &[&str],
) -> TabSearch {
    let catalog = settings_catalog();
    let Some(definition) = catalog.extra_tab(tab) else {
        return TabSearch::default();
    };
    let tab_title_matches = title_matches(query, &definition.title);
    let mut sections = HashMap::new();
    for section in &definition.sections {
        let rows: Vec<SettingRowDef> = if tab == "debugging" && !debugging_mode {
            section
                .settings
                .iter()
                .filter(|row| row.key == "debuggingMode")
                .cloned()
                .collect()
        } else {
            section.settings.clone()
        };
        // Rows this platform does not have (SpaceO's off macOS), and rows of a built-in extension
        // that is off, never match a search.
        let rows: Vec<SettingRowDef> = rows
            .into_iter()
            .filter(|row| {
                !hidden_keys.contains(&row.key.as_str())
                    && !ghostex_settings_catalog::availability::row_hidden(
                        ghostex_settings_catalog::Platform::current(),
                        &row.key,
                        |_| None,
                    )
            })
            .collect();
        let title = if rows.is_empty() {
            ""
        } else {
            section.title.as_str()
        };
        let mut result = section_search(query, title, &rows);
        // A Devices section is found by the name of the page that shows it, too, unless every row of
        // it is hidden (Advanced); the Overview draws the computers without any row.
        let page_name_matches = tab == "remote"
            && (!rows.is_empty() || section.id == super::tabs::remote::YOUR_COMPUTERS)
            && ghostex_settings_catalog::devices_page_title(&section.id)
                .is_some_and(|title| title_matches(query, title));
        if tab_title_matches || page_name_matches {
            result.section_matches = true;
        }
        sections.insert(section.id.clone(), result);
    }
    let ordered: Vec<&SectionSearch> = definition
        .sections
        .iter()
        .filter_map(|section| sections.get(&section.id))
        .collect();
    let tab_result = grouped_search(query, &definition.title, &ordered);
    TabSearch {
        sections,
        tab: tab_result,
    }
}

/// The search of the pages General split into (and Theme): every catalog section, the page groups,
/// and the visibility rules of `createMainSettingsVisibility`.
#[derive(Clone, Debug, Default)]
pub(crate) struct GeneralSearch {
    pub(crate) query: String,
    /// The rows this copy of the search shows (`RowTier`); `None` for every row.
    pub(crate) tier: Option<RowTier>,
    /// Rows of a built-in extension that is off, and the Space rows while Spaces is off.
    pub(crate) hidden_keys: Vec<&'static str>,
    /// `settingsSearch[sectionId]`.
    pub(crate) sections: HashMap<String, SectionSearch>,
    /// `mainSettingsGroupSearch[groupId]`.
    pub(crate) groups: HashMap<String, SectionSearch>,
}

impl GeneralSearch {
    pub(crate) fn new(query: &str, hidden_keys: Vec<&'static str>) -> Self {
        let catalog = settings_catalog();
        let sections: HashMap<String, SectionSearch> = catalog
            .general_sections
            .iter()
            .map(|section: &SearchSectionDef| {
                let settings: Vec<SettingRowDef> = section
                    .settings
                    .iter()
                    .filter(|row| !hidden_keys.contains(&row.key.as_str()))
                    .cloned()
                    .collect();
                (
                    section.id.clone(),
                    section_search(query, &section.title, &settings),
                )
            })
            .collect();
        let groups = catalog
            .general_groups
            .iter()
            .map(|group| {
                let result = if group.sections.len() == 1 {
                    sections
                        .get(&group.sections[0])
                        .cloned()
                        .unwrap_or_default()
                } else {
                    let members: Vec<&SectionSearch> = group
                        .sections
                        .iter()
                        .filter_map(|id| sections.get(id))
                        .collect();
                    grouped_search(query, &group.title, &members)
                };
                (group.id.clone(), result)
            })
            .collect();
        Self {
            query: query.to_string(),
            tier: None,
            hidden_keys,
            sections,
            groups,
        }
    }

    /// This search limited to one pass's rows.
    pub(crate) fn with_tier(mut self, tier: RowTier) -> Self {
        self.tier = Some(tier);
        self
    }

    pub(crate) fn is_searching(&self) -> bool {
        !js_trim(&self.query).is_empty()
    }

    /// Whether this is the Power User Flags fold's pass. A row that is not a setting (a
    /// link to another page, a button strip) belongs to the page body's pass only, or it draws
    /// twice with the same element ids once the fold opens.
    pub(crate) fn is_fold_pass(&self) -> bool {
        self.tier.is_some_and(RowTier::is_fold)
    }

    /// Whether a row that stands for several settings (Card details, Animations, Transcript
    /// width) belongs to this pass: while browsing, the tier of its first key decides, so the row
    /// renders once; a search shows it when any of its keys matches.
    pub(crate) fn any_visible(&self, section: &str, keys: &[&str]) -> bool {
        if self.is_searching() {
            return keys.iter().any(|key| self.setting_visible(section, key));
        }
        keys.first()
            .is_some_and(|key| self.setting_visible(section, key))
    }

    pub(crate) fn section(&self, id: &str) -> SectionSearch {
        self.sections.get(id).cloned().unwrap_or_default()
    }

    fn group(&self, id: &str) -> SectionSearch {
        self.groups.get(id).cloned().unwrap_or_default()
    }

    /// `settingMatchesGroupedSectionTitle`: a query that names a multi-section group reveals all of its rows.
    fn setting_matches_group_title(&self, key: &str) -> bool {
        let catalog = settings_catalog();
        catalog.general_groups.iter().any(|group| {
            self.groups
                .get(&group.id)
                .is_some_and(|result| result.group_title_matches)
                && catalog
                    .string_list(
                        super::catalog::module::SETTINGS_TYPES,
                        "MAIN_SETTINGS_SECTION_SETTING_KEYS",
                        Some(&group.id),
                    )
                    .iter()
                    .any(|group_key| group_key == key)
        })
    }

    /// `mainSettingVisible(settingsSearch[section], key)`.
    /// CDXC:Settings 2026-10-24 WHY: `hidden_keys` (a built-in extension that is off, a row this platform lacks) is checked here for every page, not only through the search filter: before, a page with no search typed drew those rows anyway, so a Mac with Read aloud off showed Voice, Speed and the Linux/Windows note that this computer can't speak.
    pub(crate) fn setting_visible(&self, section: &str, key: &str) -> bool {
        if self.hidden_keys.contains(&key) {
            return false;
        }
        if self.is_searching() && self.setting_matches_group_title(key) {
            return true;
        }
        should_show_setting(&self.section(section), key, self.tier)
    }

    /// `mainSectionVisible(groupId, result)` for a page's group: whether anything of it shows.
    pub(crate) fn group_visible(&self, group: &str) -> bool {
        should_show_section(&self.group(group), self.tier)
    }

    /// `mainSubsectionVisible(sectionId, settingsSearch[sectionId])`.
    pub(crate) fn subsection_visible(&self, section: &str) -> bool {
        let catalog = settings_catalog();
        if self.is_searching()
            && catalog
                .string_list(
                    super::catalog::module::SETTINGS_TYPES,
                    "MAIN_SETTINGS_SCROLL_TARGET_SETTING_KEYS",
                    Some(section),
                )
                .iter()
                .any(|key| self.setting_matches_group_title(key))
        {
            return true;
        }
        should_show_section(&self.section(section), self.tier)
    }

    /// `mainSectionVisible(sectionId, settingsSearch[sectionId])` for a section with no rail
    /// subsections of its own (Chat, Status Indicators).
    pub(crate) fn section_visible(&self, section: &str) -> bool {
        should_show_section(&self.section(section), self.tier)
    }
}

/// The anchor a General scroll target lands on (`mainSettingsSectionRefs`): a page's group id
/// scrolls to its first section (Files & Links to File opening, Browser to Agents, Power & Sleep to Auto Sleep,
/// Notifications to Sounds, the old Advanced group to Sleeping Sessions), a section to itself.
pub(crate) fn general_scroll_anchor(target: &str) -> &str {
    match target {
        "tools" => "fileOpening",
        "browser" => "browserAgents",
        "system" => "autoSleep",
        "sounds" | "muted" => "notifications",
        "advanced" => "sleepingSessions",
        // General's sections, where its blocks draw them (tabs/theme/general_page.rs).
        "textFonts" | "sizeZoom" => "textSize",
        "windowLayout" => "windowFrame",
        other => other,
    }
}

/// The page General split into that renders scroll target `target` (a group id such as `chat`,
/// a section id such as `sessionCards`, or a section anchor such as `notifications`), for deep
/// links (CDXC:Settings 2026-10-29 in model.rs).
pub(crate) fn general_page_of_section(target: &str) -> Option<super::model::SettingsTabId> {
    use super::model::SettingsTabId;
    let group = general_group_of(target);
    SettingsTabId::general_page(&group).or_else(|| {
        settings_catalog()
            .general_groups
            .iter()
            .find(|group| group.sections.iter().any(|section| section == target))
            .and_then(|group| SettingsTabId::general_page(&group.id))
    })
}

/// How the words of a search changed: typed on, taken back from the end, or replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchStep {
    TypedOn,
    TakenBack,
    Replaced,
}

impl SearchStep {
    pub(crate) fn between(before: &str, after: &str) -> Self {
        if after.starts_with(before) {
            Self::TypedOn
        } else if before.starts_with(after) {
            Self::TakenBack
        } else {
            Self::Replaced
        }
    }
}

/// The page a search opened by itself: the one before it, and how the words came to the name.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenedBySearch {
    pub(crate) from: super::model::SettingsTabId,
    pub(crate) page: super::model::SettingsTabId,
    pub(crate) step: SearchStep,
}

/// The pages holding a row whose whole name is `query` (in English or the picked language), among
/// the rows `shown(page, section, key)` says a search may list.
pub(crate) fn pages_with_row_named(
    query: &str,
    shown: impl Fn(super::model::SettingsTabId, &str, &str) -> bool,
) -> Vec<super::model::SettingsTabId> {
    use super::model::SettingsTabId;
    let query = words_of(query);
    if query.is_empty() {
        return Vec::new();
    }
    let catalog = settings_catalog();
    let general = catalog.general_sections.iter().filter_map(|section| {
        // Themes' section is named `theming`.
        let page = match section.id.as_str() {
            "theming" => Some(SettingsTabId::Theme),
            id => general_page_of_section(id).or_else(|| SettingsTabId::from_id(id)),
        }?;
        Some((page, section))
    });
    let others = catalog.extra_tabs.iter().flat_map(|tab| {
        let page = SettingsTabId::from_id(&tab.id);
        tab.sections
            .iter()
            .filter_map(move |section| Some((page?, section)))
    });
    let mut pages = Vec::new();
    for (page, section) in general.chain(others) {
        let named = section.settings.iter().any(|row| {
            (row_matches_exact_name_with(&query, &row.title, &tr_text)
                || ghostex_settings_catalog::earlier_names(&row.key)
                    .iter()
                    .any(|name| row_matches_exact_name_with(&query, name, &tr_text)))
                && shown(page, &section.id, &row.key)
        });
        if named && !pages.contains(&page) {
            pages.push(page);
        }
    }
    pages
}

/// `getMainSettingsSectionGroupId`: the rail group (now a page's group id) that owns a General
/// scroll target.
pub(crate) fn general_group_of(scroll_target: &str) -> String {
    settings_catalog()
        .module_value(
            super::catalog::module::SETTINGS_TYPES,
            "MAIN_SETTINGS_SUBSECTION_PARENT_IDS",
        )
        .and_then(|parents| parents.get(scroll_target))
        .and_then(serde_json::Value::as_str)
        .unwrap_or(scroll_target)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finds_row(query: &str, section: &str, key: &str) -> bool {
        GeneralSearch::new(query, Vec::new()).setting_visible(section, key)
    }

    #[test]
    fn the_monospace_font_is_found_by_its_name_and_its_old_one() {
        for query in ["monospace", "monospace font", "font family", "ghostty font"] {
            assert!(
                finds_row(query, "terminal", "terminalFontFamily"),
                "{query}"
            );
        }
    }

    /// CDXC:Settings 2026-12-22 in the catalog's power_user_flags.rs.
    #[test]
    fn close_buttons_is_found_by_what_people_call_it() {
        for query in [
            "close buttons",
            "buttons",
            "move buttons",
            "buttons right side",
            "close buttons on the right",
        ] {
            assert!(
                finds_row(query, "windowLayout", "closeButtonsOnRight"),
                "{query}"
            );
        }
    }

    #[test]
    fn the_moved_chat_rows_are_found_on_general() {
        assert!(finds_row(
            "text strength",
            "textFonts",
            "sessionChatTextStrengthPercent"
        ));
        assert!(finds_row("chat zoom", "sizeZoom", "sessionChatZoomPercent"));
        assert!(finds_row(
            "thinking in grey",
            "textFonts",
            "sessionChatMutedThinking"
        ));
    }

    #[test]
    fn the_interface_page_is_found_by_its_new_name_and_its_old_one() {
        for query in ["interface", "theme"] {
            assert!(
                GeneralSearch::new(query, Vec::new()).subsection_visible("theming"),
                "{query}"
            );
        }
    }

    /// CDXC:Settings 2026-11-15: "spaces" lists only the pages that talk about Spaces, not the ones
    /// holding "workspaces", "Monospace", "SpaceO", "Spacegray" or a passing "empty space".
    #[test]
    fn spaces_finds_only_the_pages_about_spaces() {
        let general = GeneralSearch::new("spaces", Vec::new());
        assert!(general.subsection_visible("spaces"));
        assert!(general.subsection_visible("sidebar"));
        for section in [
            "theming",
            "textFonts",
            "chat",
            "autoSleep",
            "terminal",
            "editor",
        ] {
            assert!(!general.subsection_visible(section), "{section}");
        }
        for tab in ["sync", "workspaces", "agents"] {
            assert!(
                extra_tab_search("spaces", tab, false, &[]).has_matches(),
                "{tab}"
            );
        }
        for tab in [
            "integrations",
            "openTargets",
            "projects",
            "connectors",
            "dictation",
            "voiceAgent",
            "updates",
        ] {
            assert!(
                !extra_tab_search("spaces", tab, false, &[]).has_matches(),
                "{tab}"
            );
        }
    }

    #[test]
    fn a_word_matches_from_its_start_as_a_plural_name_or_one_typo_off() {
        let finds =
            |query: &str, text: &str| SearchPattern::new(query).matches_with(text, false, &tr_text);
        assert!(finds("notif", "Notifications"));
        assert!(finds("notifcations", "Notifications"));
        assert!(finds("spaces", "Go to Space 1"));
        assert!(!SearchPattern::new("spaces").matches_with("empty sidebar space", true, &tr_text));
        assert!(!finds("spaces", "Workspaces"));
        assert!(!finds("spaces", "SpaceO"));
        assert!(!finds("theme", "Show them there"));
        assert!(finds("font family", "Font family for terminals"));
        assert!(!finds("font zebra", "Font family for terminals"));
        assert!(finds("+", "Cmd+K"));
    }

    #[test]
    fn a_rows_whole_name_names_its_page_and_passing_words_do_not() {
        use super::super::model::SettingsTabId;
        let pages = |query: &str| pages_with_row_named(query, |_, _, _| true);
        assert_eq!(pages(" Default agent "), vec![SettingsTabId::Agents]);
        assert_eq!(pages("chat zoom"), vec![SettingsTabId::Experience]);
        // A name the row had before its page was rebuilt.
        assert_eq!(pages("worktree command"), vec![SettingsTabId::Projects]);
        assert!(pages("default").is_empty());
        assert!(pages("").is_empty());
        assert!(pages_with_row_named("default agent", |_, _, _| false).is_empty());
    }
}

/// Show the same words that made a hidden row match, including loose prose matches.
pub(super) fn match_reason(query: &str, row: &SettingRowDef) -> String {
    if js_trim(query).is_empty() {
        return String::new();
    }
    let options: Vec<&str> = row
        .options
        .iter()
        .flat_map(|o| [o.label.as_str(), o.value.as_str()])
        .collect();
    let keywords: Vec<&str> = row.keywords.iter().map(String::as_str).collect();
    match_reason_with(
        query,
        &row.title,
        &row.subtitle,
        &options,
        &keywords,
        &tr_text,
    )
}
