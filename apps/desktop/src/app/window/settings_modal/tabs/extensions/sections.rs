//! The Extensions page's sections: Views (Arrange views), Built-in (`BuiltInExtensionGroups` of
//! tabs/extensions/built-in-cards.tsx (deleted 2026-10-01)), Extensions Store (`ExtensionsBrowserList` / `StoreTab` of
//! extensions-modal/), and Your views (`CustomViewCard`, `AddCustomViewCard` of
//! tabs/extensions/custom-view-cards.tsx (deleted 2026-10-01), sortable by drag).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonVariant, InfoIcon, ReorderOptions, RoomSide, SizedButtonSize, SizedButtonVariant, icon,
    is_long_value, reorder_handle, reorder_options, reorder_order, reorder_row, room_for,
    settings_button, settings_list_item, settings_section, settings_sized_button,
    settings_square_button, short_version, small_switch_control, tooltip_text,
};
use super::super::super::model::SettingsTabId;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{SettingsValues, post_store_message};
use super::ExtensionsTab;
use super::cards::{
    EXTENSION_LIST_COLUMNS, GridCardSpec, GridCell, add_view_card, card_grid, card_group,
    card_status, empty_state, extension_icon_tile, grid_card, tabler_tile,
};
use super::data::{
    InstalledExtension, OfficialExtension, custom_views, extension_view_scope_key, filter_store,
    is_official_enabled, is_version_newer, merged_view_order, move_id, normalize_custom_views,
    official_blocked_by, official_categories, official_extensions, official_icon,
    official_switch_value, official_view_scope_key, scope_projects_and_spaces, titlebar_view_order,
    view_order_items, view_scope, view_scope_description,
};
use super::place::{INSTALLED_PLACE_LINE, extension_place, open_button, place_row, view_place};
use super::still::CardList;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

const GHOSTEX_EXTENSIONS_REPO_URL: &str = "https://github.com/maddada/ghostex-extensions";

/// The Settings window's width under which Reinstall is only its icon, so the card's name has room.
const REINSTALL_LABEL_FROM: f32 = 640.0;

/// `SettingsSection plain` with `descriptionClassName='pb-2'`: the heading (and header actions)
/// over content laid straight on the page. `about` is behind the (i) after the title, and `standing` (a list that
/// couldn't be read) stands beside it. An empty `title` keeps only `standing` and the actions:
/// a tab's own section, which the tab above it already names (CDXC:Settings 2026-11-11 at
/// fields/row.rs `settings_section`).
pub(crate) fn plain_section(
    p: &SettingsPalette,
    title: impl Into<SharedString>,
    about: impl Into<SharedString>,
    standing: Option<AnyElement>,
    actions: Option<AnyElement>,
    body: AnyElement,
) -> AnyElement {
    let title = crate::app::window::native_modal_kit::tr_text(title);
    let about: SharedString = about.into();
    if title.is_empty() && standing.is_none() && actions.is_none() {
        return v_flex().w_full().child(body).into_any_element();
    }
    v_flex()
        .w_full()
        .gap(px(12.0))
        .child(
            h_flex()
                .w_full()
                .min_h(px(20.8))
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .px(px(2.0))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(4.0))
                        .when(!title.is_empty(), |heading| {
                            heading
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(16.0))
                                        .line_height(px(20.8))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(p.foreground))
                                        .child(title.clone()),
                                )
                                .when(!about.is_empty(), |heading| {
                                    heading.child(
                                        InfoIcon::new(
                                            p,
                                            SharedString::from(format!("{title}-about")),
                                            about,
                                        )
                                        .label(title),
                                    )
                                })
                        })
                        .children(standing.map(|standing| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.0))
                                .line_height(px(18.85))
                                .text_color(hsla(p.muted))
                                .child(standing)
                        })),
                )
                .children(actions.map(|actions| {
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(8.0))
                        .child(actions)
                })),
        )
        .child(body)
        .into_any_element()
}

/// The drag-to-reorder list of the custom view cards (fields/reorder.rs).
const CUSTOM_VIEW_LIST: &str = "custom-views";

/// The drag payload of a custom view card.
#[derive(Clone)]
pub(crate) struct CustomViewDrag {
    pub(crate) index: usize,
    pub(crate) title: SharedString,
    pub(crate) palette: SettingsPalette,
}

/// The chip that follows the pointer while a custom view card is dragged.
struct CustomViewDragView {
    title: SharedString,
    palette: SettingsPalette,
}

impl Render for CustomViewDragView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised_hover))
            .shadow_md()
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .text_color(hsla(p.foreground))
            .opacity(0.92)
            .child(self.title.clone())
    }
}

/// A card's switch with its Open button before it.
pub(super) fn with_open(open: Option<AnyElement>, control: AnyElement) -> AnyElement {
    h_flex()
        .items_center()
        .gap(px(10.0))
        .children(open)
        .child(control)
        .into_any_element()
}

impl ExtensionsTab {
    /// Views: the View order row with Arrange views.
    pub(crate) fn render_views_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let button = settings_button(
            p,
            "extensions-arrange-views",
            "Arrange views",
            Some("modals/settings/arrows-sort.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, window, cx| page.open_arrange(window, cx),
            cx,
        );
        let row = settings_list_item(p, None, None, "View order", None, Some(button));
        // On the Views tab the tab names it; a search lists every tab's sections, so it says Views.
        let title = if self.store.read(cx).is_searching() {
            "Views"
        } else {
            ""
        };
        settings_section(p, title, None, None, vec![row]).map(IntoElement::into_any_element)
    }

    /// `scopeControls.describe(key)`: the card's scope label while the view is narrowed.
    pub(crate) fn describe_scope(&self, key: &str, cx: &gpui::App) -> Option<SharedString> {
        let store = self.store.read(cx);
        let scope = view_scope(&store.values().value("viewScopes"), key);
        if scope.is_default() {
            return None;
        }
        let (projects, spaces) = scope_projects_and_spaces(store.hud());
        Some(view_scope_description(&scope, &projects, &spaces).into())
    }

    /// `scopeControls.edit(key, title)`.
    pub(crate) fn edit_scope(&mut self, key: String, title: String, cx: &mut Context<Self>) {
        let draft = view_scope(&self.store.read(cx).values().value("viewScopes"), &key);
        self.scope_editor = Some(super::ScopeEditorState { draft, key, title });
        self.scope_targets.open = false;
        self.scope_keep.open = false;
        cx.notify();
    }

    fn pencil_button(
        &self,
        p: &SettingsPalette,
        id: SharedString,
        disabled: bool,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_square_button(
            p,
            id,
            "modals/settings/pencil.svg",
            None,
            SizedButtonVariant::Ghost,
            24.0,
            None,
            disabled,
            None,
            on_click,
            cx,
        )
    }

    /// CDXC:Extensions 2026-09-24 DECISION:
    /// User: the built-in extensions are grouped by category, each category a labelled grid of cards. The Refresh action (component status for the Code editor) stays on the Built-in section header.
    ///
    /// CDXC:Extensions 2026-10-29 DECISION:
    /// User: "remove this extension from being shown in extensions store". The Chromium runtime (CEF) card and its "Shared runtime" group are gone from Built-in, from the filter bar's count and categories, and from Settings search; CEF installs from the first view that needs it (CDXC:CefRuntime 2026-09-28 in app/helpers/web_runtime.rs) and is managed from Settings > Integrations (tabs/integrations/web_runtime.rs).
    pub(crate) fn render_built_in_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = EXTENSION_LIST_COLUMNS;
        let values = self.store.read(cx).values();
        let status = self
            .store
            .read(cx)
            .host_payload("pluginSettingsStatus")
            .cloned();
        let mut groups: Vec<AnyElement> = Vec::new();
        let filter = self.page_filter(cx);
        if self.page_tab(cx) == super::page_tabs::PageTab::PanelsMenus
            && !self.store.read(cx).is_searching()
            && !filter.is_active()
        {
            groups.extend(self.rail_off_group(p, cx));
            let first = groups.is_empty();
            groups.extend(self.header_pins_group(p, first, cx));
        }
        // CDXC:Settings 2026-11-14 DECISION (AGENTS.md; Q3110, user: "fix all these too but make
        // sure ux makes sense after fix"; supersedes the greyed "Turn on X first" card): a card
        // whose required extension is off (for example, Bot automations without Bots)
        // is hidden. So that the only way to it stays where people look for it (its tab, or a
        // search for its name), the required extension's card takes its place there unless that
        // card already shows in the same list, and says what it unlocks.
        let listed: Vec<String> = official_categories()
            .iter()
            .filter(|category| self.category_shown(&category.id, cx))
            .flat_map(|category| {
                official_extensions()
                    .iter()
                    .filter(|extension| {
                        extension.category == category.id
                            && official_blocked_by(&values, extension).is_none()
                            && self.official_matches(extension, &filter, cx)
                    })
                    .map(|extension| extension.id.clone())
                    .collect::<Vec<_>>()
            })
            .collect();
        let mut stand_ins: Vec<String> = Vec::new();
        for category in official_categories() {
            if !self.category_shown(&category.id, cx) {
                continue;
            }
            let mut visible: Vec<&OfficialExtension> = Vec::new();
            for extension in official_extensions().iter().filter(|extension| {
                extension.category == category.id && self.official_matches(extension, &filter, cx)
            }) {
                match official_blocked_by(&values, extension) {
                    None => visible.push(extension),
                    Some(required) => {
                        if !listed.contains(&required.id)
                            && !stand_ins.contains(&required.id)
                            && self.show_official(&required.id, cx)
                        {
                            stand_ins.push(required.id.clone());
                            visible.push(required);
                        }
                    }
                }
            }
            if visible.is_empty() {
                continue;
            }
            let mut cells: Vec<GridCell> = Vec::new();
            for extension in &visible {
                cells.push(self.official_cell(
                    p,
                    extension,
                    &category.type_label,
                    &values,
                    status.as_ref(),
                    window,
                    cx,
                ));
            }
            let first = groups.is_empty();
            // A tab of one category (Built-in, Experimental) shows its tiles under the section
            // title alone; the group label would repeat it.
            let single =
                !self.store.read(cx).is_searching() && self.page_tab(cx).categories().len() == 1;
            groups.push(if single {
                card_grid(cells, None, columns)
            } else {
                card_group(
                    p,
                    category.label.clone(),
                    Some(visible.len()),
                    first,
                    card_grid(cells, None, columns),
                )
            });
        }
        let loading = self.plugin_status_loading;
        let refresh = settings_sized_button(
            p,
            "extensions-status-refresh",
            "Refresh",
            Some("modals/settings/refresh.svg"),
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Default,
            loading,
            Some("Component status is being checked.".into()),
            |page: &mut Self, _window, cx| page.request_plugin_status(cx),
            cx,
        );
        let (title, description) = if self.store.read(cx).is_searching() {
            ("Built-in", "Extensions Ghostex ships and maintains.")
        } else {
            match self.page_tab(cx) {
                super::page_tabs::PageTab::Views => (
                    "Built-in views",
                    "Views Ghostex ships: project websites, code and files, and planning.",
                ),
                // The tab above names and explains a tab's only section (`PageTab::about`).
                _ => ("", ""),
            }
        };
        plain_section(
            p,
            title,
            description,
            None,
            Some(refresh),
            v_flex().w_full().children(groups).into_any_element(),
        )
    }

    /// One built-in card with its scope editor under it: the Built-in, Views, Panels & menus and
    /// Experimental tabs and the On tab draw it the same way.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn official_cell(
        &mut self,
        p: &SettingsPalette,
        extension: &OfficialExtension,
        type_label: &str,
        values: &SettingsValues,
        status: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GridCell {
        let plugin = |id: &str| -> Option<Value> {
            status
                .and_then(|status| status["plugins"].as_array())
                .and_then(|plugins| plugins.iter().find(|plugin| plugin["id"] == id))
                .cloned()
        };
        let runtime = (extension.id == "code").then(|| plugin("code")).flatten();
        let scope_key = official_view_scope_key(&extension.id);
        let scoped = !extension.app_wide;
        let blocked = official_blocked_by(&values, extension);
        let editing = scoped
            && self
                .scope_editor
                .as_ref()
                .is_some_and(|editor| editor.key == scope_key);
        // The type ends the (i) tooltip of a view, a header button or a menu item. A
        // feature has none: "Feature · Every project" said the same thing on every card
        // (User, Q2036).
        let meta = if extension.placement == "sidebar" {
            "Sidebar".to_string()
        } else if extension.placement == "feature" {
            String::new()
        } else {
            type_label.to_string()
        };
        let enabled = is_official_enabled(&values, extension) && blocked.is_none();
        let settings_key = extension.settings_key.clone();
        let switch_extension = (*extension).clone();
        let title = extension.title.clone();
        let control = small_switch_control(
            p,
            SharedString::from(format!("official-{}-switch", extension.id)),
            title.clone(),
            enabled,
            blocked.is_some(),
            blocked.map(|blocked| {
                ghostex_i18n::tr_args("Turn on {title} first", &[("title", &blocked.title)]).into()
            }),
            move |page: &mut Self, next, _window, cx| {
                let store = page.store.clone();
                let key = settings_key.clone();
                let value = official_switch_value(&switch_extension, next);
                store.update(cx, |store, cx| store.update_setting(&key, json!(value), cx));
                crate::app::helpers::telemetry::record_gpui_built_in_extension_toggled_telemetry(
                    &switch_extension.id,
                    next,
                );
            },
            cx,
        );
        let (control, toggle) = control.into_row_parts();
        let mut actions: Vec<AnyElement> = Vec::new();
        // `OFFICIAL_EXTENSION_RUNTIME_IDS`: the Code editor's component can be reinstalled.
        if extension.id == "code" {
            let status = runtime.clone().unwrap_or(Value::Null);
            actions.push(self.reinstall_button(p, "code", &title, &status, window, cx));
        }
        if scoped {
            let key = scope_key.clone();
            let scope_title = title.clone();
            actions.push(self.pencil_button(
                p,
                SharedString::from(format!("official-{}-scope", extension.id)),
                false,
                move |page: &mut Self, _window, cx| {
                    page.edit_scope(key.clone(), scope_title.clone(), cx)
                },
                cx,
            ));
        }
        let runtime_meta = runtime
            .as_ref()
            .map(runtime_meta)
            .filter(|meta| !meta.is_empty());
        // The whole build id of a runtime whose version is one, in the info tooltip.
        let meta = match runtime
            .as_ref()
            .and_then(|runtime| runtime["version"].as_str())
            .filter(|version| is_long_value(version))
        {
            Some(version) if meta.is_empty() => {
                ghostex_i18n::tr_args("Version {version}", &[("version", &version)])
            }
            Some(version) => format!(
                "{meta} · {}",
                ghostex_i18n::tr_args("Version {version}", &[("version", version)])
            ),
            None => meta,
        };
        // While it is off, a card others need names them first (their cards hide until it is on).
        let unlocks: Vec<&str> = official_extensions()
            .iter()
            .filter(|other| other.requires_extension.as_deref() == Some(extension.id.as_str()))
            .map(|other| other.title.as_str())
            .collect();
        let description = if !enabled && !unlocks.is_empty() {
            format!(
                "{} {}",
                ghostex_i18n::tr_args(
                    "Needed for {names}.",
                    &[(
                        "names",
                        &crate::app::window::settings_modal::fields::and_list(&unlocks)
                    )]
                ),
                ghostex_i18n::tr(&extension.description)
            )
        } else {
            extension.description.clone()
        };
        let place = enabled
            .then(|| {
                extension_place(self, &extension.id, cx)
                    .or_else(|| (extension.placement == "view").then(|| view_place(&extension.id)))
            })
            .flatten();
        // The ⋯ menu's panels say in their description that they open from it.
        let extra = place
            .as_ref()
            .filter(|_| extension.placement != "titlebar-button")
            .map(|(_, line)| place_row(p, line));
        let open = place.map(|(message, _)| {
            open_button(p, format!("official-{}-open", extension.id), message, cx)
        });
        let card = grid_card(
            p,
            GridCardSpec {
                id: SharedString::from(format!("official-{}", extension.id)),
                icon: tabler_tile(p, official_icon(&extension.id), false),
                control: Some(with_open(open, control.into_any_element())),
                leading: None,
                title: extension.title.clone().into(),
                badge: extension.badge.clone().map(Into::into),
                description: description.into(),
                extra,
                scope_summary: scoped
                    .then(|| self.describe_scope(&scope_key, cx))
                    .flatten(),
                meta: meta.into(),
                status: runtime_meta.map(Into::into),
                actions,
                editing,
                enabled,
                dragging: false,
                source_url: None,
                open: None,
                toggle,
            },
        );
        let wide = scoped
            .then(|| self.render_scope_editor_for(p, &scope_key, window, cx))
            .flatten();
        GridCell { card, wide }
    }

    /// The Install / Reinstall button of the Code editor's runtime component.
    fn reinstall_button(
        &self,
        p: &SettingsPalette,
        plugin_id: &'static str,
        title: &str,
        runtime: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = runtime["status"].as_str();
        let busy =
            status.is_some_and(|status| !matches!(status, "installed" | "notInstalled" | "failed"));
        let available = runtime["canReinstall"].as_bool() == Some(true);
        let label = if status == Some("notInstalled") {
            "Install"
        } else {
            "Reinstall"
        };
        let reason: SharedString = if busy {
            ghostex_i18n::tr_args("{title} is being installed.", &[("title", &title)]).into()
        } else {
            "This build does not provide a reinstallable remote component.".into()
        };
        if f32::from(window.viewport_size().width) < REINSTALL_LABEL_FROM {
            return settings_square_button(
                p,
                SharedString::from(format!("official-{plugin_id}-reinstall")),
                "modals/settings/refresh.svg",
                None,
                SizedButtonVariant::Outline,
                24.0,
                Some(label.into()),
                busy || !available,
                Some(reason),
                move |page: &mut Self, _window, cx| page.reinstall_plugin(plugin_id, cx),
                cx,
            );
        }
        settings_sized_button(
            p,
            SharedString::from(format!("official-{plugin_id}-reinstall")),
            label,
            Some("modals/settings/refresh.svg"),
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Xs,
            busy || !available,
            Some(reason),
            move |page: &mut Self, _window, cx| page.reinstall_plugin(plugin_id, cx),
            cx,
        )
    }

    /// Extensions Store: the error banner, and the Installed and Available groups or, until they are
    /// read, their skeletons (still.rs).
    pub(crate) fn render_store_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted_link = p.foreground_alpha(0.9);
        let foreground = p.foreground;
        let link = h_flex()
            .id("extensions-repo-link")
            .items_center()
            .gap(px(2.0))
            .text_color(hsla(muted_link))
            .underline()
            .cursor_pointer()
            .hover(move |this| this.text_color(hsla(foreground)))
            .on_click(cx.listener(|page, _: &ClickEvent, _window, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "openExternalUrl", "url": GHOSTEX_EXTENSIONS_REPO_URL }),
                    cx,
                );
            }))
            .child("ghostex-extensions")
            .child(super::super::super::fields::settings_icon(
                "modals/settings/external-link.svg",
                12.0,
                muted_link,
            ));
        let about = [
            ghostex_i18n::tr("Extensions published to the\u{a0}"),
            "ghostex-extensions",
            ghostex_i18n::tr("\u{a0}repo. Reviewed and tested by @maddada."),
        ]
        .concat();
        let body = self.render_store_list(p, window, cx);
        let from_folder = self.install_from_folder_button(p, cx);
        // "Get more should be Community" (User, Q2041); on the Installed tab the section is
        // what you installed, with Install from folder… beside it.
        let installed_tab = !self.store.read(cx).is_searching()
            && self.page_tab(cx) == super::page_tabs::PageTab::Installed;
        if installed_tab {
            let unread = self.render_unread_line(p, cx);
            return plain_section(p, "", "", unread, Some(from_folder), body);
        }
        let title = if self.store.read(cx).is_searching() {
            "Installed and Community"
        } else {
            ""
        };
        let unread = self.render_unread_line(p, cx);
        let link = div().text_size(px(13.0)).child(link).into_any_element();
        plain_section(p, title, about, unread, Some(link), body)
    }

    fn try_again_button(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        settings_sized_button(
            p,
            "extensions-try-again",
            "Try again",
            Some("modals/settings/refresh.svg"),
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Xs,
            self.browser.reading_again(),
            None,
            |page: &mut Self, _window, cx| page.try_again(cx),
            cx,
        )
    }

    /// What went wrong with something that was pressed here.
    pub(super) fn render_error(&self, p: &SettingsPalette) -> Option<AnyElement> {
        let error = self.browser.error.as_ref()?;
        Some(error_banner(p, error.clone()))
    }

    /// Why the cards couldn't be read, in one line with Try again beside it; all of it in the
    /// tooltip. `None` while they could.
    pub(super) fn render_unread_line(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let error = self.browser.read_error()?.clone();
        let error = SharedString::from(crate::app::screenshot_mode::masked_string(error));
        let words = div()
            .id("extensions-unread")
            .min_w_0()
            .truncate()
            .text_color(hsla(p.destructive))
            .tooltip(tooltip_text(error.clone()))
            .child(tr_text(error));
        // Higher than a line of text, but the line doesn't get higher by it.
        let button = div()
            .flex_shrink_0()
            .my(px(-4.0))
            .child(self.try_again_button(p, cx));
        let line = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(8.0))
            .child(words)
            .child(button);
        Some(line.into_any_element())
    }

    /// The grey line `said` that stands above the cards anyway, and in its room why they couldn't
    /// be read again: that comes late and mustn't move them.
    pub(super) fn said_or_unread(
        &self,
        p: &SettingsPalette,
        said: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(unread) = self.render_unread_line(p, cx) else {
            return said;
        };
        let said = div().w_full().min_w_0().child(said).into_any_element();
        room_for(RoomSide::Start, Some(unread), vec![said]).into_any_element()
    }

    fn render_store_list(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut children: Vec<AnyElement> = Vec::new();
        children.extend(self.render_error(p));
        children.extend(self.render_download_failure(p, cx));
        children.push(self.render_store_tab(p, window, cx));
        v_flex()
            .w_full()
            .gap(px(12.0))
            .children(children)
            .into_any_element()
    }

    /// `StoreTab`: Installed, then Available. What isn't read yet has skeletons, and no count.
    fn render_store_tab(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = EXTENSION_LIST_COLUMNS;
        let filter = self.page_filter(cx);
        let (mut installed_matches, mut store_matches) = filter_store(
            &filter,
            self.browser.catalog_entries(),
            &self.browser.installed,
        );
        let installed_shown = self.tab_shown(super::page_tabs::PageTab::Installed, cx);
        if !installed_shown {
            installed_matches.clear();
        }
        let mut store_coming = Vec::new();
        if self.tab_shown(super::page_tabs::PageTab::Community, cx) {
            store_coming = self.cards_to_come(p, CardList::Community, None, cx);
        } else {
            store_matches.clear();
        }
        let mut installed_coming = Vec::new();
        let mut collab = None;
        if installed_shown {
            installed_coming = self.cards_to_come(p, CardList::Installed, None, cx);
            let first = installed_matches.is_empty() && installed_coming.is_empty();
            collab = self.render_collab_group(p, &filter, columns, first, cx);
        }
        let nothing_comes = installed_coming.is_empty() && store_coming.is_empty();
        if installed_matches.is_empty()
            && store_matches.is_empty()
            && collab.is_none()
            && nothing_comes
        {
            return empty_state(
                p,
                super::super::super::fields::icon::SEARCH,
                "No matching extensions",
                "Try a different search or clear one of the filters.",
                None,
            );
        }
        let mut groups: Vec<AnyElement> = Vec::new();
        if !installed_coming.is_empty() {
            let grid = card_grid(installed_coming, None, columns);
            groups.push(card_group(p, "Installed", None, true, grid));
        }
        if !installed_matches.is_empty() {
            let mut cells = Vec::new();
            for index in &installed_matches {
                let extension = self.browser.installed[*index].clone();
                let card = self.installed_card(p, &extension, cx);
                let key = extension_view_scope_key(&extension.id());
                let wide = self.render_scope_editor_for(p, &key, window, cx);
                cells.push(GridCell { card, wide });
            }
            groups.push(card_group(
                p,
                "Installed",
                Some(installed_matches.len()),
                true,
                card_grid(cells, None, columns),
            ));
        }
        groups.extend(collab);
        if !store_coming.is_empty() {
            let first = groups.is_empty();
            let grid = card_grid(store_coming, None, columns);
            groups.push(card_group(p, "Available", None, first, grid));
        }
        if !store_matches.is_empty() {
            let mut cells = Vec::new();
            for index in &store_matches {
                let entry = self.browser.catalog_entries()[*index].clone();
                cells.push(GridCell::card(self.store_card(p, &entry, cx)));
            }
            let first = groups.is_empty();
            groups.push(card_group(
                p,
                "Available",
                Some(store_matches.len()),
                first,
                card_grid(cells, None, columns),
            ));
        }
        v_flex().w_full().children(groups).into_any_element()
    }

    /// CDXC:Extensions 2026-09-18 DECISION:
    /// User: an installed extension gets the same Edit button and the same scope editor as a built-in view, so it can be limited to selected projects or spaces.
    /// `InstalledExtensionCard`.
    pub(super) fn installed_card(
        &mut self,
        p: &SettingsPalette,
        extension: &InstalledExtension,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = extension.id();
        let title = extension.title();
        let pending = self.browser.locked(&id);
        let key = extension_view_scope_key(&id);
        let icon_bytes = self.extension_icon(&id, &extension.icon(), cx);
        let has_source = self.has_transport(cx) && !extension.icon().is_empty();
        let mut actions = Vec::new();
        {
            let key = key.clone();
            let title = title.clone();
            actions.push(self.pencil_button(
                p,
                SharedString::from(format!("installed-{id}-scope")),
                pending,
                move |page: &mut Self, _window, cx| page.edit_scope(key.clone(), title.clone(), cx),
                cx,
            ));
        }
        {
            let id = id.clone();
            actions.push(settings_square_button(
                p,
                SharedString::from(format!("installed-{id}-remove")),
                icon::TRASH,
                None,
                SizedButtonVariant::Ghost,
                24.0,
                None,
                pending,
                None,
                move |page: &mut Self, _window, cx| page.uninstall_extension(id.clone(), cx),
                cx,
            ));
        }
        let control = {
            let id = id.clone();
            small_switch_control(
                p,
                SharedString::from(format!("installed-{id}-switch")),
                title.clone(),
                extension.enabled(),
                pending,
                None,
                move |page: &mut Self, next, _window, cx| {
                    page.set_extension_state(id.clone(), json!({ "enabled": next }), cx)
                },
                cx,
            )
        };
        let (control, toggle) = control.into_row_parts();
        let opens = extension.opens();
        let open = opens.then(|| {
            open_button(
                p,
                format!("installed-{id}-open"),
                json!({ "type": "launchExtension", "extensionId": id }),
                cx,
            )
        });
        let editing = self
            .scope_editor
            .as_ref()
            .is_some_and(|editor| editor.key == key);
        let open_id = id.clone();
        // CDXC:Extensions 2026-11-20 DECISION:
        // User: Settings > Extensions showed no sign that the installed Thread brief (0.2.0) had a newer catalog version (0.3.1). The Available group leaves out what is installed, and the installed card said nothing, so only the detail page could tell. The card now carries an "Update to vX" label after its title when the catalog's version is newer; the detail page keeps its Update button.
        let update_to = self
            .browser
            .catalog_entry(&id)
            .map(super::data::CatalogEntry::version)
            .filter(|version| update_available(version, &extension.version()));
        let is_new = self
            .browser
            .catalog_entry(&id)
            .is_some_and(super::data::CatalogEntry::is_new);
        grid_card(
            p,
            GridCardSpec {
                badge: update_to
                    .map(|version| {
                        SharedString::from(ghostex_i18n::tr_args(
                            "Update to v{version}",
                            &[("version", &version)],
                        ))
                    })
                    .or_else(|| is_new.then(|| SharedString::from("New"))),
                id: SharedString::from(format!("installed-{id}")),
                icon: extension_icon_tile(p, icon_bytes, has_source, false),
                control: Some(with_open(open, control.into_any_element())),
                leading: None,
                title: title.into(),
                description: extension.description().into(),
                extra: opens.then(|| place_row(p, INSTALLED_PLACE_LINE)),
                scope_summary: self.describe_scope(&key, cx),
                meta: [
                    extension.author(),
                    format!("v{}", extension.version()),
                    ghostex_i18n::tr(&extension.placement_label()).to_string(),
                ]
                .join(" · ")
                .into(),
                status: None,
                actions,
                editing,
                enabled: extension.enabled(),
                dragging: false,
                source_url: self
                    .browser
                    .catalog_entry(&id)
                    .and_then(|entry| entry.source_url()),
                open: Some(Box::new(cx.listener(
                    move |page, _: &ClickEvent, _window, cx| {
                        page.browser.selected_installed = Some(open_id.clone());
                        cx.notify();
                    },
                ))),
                toggle,
            },
        )
    }

    /// `StoreExtensionCard`.
    pub(super) fn store_card(
        &mut self,
        p: &SettingsPalette,
        entry: &super::data::CatalogEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = entry.name();
        let installed_version = self
            .browser
            .installed_extension(&name)
            .map(InstalledExtension::version);
        let installing = self.browser.pending.contains(&name);
        let icon_bytes = if installed_version.is_some() {
            self.extension_icon(&name, &entry.icon(), cx)
        } else {
            self.store_icon(&name, &entry.icon(), cx)
        };
        // An empty tile while the icon loads; the puzzle piece once it turns out to have none.
        let has_source = if installed_version.is_some() {
            self.has_transport(cx) && !entry.icon().is_empty()
        } else {
            self.store_icon_loading(&name)
        };
        let control = match &installed_version {
            Some(version) => card_status(
                p,
                if *version == entry.version() {
                    "Up to date".to_string()
                } else {
                    ghostex_i18n::tr_args("Installed v{version}", &[("version", &version)])
                },
            ),
            None => {
                // Its page has the reason and the button that installs the browser again.
                let blocked = self.install_needs_removed_browser(&name, cx);
                let name = name.clone();
                settings_sized_button(
                    p,
                    SharedString::from(format!("store-{name}-install")),
                    if installing {
                        "Installing…"
                    } else {
                        "Install"
                    },
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Xs,
                    installing || blocked,
                    blocked.then(|| {
                        SharedString::from(ghostex_i18n::tr(
                            super::data::NEEDS_BUILT_IN_BROWSER_REASON,
                        ))
                    }),
                    move |page: &mut Self, window, cx| page.open_consent(name.clone(), window, cx),
                    cx,
                )
            }
        };
        let mut meta = vec![entry.author(), format!("v{}", entry.version())];
        meta.extend(
            (entry.categories().into_iter().take(1))
                .map(|category| ghostex_i18n::tr(&category).to_string()),
        );
        let open_name = name.clone();
        grid_card(
            p,
            GridCardSpec {
                badge: entry.is_new().then(|| SharedString::from("New")),
                id: SharedString::from(format!("store-{name}")),
                icon: extension_icon_tile(p, icon_bytes, has_source, false),
                control: Some(control.into_any_element()),
                leading: None,
                title: entry.title().into(),
                description: entry.description().into(),
                extra: None,
                scope_summary: None,
                meta: meta.join(" · ").into(),
                status: None,
                actions: Vec::new(),
                editing: false,
                enabled: true,
                dragging: false,
                source_url: entry.source_url(),
                open: Some(Box::new(cx.listener(
                    move |page, _: &ClickEvent, _window, cx| {
                        page.select_store_entry(Some(open_name.clone()), cx);
                    },
                ))),
                toggle: None,
            },
        )
    }

    /// Your views: the templates, the sortable custom view cards with their editor, and Add view.
    pub(crate) fn render_custom_views_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = EXTENSION_LIST_COLUMNS;
        let filter = self.page_filter(cx);
        let filter_active = filter.is_active();
        let visible: Vec<super::data::CustomView> = self
            .ordered_custom_views(cx)
            .into_iter()
            .filter(|view| filter.matches(&view.filter_subject()))
            .collect();
        // `.extension-grid-card-sortable[data-dragging='true'] { opacity: 0.6 }`; the page is the
        // auto-scroll container (fields/reorder.rs).
        let scroll = self.store.update(cx, |store, _| {
            store.scroll_handle(SettingsTabId::Extensions)
        });
        reorder_options(
            self,
            CUSTOM_VIEW_LIST,
            ReorderOptions {
                lifted_opacity: 0.6,
                activation_distance: 0.0,
                scroll: Some(scroll),
                fill: true,
            },
        );
        let order = reorder_order(self, CUSTOM_VIEW_LIST, visible.len(), cx);
        let editing_id = self
            .view_editor
            .as_ref()
            .and_then(|editor| editor.id.clone());
        let mut cells: Vec<GridCell> = Vec::new();
        for (slot, index) in order.iter().copied().enumerate() {
            let view = visible[index].clone();
            let card = self.custom_view_card(p, &view, index, slot, !filter_active, false, cx);
            let wide = if editing_id.as_deref() == Some(view.id().as_str()) {
                Some(self.render_view_editor(p, window, cx))
            } else {
                None
            };
            cells.push(GridCell { card, wide });
        }
        let trailing = if self
            .view_editor
            .as_ref()
            .is_some_and(|editor| editor.id.is_none())
        {
            Some(self.render_view_editor(p, window, cx))
        } else {
            None
        };
        if trailing.is_none() && !filter_active && !self.choosing_template {
            cells.push(GridCell::card(add_view_card(
                p,
                |page: &mut Self, window, cx| page.start_choosing_template(window, cx),
                cx,
            )));
        }
        let mut body: Vec<AnyElement> = Vec::new();
        if self.choosing_template {
            body.push(
                div()
                    .w_full()
                    .pb(px(12.0))
                    .child(self.render_templates(p, window, cx))
                    .into_any_element(),
            );
        }
        body.push(card_grid(cells, trailing, columns));
        plain_section(
            p,
            "Your views",
            "Websites, project dev servers, and HTML reports. Add from a template or configure your own.",
            None,
            None,
            v_flex().w_full().children(body).into_any_element(),
        )
    }

    /// `CustomViewCard` without its reorder grip and row: the On tab shows it outside the
    /// sortable list.
    pub(super) fn custom_view_tile(
        &mut self,
        p: &SettingsPalette,
        view: &super::data::CustomView,
        leading: Option<AnyElement>,
        dragging: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = view.id();
        let name = view.name();
        let edit = {
            let view = view.clone();
            settings_square_button(
                p,
                SharedString::from(format!("custom-{id}-edit")),
                "modals/settings/pencil.svg",
                None,
                SizedButtonVariant::Ghost,
                24.0,
                None,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.view_editor = Some(super::view_editor::ViewEditorState::edit(&view));
                    cx.notify();
                },
                cx,
            )
        };
        let remove = {
            let id = id.clone();
            let name = name.clone();
            settings_square_button(
                p,
                SharedString::from(format!("custom-{id}-remove")),
                icon::TRASH,
                None,
                SizedButtonVariant::Ghost,
                24.0,
                Some(SharedString::from(ghostex_i18n::tr_args(
                    "Delete {name}",
                    &[("name", &name)],
                ))),
                false,
                None,
                move |page: &mut Self, window, cx| {
                    page.request_delete_view(id.clone(), name.to_string(), window, cx)
                },
                cx,
            )
        };
        let control = {
            let id = id.clone();
            small_switch_control(
                p,
                SharedString::from(format!("custom-{id}-switch")),
                name.clone(),
                view.enabled(),
                false,
                None,
                move |page: &mut Self, next, _window, cx| {
                    let values = page.store.read(cx).values();
                    let views: Vec<_> = custom_views(&values)
                        .into_iter()
                        .map(|mut candidate| {
                            if candidate.id() == id {
                                candidate.raw.insert("enabled".into(), json!(next));
                            }
                            candidate
                        })
                        .collect();
                    page.save_custom_views(&views, cx);
                },
                cx,
            )
        };
        let (control, toggle) = control.into_row_parts();
        grid_card(
            p,
            GridCardSpec {
                badge: None,
                id: SharedString::from(format!("custom-{id}")),
                icon: tabler_tile(p, "modals/settings/world.svg", false),
                control: Some(control.into_any_element()),
                leading,
                title: view.name().into(),
                description: view.description().into(),
                extra: None,
                scope_summary: None,
                meta: view.kind_label().into(),
                status: None,
                actions: vec![edit, remove],
                editing: self
                    .view_editor
                    .as_ref()
                    .is_some_and(|editor| editor.id.as_deref() == Some(id.as_str())),
                enabled: view.enabled(),
                dragging,
                source_url: None,
                open: None,
                toggle,
            },
        )
    }

    /// `CustomViewCard`.
    #[allow(clippy::too_many_arguments)]
    fn custom_view_card(
        &mut self,
        p: &SettingsPalette,
        view: &super::data::CustomView,
        index: usize,
        slot: usize,
        sortable: bool,
        dragging: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = view.id();
        let name = view.name();
        let grip = sortable.then(|| {
            let muted = p.muted;
            let hover = if p.light {
                gpui::rgb(0xf1f1f1)
            } else {
                css_fade(gpui::rgb(0x262626), 0.5)
            };
            let grip = div()
                .id(SharedString::from(format!("custom-{id}-grip")))
                .ml(px(-4.0))
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(MODAL_RADIUS_CONTROL))
                .hover(move |this| this.bg(hsla(hover)))
                .tooltip(tooltip_text(ghostex_i18n::tr_args(
                    "Reorder {name}",
                    &[("name", &name)],
                )))
                .child(super::super::super::fields::settings_icon(
                    icon::GRIP_VERTICAL,
                    12.0,
                    muted,
                ))
                .into_any_element();
            reorder_handle(p, CUSTOM_VIEW_LIST, index, name.clone(), grip)
        });
        let card = self.custom_view_tile(p, view, grip, dragging, cx);
        let row = div().w_full().flex().child(card).into_any_element();
        reorder_row(
            self,
            CUSTOM_VIEW_LIST,
            index,
            slot,
            row,
            |page: &mut Self, from, to, _window, cx| page.move_custom_view(from, to, cx),
            cx,
        )
    }

    /// `handleCustomViewDragEnd`: the custom views take their new order within the view order.
    fn move_custom_view(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let values = self.store.read(cx).values();
        let ordered = self.ordered_custom_views(cx);
        let ordered_ids: Vec<String> = ordered
            .iter()
            .map(|view| format!("extension:{}", view.id()))
            .collect();
        let reordered = move_id(&ordered_ids, from, to);
        let mut custom_index = 0;
        let ids: Vec<String> = view_order_items(&values, &self.browser.installed)
            .into_iter()
            .map(|item| {
                if ordered_ids.contains(&item.id) {
                    let id = reordered[custom_index].clone();
                    custom_index += 1;
                    id
                } else {
                    item.id
                }
            })
            .collect();
        let order = merged_view_order(ids, &titlebar_view_order(&values));
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.update_setting("titlebarViewOrder", order, cx)
        });
    }

    /// `updateCustomViews(customViews)`: saves the normalized list.
    pub(crate) fn save_custom_views(
        &mut self,
        views: &[super::data::CustomView],
        cx: &mut Context<Self>,
    ) {
        let normalized = normalize_custom_views(views);
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.update_setting("customViews", normalized, cx)
        });
    }
}

/// `runtimeMeta`: the component's status label, version and error.
fn runtime_meta(runtime: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(label) = runtime["statusLabel"]
        .as_str()
        .filter(|label| !label.is_empty())
    {
        parts.push(super::super::general::web_runtime::component_status(label).to_string());
    }
    // A build id (the VS Code view's code-server) shows as its version number or not at all; the
    // card's info tooltip has it whole (long_value.rs).
    if let Some(version) = runtime["version"].as_str().and_then(short_version) {
        parts.push(format!("v{version}"));
    }
    if let Some(error) = runtime["errorMessage"]
        .as_str()
        .filter(|error| !error.is_empty())
    {
        parts.push(error.to_string());
    }
    parts.join(" · ")
}

/// `ExtensionsErrorBanner`.
pub(crate) fn error_banner(p: &SettingsPalette, error: String) -> AnyElement {
    div()
        .w_full()
        .px(px(16.0))
        .py(px(10.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.modal.hairline))
        .bg(hsla(css_fade(p.destructive, 0.1)))
        .text_size(px(13.0))
        .line_height(px(18.57))
        .text_color(hsla(p.destructive))
        .child(crate::app::screenshot_mode::masked_string(error))
        .into_any_element()
}

/// Whether an update is available for an installed extension.
pub(crate) fn update_available(entry_version: &str, installed_version: &str) -> bool {
    is_version_newer(entry_version, installed_version)
}
