//! Settings search results for what is hidden because an extension is off: while a search matches
//! the page or rows of a built-in extension that is off (Default Apps, Connectors, Cloud Boxes, the
//! Voice Agent's rows, ...) or of Collab while it is not installed (Shared Chats), one row per
//! extension shows under the search field, with the button Settings > Extensions has for it.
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
    StatefulInteractiveElement as _, Styled as _, div, px,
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
use ghostex_settings_catalog::built_in_extensions as built_in;

/// How long an Install waits for the owner's approval before the row offers it again (the
/// Extensions card waits as long).
const APPROVAL_WAIT: Duration = Duration::from_secs(11 * 60);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// What a result row's button does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HitAction {
    /// Turn built-in extension `id` on (its Settings > Extensions switch), then open `page`.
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
    pub(crate) line: String,
    pub(crate) action: HitAction,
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
            !built_in::enabled_with(gate.id, read) && built_in::gate_open_with(gate.id, read)
        })
        .filter_map(|gate| {
            let others: Vec<&str> = hidden
                .iter()
                .copied()
                .filter(|key| !gate.keys.contains(key))
                .collect();
            let page = gate.pages.iter().find_map(|page| {
                let tab = SettingsTabId::from_id(page)?;
                let matches = if settings_catalog().extra_tab(page).is_some() {
                    extra_tab_search(&query, page, debugging_mode, &others).has_matches()
                } else {
                    title_matches(&query, tab.title())
                };
                matches.then_some(tab)
            });
            let rows_match = page.is_none() && keys_match(&query, &gate.keys, &others);
            if page.is_none() && !rows_match {
                return None;
            }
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
                line: built_in::off_search_line(gate.id, page.is_some()),
                action: HitAction::TurnOn { id: gate.id, page },
            })
        })
        .collect();
    if !store.collab_installed() && store.tab_search(SettingsTabId::Collab).has_matches() {
        hits.push(HiddenSearchHit {
            title: SettingsTabId::Collab.title().to_string(),
            badge: SettingsTabId::Collab.badge(),
            line: "Shows once Ghostex Collab is installed.".to_string(),
            action: HitAction::InstallCollab,
        });
    }
    hits
}

/// Whether the search matches one of `keys`' rows, wherever they are listed.
fn keys_match(query: &str, keys: &[&str], hidden: &[&str]) -> bool {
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
    !rows.is_empty() && !section_search(query, "", &rows).visible_keys.is_empty()
}

impl GpuiSettingsModalWindow {
    /// The result rows under the search field, or `None` when nothing hidden matches.
    pub(crate) fn render_hidden_search_hits(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hits = self.store.read(cx).cached_hidden_search_hits();
        if hits.is_empty() {
            return None;
        }
        let hits = hits.to_vec();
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
        let rows: Vec<AnyElement> = hits
            .into_iter()
            .enumerate()
            .map(|(index, hit)| {
                let (id, label, disabled, reason, line) = match hit.action {
                    HitAction::TurnOn { id, .. } => (
                        format!("settings-search-hit-{id}"),
                        "Turn on",
                        false,
                        None,
                        hit.line,
                    ),
                    HitAction::InstallCollab => {
                        let line = if let Some(error) = &self.collab_install.error {
                            error.clone()
                        } else if working {
                            "Installing Collab\u{2026}".to_string()
                        } else if waiting {
                            "Approve on this computer or your phone to install Collab.".to_string()
                        } else {
                            hit.line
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
                    move |shell: &mut Self, _window, cx| shell.run_hit_action(action, cx),
                    cx,
                );
                h_flex()
                    .id(SharedString::from(format!("{id}-row")))
                    .w_full()
                    .min_w_0()
                    .px(px(14.0))
                    .py(px(10.0))
                    .gap(px(12.0))
                    .items_center()
                    .when(index > 0, |this| {
                        this.border_t_1().border_color(hsla(p.hairline))
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .line_height(px(20.0))
                                            .text_color(hsla(p.foreground))
                                            .child(ghostex_i18n::tr(&hit.title).to_string()),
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
                            ),
                    )
                    .child(button)
                    .into_any_element()
            })
            .collect();
        Some(
            v_flex()
                .id("settings-search-hidden-hits")
                .w_full()
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .overflow_hidden()
                .children(rows)
                .into_any_element(),
        )
    }

    fn run_hit_action(&mut self, action: HitAction, cx: &mut Context<Self>) {
        match action {
            HitAction::TurnOn { id, page } => {
                let Some((key, enables)) = built_in::switch_key(id) else {
                    return;
                };
                // What Settings > Extensions' switch writes (`official_switch_value`).
                self.store.update(cx, |store, cx| {
                    store.update_setting(key, json!(enables), cx);
                    if let Some(tab) = page {
                        store.set_active_tab(tab, cx);
                    }
                });
                crate::app::helpers::telemetry::record_gpui_built_in_extension_toggled_telemetry(
                    id, true,
                );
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
