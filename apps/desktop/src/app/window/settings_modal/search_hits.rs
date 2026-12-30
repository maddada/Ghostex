//! Settings search results for what is hidden because an extension is off: while a search matches
//! the page or rows of a built-in extension that is off (Default Apps, Connectors, Cloud Boxes, the
//! Voice Agent's rows, ...) or of Collab while it is not installed (Shared Chats), one row per
//! extension shows in a fold below the results, with the button Settings > Extensions has for it.
//!
//! CDXC:Settings 2026-12-08 DECISION in packages/settings-catalog/src/built_in_extensions.rs
//! (`off_search_line`): one row per extension, not one per matching row; the rail and the pages
//! keep hiding what belongs to an extension that is off, so only this result row is new.
//! Spaces is a switch on Settings > Sidebar, which the search finds itself, so it has no row here.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/extensions/sections.rs
//! (`official_cell`, the switch this row's Turn on writes), tabs/extensions/collab_card.rs (the
//! Install this row's Install Collab asks gxserver for, with the owner's approval).
use std::time::Duration;
use web_time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

use super::super::native_modal_kit::*;
use super::catalog::{SettingRowDef, settings_catalog};
use super::fields::{SizedButtonSize, SizedButtonVariant, settings_sized_button, tooltip_text};
use super::model::SettingsTabId;
use super::palette::SettingsPalette;
use super::search::{extra_tab_search, section_search, title_matches};
use super::shell::GpuiSettingsModalWindow;
use super::store::{SettingsStore, refresh_collab_component, store_gxserver_rpc};
use ghostex_gx_protocol::cloud_box::setting_keys::PHONE_START_ENABLED;
use ghostex_settings_catalog::built_in_extensions as built_in;

/// How long an Install waits for the owner's approval before the row offers it again (the
/// Extensions card waits as long).
const APPROVAL_WAIT: Duration = Duration::from_secs(11 * 60);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// What a result row's button does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitAction {
    /// Flip the built-in switch without leaving the results.
    TurnOn {
        id: &'static str,
        page: Option<SettingsTabId>,
    },
    /// Install Collab (`/api/extensionComponents` `install`, which asks the owner to approve).
    InstallCollab,
}

/// One result row: an extension that is off whose page or rows match the search.
#[derive(Clone)]
pub(crate) struct HiddenSearchHit {
    pub(crate) title: String,
    /// The page's product-state label (`SettingsTabId::badge`), drawn beside the title.
    pub(crate) badge: Option<&'static str>,
    detail: Detail,
    icon: &'static str,
    pub(crate) action: HitAction,
}

#[derive(Default, Clone)]
struct Detail {
    key: String,
    title: String,
    reason: String,
}
impl Detail {
    fn row(query: &str, row: &SettingRowDef) -> Self {
        Self {
            key: row.key.clone(),
            title: ghostex_i18n::tr(&row.title).to_string(),
            reason: super::search::match_reason(query, row),
        }
    }
}

fn page_detail(query: &str, tab: SettingsTabId, search: &super::search::TabSearch) -> Detail {
    if let Some(page) = settings_catalog().extra_tab(tab.id()) {
        for section in &page.sections {
            let Some(found) = search.sections.get(&section.id) else {
                continue;
            };
            if let Some(row) = section
                .settings
                .iter()
                .find(|r| found.visible_keys.contains(&r.key))
            {
                return Detail::row(query, row);
            }
            if found.section_matches && title_matches(query, &section.title) {
                return Detail {
                    title: section.title.clone(),
                    ..Default::default()
                };
            }
        }
    }
    Detail {
        title: tab.title().into(),
        ..Default::default()
    }
}

/// How many off-extension cards show side by side before offering "Show N more".
const MAX_PREVIEW_HITS: usize = 2;

// CDXC:Settings 2026-12-20 DECISION: Q2051–Q2053. Keep loose matches, grouped in
// a single fold below results. Turning on reveals the result without switching pages.
// CDXC:Settings 2026-12-26 DECISION: User (Q9, Q15): keep the header expanded by default with
// "· off" (without "or missing"), show at most 2 extensions side by side by default, and
// place Show more/fewer beside Open Extensions right-aligned below the cards.
#[derive(Default)]
pub(crate) struct ExtensionResults {
    query: String,
    open: bool,
    user_toggled: bool,
    show_all: bool,
    activated: Vec<(usize, HiddenSearchHit)>,
}

impl ExtensionResults {
    fn sync(&mut self, query: &str, hits: &[HiddenSearchHit]) -> Vec<HiddenSearchHit> {
        if self.query != query {
            *self = Self {
                query: query.into(),
                open: !hits.is_empty(),
                user_toggled: false,
                show_all: false,
                activated: Vec::new(),
            };
        } else if !self.user_toggled && !hits.is_empty() {
            self.open = true;
        }
        let mut rows = hits.to_vec();
        self.activated.sort_by_key(|(index, _)| *index);
        if self.open {
            for (index, hit) in &self.activated {
                if !rows.iter().any(|r| r.action == hit.action) {
                    rows.insert((*index).min(rows.len()), hit.clone());
                }
            }
        }
        rows
    }
}
/// The Install Collab button's state while gxserver installs it or waits for the approval.
#[derive(Default)]
pub(crate) struct CollabInstallState {
    busy: bool,
    waiting_since: Option<Instant>,
    error: Option<String>,
}

/// The extensions that are off (or Collab, not installed) whose page or rows match the search,
/// in catalog order, Collab last.
pub(crate) fn hidden_search_hits(store: &SettingsStore) -> Vec<HiddenSearchHit> {
    if !store.is_searching() {
        return Vec::new();
    }
    let query = store.search_query().to_string();
    let read = |key: &str| Some(store.bool(key));
    let platform = ghostex_settings_catalog::Platform::current();
    // Rows hidden for another reason (another extension that is off, this platform) stay out.
    let hidden = &store.general_search().hidden_keys;
    let debugging_mode = store.bool("debuggingMode");
    let mut hits: Vec<HiddenSearchHit> = built_in::settings_gates(platform)
        .into_iter()
        .filter(|gate| {
            // Its own switch is a result already, on the page it is on.
            let listed = built_in::switch_page(gate.id)
                .and_then(SettingsTabId::from_id)
                .is_some_and(|tab| store.tab_search(tab).has_matches());
            !listed
                && !built_in::enabled_with(gate.id, read)
                && built_in::gate_open_with(gate.id, read)
        })
        .filter_map(|gate| {
            let others: Vec<&str> = hidden
                .iter()
                .copied()
                .filter(|key| !gate.keys.contains(key))
                .collect();
            let mut detail = None;
            let page = gate.pages.iter().find_map(|page| {
                let tab = SettingsTabId::from_id(page)?;
                let matches = if settings_catalog().extra_tab(page).is_some() {
                    let found = extra_tab_search(&query, page, debugging_mode, &others);
                    if found.has_matches() {
                        detail = Some(page_detail(&query, tab, &found));
                    }
                    found.has_matches()
                } else {
                    title_matches(&query, tab.title())
                };
                matches.then_some(tab)
            });
            let detail = match page {
                Some(tab) => detail.unwrap_or_else(|| Detail {
                    title: tab.title().into(),
                    ..Default::default()
                }),
                None => keys_match(&query, &gate.keys, &others)?,
            };
            let title = match page {
                Some(tab) => tab.title(),
                None => built_in::title(gate.id),
            };
            Some(HiddenSearchHit {
                title: title.to_string(),
                badge: page.and_then(SettingsTabId::badge).or_else(|| {
                    gate.pages
                        .iter()
                        .find_map(|page| SettingsTabId::from_id(page)?.badge())
                }),
                detail,
                icon: page
                    .map(SettingsTabId::icon)
                    .unwrap_or("modals/settings/puzzle.svg"),
                action: HitAction::TurnOn { id: gate.id, page },
            })
        })
        .collect();
    if !store.collab_installed() && store.tab_search(SettingsTabId::Collab).has_matches() {
        hits.push(HiddenSearchHit {
            title: SettingsTabId::Collab.title().to_string(),
            badge: SettingsTabId::Collab.badge(),
            detail: page_detail(
                &query,
                SettingsTabId::Collab,
                &store.tab_search(SettingsTabId::Collab),
            ),
            icon: SettingsTabId::Collab.icon(),
            action: HitAction::InstallCollab,
        });
    }
    hits
}

/// The row a search names that is hidden because agents in the terminal are (CDXC:Settings
/// 2026-12-28 in packages/settings-catalog/src/agents_in_terminal.rs): its name, for one line that
/// says why. `nothing_else` is a search without any other result; with others only a row the words
/// name counts, so an everyday word brings no line.
pub(crate) fn hidden_terminal_row(store: &SettingsStore, nothing_else: bool) -> Option<String> {
    use ghostex_settings_catalog::agents_in_terminal;
    if !store.is_searching()
        || agents_in_terminal::answer(Some(&store.string(agents_in_terminal::KEY)))
            .shows_agents_in_terminal()
    {
        return None;
    }
    let query = store.search_query();
    let hidden: Vec<&str> = store
        .general_search()
        .hidden_keys
        .iter()
        .copied()
        .filter(|key| !agents_in_terminal::ROW_KEYS.contains(key))
        .collect();
    let words = query.trim().to_lowercase();
    let names_it =
        |name: &str| name == words || (words.contains(' ') && name.contains(words.as_str()));
    let mut other = None;
    for key in agents_in_terminal::ROW_KEYS {
        let Some(found) = keys_match(query, &[*key], &hidden) else {
            continue;
        };
        if names_it(&found.title.to_lowercase()) {
            return Some(found.title);
        }
        // Found by the name it had before: the line says that one, the words the user knows.
        if let Some(name) = ghostex_settings_catalog::earlier_names(key)
            .iter()
            .find(|name| names_it(name))
        {
            let mut letters = name.chars();
            return letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect());
        }
        other.get_or_insert(found.title);
    }
    other.filter(|_| nothing_else)
}

/// First matching row among the extension’s keys, wherever they are listed.
fn keys_match(query: &str, keys: &[&str], hidden: &[&str]) -> Option<Detail> {
    let catalog = settings_catalog();
    let rows: Vec<SettingRowDef> = catalog
        .general_sections
        .iter()
        .chain(
            catalog
                .extra_tabs
                .iter()
                .flat_map(|tab| tab.sections.iter()),
        )
        .flat_map(|section| section.settings.iter())
        .filter(|row| keys.contains(&row.key.as_str()) && !hidden.contains(&row.key.as_str()))
        .cloned()
        .collect();
    let found = section_search(query, "", &rows);
    rows.iter()
        .find(|r| found.visible_keys.contains(&r.key))
        .map(|r| Detail::row(query, r))
}

impl GpuiSettingsModalWindow {
    /// The line for a search that names a row hidden with agents in the terminal, with a button
    /// to the one setting that shows it.
    pub(crate) fn render_hidden_terminal_row(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let name = self
            .store
            .read(cx)
            .cached_hidden_terminal_row()?
            .to_string();
        let open = settings_sized_button(
            p,
            "search-open-agents-in-terminal",
            "Open General",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |shell: &mut Self, _window, cx| {
                shell.store.update(cx, |store, cx| {
                    store.set_search_query(String::new(), cx);
                    store.set_active_tab(SettingsTabId::Experience, cx);
                });
            },
            cx,
        );
        Some(
            h_flex()
                .id("search-hidden-terminal-row")
                .w_full()
                .px(px(20.0))
                .py(px(12.0))
                .gap(px(12.0))
                .items_center()
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .text_color(hsla(p.foreground))
                                .child(name),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(hsla(p.muted))
                                .child(ghostex_i18n::tr(
                                    ghostex_settings_catalog::agents_in_terminal::SEARCH_LINE,
                                )),
                        ),
                )
                .child(open)
                .into_any_element(),
        )
    }

    /// The fold at the bottom of the results, or `None` when nothing hidden matches.
    pub(crate) fn render_hidden_search_hits(
        &mut self,
        p: &SettingsPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (hits, hidden_actions, on_extensions_tab) = {
            let store = self.store.read(cx);
            let hidden = store.cached_hidden_search_hits();
            let hits = self.extension_results.sync(store.search_query(), hidden);
            let hidden_actions: Vec<HitAction> = hidden.iter().map(|h| h.action).collect();
            (
                hits,
                hidden_actions,
                store.active_tab() == SettingsTabId::Extensions,
            )
        };
        if hits.is_empty() {
            return None;
        }
        let open = self.extension_results.open;
        let show_all = self.extension_results.show_all;
        let count = hits.len();
        let label = format!(
            "{count} {}{}",
            if count == 1 {
                ghostex_i18n::tr("match in extensions")
            } else {
                ghostex_i18n::tr("matches in extensions")
            },
            if hidden_actions.len() == count {
                format!(" · {}", ghostex_i18n::tr("off"))
            } else {
                String::new()
            }
        );
        let fold = h_flex()
            .id("extension-search-fold")
            .aria_label(SharedString::from(label.clone()))
            .aria_expanded(open)
            .w_full()
            .min_w_0()
            .px(px(14.))
            .py(px(9.))
            .rounded(px(7.))
            .bg(hsla(p.raised_hover))
            .cursor_pointer()
            .justify_between()
            .text_size(px(14.))
            .text_color(hsla(p.foreground))
            .child(label)
            .child(modal_icon(
                if open {
                    "modals/settings/chevron-up.svg"
                } else {
                    "modals/settings/chevron-down.svg"
                },
                16.,
                p.muted,
            ))
            .role(gpui::Role::Button)
            .on_press(cx, |shell, _, cx| {
                shell.extension_results.open = !shell.extension_results.open;
                shell.extension_results.user_toggled = true;
                shell.extension_results.show_all = false;
                shell.extension_results.activated.clear();
                cx.notify();
            });
        if !open {
            return Some(fold.into_any_element());
        }
        let active: Vec<_> = hits
            .iter()
            .map(|hit| !hidden_actions.contains(&hit.action))
            .collect();
        let component = self.store.read(cx).collab_component();
        // Not read yet counts as installable: gxserver answers the Install either way.
        let can_install = component.is_null() || component["canInstall"] == true;
        let working = matches!(
            component["phase"].as_str(),
            Some("downloading" | "installing")
        );
        let waiting = self
            .collab_install
            .waiting_since
            .is_some_and(|since| since.elapsed() < APPROVAL_WAIT);
        let visible_limit = if show_all { count } else { MAX_PREVIEW_HITS };
        let extra_count = count.saturating_sub(MAX_PREVIEW_HITS);
        let cards: Vec<AnyElement> = hits
            .into_iter()
            .enumerate()
            .take(visible_limit)
            .map(|(index, hit)| {
                let (id, label, disabled, reason, line) = match hit.action {
                    HitAction::TurnOn { id, page } => (
                        format!("settings-search-hit-{id}"),
                        "Turn on",
                        false,
                        None,
                        if page.is_some() {
                            "Off · Turn on to show in Settings".to_string()
                        } else {
                            "Off".to_string()
                        },
                    ),
                    HitAction::InstallCollab => {
                        let line = if let Some(error) = &self.collab_install.error {
                            error.clone()
                        } else if working {
                            "Installing Collab\u{2026}".to_string()
                        } else if waiting {
                            "Approve on this computer or your phone to install Collab.".to_string()
                        } else if can_install {
                            "Needs Ghostex Collab".to_string()
                        } else {
                            "Collab unavailable in this build".to_string()
                        };
                        (
                            "settings-search-hit-collab".to_string(),
                            if waiting || working {
                                "Waiting\u{2026}"
                            } else {
                                "Install Collab"
                            },
                            self.collab_install.busy || waiting || working || !can_install,
                            (!can_install).then(|| {
                                SharedString::from("This build of Ghostex has no Collab component.")
                            }),
                            line,
                        )
                    }
                };
                let action = hit.action;
                let enabled = active[index];
                let remembered = hit.clone();
                let line = if enabled {
                    format!(
                        "{} · {}",
                        ghostex_i18n::tr(&hit.title),
                        ghostex_i18n::tr(if action == HitAction::InstallCollab {
                            "Installed"
                        } else {
                            "On"
                        })
                    )
                } else if hit.detail.title == hit.title {
                    line
                } else {
                    format!(
                        "{} · {}",
                        ghostex_i18n::tr(&hit.detail.title),
                        ghostex_i18n::tr(&line)
                    )
                };
                let label = if enabled { "Undo" } else { label };
                let button = settings_sized_button(
                    p,
                    SharedString::from(id.clone()),
                    label,
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    disabled,
                    reason,
                    move |shell: &mut Self, _window, cx| {
                        shell
                            .extension_results
                            .activated
                            .retain(|(_, h)| h.action != action);
                        if !enabled {
                            shell
                                .extension_results
                                .activated
                                .push((index, remembered.clone()));
                        }
                        shell.run_hit_action(action, !enabled, cx)
                    },
                    cx,
                );
                let title_text = if enabled {
                    hit.detail.title.clone()
                } else {
                    ghostex_i18n::tr(&hit.title).to_string()
                };
                let match_reason = hit.detail.reason;
                h_flex()
                    .id(SharedString::from(format!("{id}-row")))
                    .flex_1()
                    .min_w_0()
                    .min_h(px(64.))
                    .px(px(14.0))
                    .py(px(10.0))
                    .gap(px(10.0))
                    .items_center()
                    .rounded(px(MODAL_RADIUS_SECTION))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.raised))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(modal_icon(hit.icon, 16., p.foreground).flex_shrink_0())
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(14.0))
                                            .line_height(px(20.0))
                                            .text_color(hsla(p.foreground))
                                            .child(title_text),
                                    )
                                    .when_some(hit.badge, |line, badge| {
                                        line.child(super::fields::title_badge(badge, p))
                                    }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id}-line")))
                                    .w_full()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .tooltip(tooltip_text(line.clone()))
                                    .text_size(px(13.0))
                                    .line_height(px(18.57))
                                    .text_color(hsla(p.muted))
                                    .child(ghostex_i18n::tr(&line).to_string()),
                            )
                            .when(!enabled && !match_reason.is_empty(), |this| {
                                this.child(
                                    div()
                                        .id(SharedString::from(format!("{id}-reason")))
                                        .w_full()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .tooltip(tooltip_text(match_reason.clone()))
                                        .text_size(px(12.5))
                                        .line_height(px(17.5))
                                        .text_color(hsla(p.muted))
                                        .child(match_reason),
                                )
                            }),
                    )
                    .when(enabled && hit.detail.key == PHONE_START_ENABLED, |this| {
                        let key = PHONE_START_ENABLED;
                        this.child(super::fields::switch_control(
                            p,
                            "search-phone-start",
                            "Start boxes from your phone",
                            self.store.read(cx).bool(key),
                            false,
                            None,
                            move |shell: &mut Self, value, _, cx| {
                                shell.store.update(cx, |store, cx| {
                                    store.update_setting(key, json!(value), cx)
                                })
                            },
                            cx,
                        ))
                    })
                    .when_some(
                        if enabled && hit.detail.key != PHONE_START_ENABLED {
                            match action {
                                HitAction::InstallCollab => Some(SettingsTabId::Collab),
                                HitAction::TurnOn { page, .. } => page,
                            }
                        } else {
                            None
                        },
                        |this, tab| {
                            this.child(settings_sized_button(
                                p,
                                SharedString::from(format!("{id}-open")),
                                "Open",
                                None,
                                None,
                                SizedButtonVariant::Outline,
                                SizedButtonSize::Sm,
                                false,
                                None,
                                move |shell: &mut Self, _, cx| {
                                    shell
                                        .store
                                        .update(cx, |store, cx| store.set_active_tab(tab, cx))
                                },
                                cx,
                            ))
                        },
                    )
                    .when(
                        action != HitAction::InstallCollab
                            || (!enabled && (can_install || working || waiting)),
                        |this| this.child(button),
                    )
                    .into_any_element()
            })
            .collect();
        let columns = if cards.len() == 1
            || super::tabs::extensions::cards::page_column_width(window) <= 560.0
        {
            1
        } else {
            MAX_PREVIEW_HITS
        };
        let mut grid_rows: Vec<AnyElement> = Vec::new();
        let mut iter = cards.into_iter().peekable();
        while iter.peek().is_some() {
            let mut row_cards: Vec<AnyElement> = Vec::new();
            for _ in 0..columns {
                let Some(card) = iter.next() else {
                    break;
                };
                row_cards.push(card);
            }
            let filler = columns - row_cards.len();
            grid_rows.push(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .gap(px(8.))
                    .children(row_cards)
                    .children((0..filler).map(|_| div().flex_1().min_w_0()))
                    .into_any_element(),
            );
        }
        let cards_body: AnyElement = if show_all && grid_rows.len() > 1 {
            v_flex()
                .id("settings-search-hidden-hits")
                .max_h(px(190.))
                .overflow_y_scroll()
                .w_full()
                .gap(px(8.))
                .children(grid_rows)
                .into_any_element()
        } else {
            v_flex()
                .id("settings-search-hidden-hits")
                .w_full()
                .gap(px(8.))
                .children(grid_rows)
                .into_any_element()
        };
        let open_extensions = (!on_extensions_tab).then(|| {
            settings_sized_button(
                p,
                "extension-search-open-extensions",
                "Open Extensions",
                Some(SettingsTabId::Extensions.icon()),
                None,
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                |shell: &mut Self, _window, cx| {
                    shell.store.update(cx, |store, cx| {
                        store.set_active_tab(SettingsTabId::Extensions, cx)
                    });
                },
                cx,
            )
        });
        let toggle_more = (extra_count > 0).then(|| {
            let text = if show_all {
                "Show fewer".to_string()
            } else {
                ghostex_i18n::tr_args("Show {count} more", &[("count", &extra_count.to_string())])
            };
            settings_sized_button(
                p,
                "extension-search-toggle-more",
                text,
                None,
                None,
                SizedButtonVariant::Ghost,
                SizedButtonSize::Sm,
                false,
                None,
                |shell: &mut Self, _window, cx| {
                    shell.extension_results.show_all = !shell.extension_results.show_all;
                    cx.notify();
                },
                cx,
            )
        });
        let footer = (open_extensions.is_some() || toggle_more.is_some()).then(|| {
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .children(toggle_more)
                .children(open_extensions)
        });
        Some(
            v_flex()
                .w_full()
                .gap(px(6.))
                .child(fold)
                .child(cards_body)
                .children(footer)
                .into_any_element(),
        )
    }

    fn run_hit_action(&mut self, action: HitAction, enable: bool, cx: &mut Context<Self>) {
        match action {
            HitAction::TurnOn { id, .. } => {
                self.store.update(cx, |store, cx| {
                    super::off_page::switch_built_in(store, id, enable, cx)
                });
            }
            HitAction::InstallCollab => self.install_collab(cx),
        }
    }

    /// Settings > Extensions' Collab Install: gxserver answers with the owner's approval request
    /// and installs Collab once they approve; the row reads the component until it is installed.
    fn install_collab(&mut self, cx: &mut Context<Self>) {
        if self.collab_install.busy {
            return;
        }
        self.collab_install.busy = true;
        self.collab_install.error = None;
        let shell = cx.entity().downgrade();
        store_gxserver_rpc(
            &self.store,
            "/api/extensionComponents",
            json!({ "op": "install", "name": "collab" }),
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = shell.update(cx, |shell, cx| {
                    shell.collab_install.busy = false;
                    match result {
                        Ok(_) => {}
                        Err(error) if error.to_lowercase().contains("approv") => {
                            shell.collab_install.waiting_since = Some(Instant::now());
                        }
                        Err(error) => shell.collab_install.error = Some(error),
                    }
                    refresh_collab_component(&shell.store, cx);
                    shell.follow_collab_install(cx);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Reads Collab's component every 2 seconds while its install waits or runs, so the page shows
    /// (and this row goes) as soon as it is installed.
    fn follow_collab_install(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |shell, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let going = shell
                    .update(cx, |shell, cx| {
                        let component = shell.store.read(cx).collab_component();
                        let working = matches!(
                            component["phase"].as_str(),
                            Some("downloading" | "installing")
                        );
                        let waiting = shell
                            .collab_install
                            .waiting_since
                            .is_some_and(|since| since.elapsed() < APPROVAL_WAIT);
                        if component["installed"] == true {
                            shell.collab_install.waiting_since = None;
                            cx.notify();
                            return false;
                        }
                        refresh_collab_component(&shell.store, cx);
                        cx.notify();
                        working || waiting
                    })
                    .unwrap_or(false);
                if !going {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_in_a_description_shows_its_words() {
        for (query, tab, title) in [
            (
                "default accounts",
                SettingsTabId::CloudBoxes,
                "Start boxes from your phone",
            ),
            ("default agent", SettingsTabId::Collab, "Guest messages"),
        ] {
            let found = extra_tab_search(query, tab.id(), false, &[]);
            let detail = page_detail(query, tab, &found);
            assert_eq!(detail.title, title);
            for word in query.split(' ') {
                assert!(
                    detail.reason.to_lowercase().contains(word),
                    "{}",
                    detail.reason
                );
            }
        }
    }

    #[test]
    fn hidden_keys_stay_hidden_and_direct_titles_need_no_excerpt() {
        let keys = [PHONE_START_ENABLED];
        assert!(keys_match("default accounts", &keys, &keys).is_none());
        assert!(
            keys_match("start boxes", &keys, &[])
                .unwrap()
                .reason
                .is_empty()
        );
    }

    #[test]
    fn enabled_result_keeps_its_slot_only_for_this_query() {
        let hit = HiddenSearchHit {
            title: "Cloud Boxes".into(),
            badge: None,
            detail: Detail::default(),
            icon: SettingsTabId::CloudBoxes.icon(),
            action: HitAction::TurnOn {
                id: "cloudBoxes",
                page: Some(SettingsTabId::CloudBoxes),
            },
        };
        let other = HiddenSearchHit {
            action: HitAction::InstallCollab,
            ..hit.clone()
        };
        let mut fold = ExtensionResults::default();
        fold.sync("default agent", &[]);
        assert!(!fold.open);
        fold.open = true;
        fold.activated.push((0, hit.clone()));
        assert_eq!(
            fold.sync("default agent", &[hit.clone(), other.clone()])
                .len(),
            2
        );
        let rows = fold.sync("default agent", &[other]);
        assert!(rows[0].action == hit.action);
        assert!(rows[1].action == HitAction::InstallCollab);
        assert!(fold.sync("other", &[]).is_empty());
        assert!(!fold.open);
    }
}
