//! An extension's page, drawn in place of the whole Extensions page
//! (extensions-modal/extension-detail.tsx (deleted 2026-10-01) and preferences-form.tsx (deleted 2026-10-01)): the header with Back, then
//! for an installed extension its placement, preferences, permissions, status (enabled, pinned,
//! author, version, update) and Uninstall; for a Store entry its screenshots, README, changelog,
//! details, permissions and Install. The install consent (install-consent.tsx (deleted 2026-10-01)) sits over either.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::RowControl;
use super::super::super::fields::{
    FieldStates, Off, SizedButtonSize, SizedButtonVariant, settings_icon, settings_select,
    settings_sized_button, settings_square_button, settings_text_input_with_disabled,
    small_switch_control, stock_segmented, switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;
use super::browser::{ScreenshotSlot, screenshot_urls};
use super::cards::{detail_group, extension_icon_tile, section_label};
use super::data::{
    CatalogEntry, InstalledExtension, Preference, capitalize, is_version_newer,
    missing_required_preferences, permission_description, permission_label, preference_string,
    preference_values, website_names, websites_description,
};
use super::place::{INSTALLED_PLACE_LINE, open_button};
use super::preferences_draft::PreferencesDraft;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value, json};

/// `lg:grid-cols-[minmax(0,1fr)_300px]` applies from the `lg` breakpoint (a 1024px window).
const LG_BREAKPOINT: f32 = 1024.0;

impl ExtensionsTab {
    pub(crate) fn render_detail(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut children: Vec<AnyElement> = Vec::new();
        children.extend(self.render_error(p));
        children.extend(self.render_download_failure(p, cx));
        if let Some(extension) = self.browser.selected_installed().cloned() {
            children.push(self.render_installed_detail(p, &extension, window, cx));
        } else if let Some(entry) = self.browser.selected_store().cloned() {
            children.push(self.render_store_detail(p, &entry, window, cx));
        }
        v_flex()
            .w_full()
            .gap(px(12.0))
            .children(children)
            .into_any_element()
    }

    /// `DetailHeader`.
    fn detail_header(
        &mut self,
        p: &SettingsPalette,
        icon: AnyElement,
        title: String,
        description: String,
        source_url: Option<String>,
        on_back: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = settings_square_button(
            p,
            "extension-detail-back",
            "modals/settings/arrow-left.svg",
            None,
            SizedButtonVariant::Ghost,
            28.0,
            None,
            false,
            None,
            on_back,
            cx,
        );
        let description = div()
            .child(crate::app::window::native_modal_kit::tr_text(description))
            .into_any_element();
        let description = self.said_or_unread(p, description, cx);
        h_flex()
            .w_full()
            .items_start()
            .gap(px(12.0))
            .child(back)
            .child(icon)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(16.0))
                                    .line_height(px(24.0))
                                    .text_color(hsla(p.foreground))
                                    .child(title),
                            )
                            .children(source_url.map(|url| {
                                super::cards::github_source_button(
                                    p,
                                    "extension-detail-github",
                                    url,
                                    16.0,
                                )
                            })),
                    )
                    .child(
                        div()
                            .mt(px(4.0))
                            .max_w(px(768.0))
                            .text_size(px(13.0))
                            .line_height(px(21.13))
                            .text_color(hsla(p.muted))
                            .child(description),
                    ),
            )
            .into_any_element()
    }

    /// The main column and the 300px aside, side by side from the `lg` breakpoint.
    fn detail_columns(
        &self,
        main: Vec<AnyElement>,
        aside: Vec<AnyElement>,
        aside_gap: f32,
        window: &Window,
    ) -> AnyElement {
        let wide = f32::from(window.viewport_size().width) >= LG_BREAKPOINT;
        let main = v_flex().flex_1().min_w_0().gap(px(24.0)).children(main);
        let aside = v_flex()
            .when(wide, |this| this.w(px(300.0)).flex_shrink_0())
            .when(!wide, |this| this.w_full())
            .gap(px(aside_gap))
            .children(aside);
        if wide {
            h_flex()
                .w_full()
                .items_start()
                .gap(px(24.0))
                .child(main)
                .child(aside)
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .gap(px(24.0))
                .child(main)
                .child(aside)
                .into_any_element()
        }
    }

    /// `DetailRow`: a label and a value.
    fn detail_row(p: &SettingsPalette, label: &str, value: String) -> AnyElement {
        h_flex()
            .w_full()
            .min_h(px(44.0))
            .px(px(16.0))
            .py(px(10.0))
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(hsla(p.foreground_alpha(0.9)))
                    .child(crate::app::window::native_modal_kit::tr_text(
                        label.to_string(),
                    )),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(hsla(p.muted))
                    .child(value),
            )
            .into_any_element()
    }

    /// A row with a title, a caption under it and a control on the right.
    fn detail_control_row(
        p: &SettingsPalette,
        leading: Option<AnyElement>,
        title: &str,
        caption: &str,
        control: impl Into<RowControl>,
    ) -> AnyElement {
        let control = control.into();
        h_flex()
            .id(SharedString::from(format!("detail-control-{title}")))
            .w_full()
            .min_h(px(56.0))
            .px(px(16.0))
            .py(px(12.0))
            .items_center()
            .justify_between()
            // A switch keeps its place beside the text; a wider control goes under it.
            .when(control.toggle.is_none(), |row| row.flex_wrap())
            .gap_x(px(16.0))
            .gap_y(px(8.0))
            .when_some(control.toggle, |row, press| {
                row.switch_row_press(switch_row_wash(p.foreground), false, press)
            })
            .child(
                h_flex()
                    .flex_1()
                    .flex_basis(px(150.0))
                    .min_w_0()
                    .items_start()
                    .gap(px(10.0))
                    .children(leading)
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .line_height(px(20.0))
                                    .text_color(hsla(p.foreground_alpha(0.9)))
                                    .child(crate::app::window::native_modal_kit::tr_text(
                                        title.to_string(),
                                    )),
                            )
                            .child(
                                div()
                                    .mt(px(2.0))
                                    .text_size(px(13.0))
                                    .line_height(px(18.57))
                                    .text_color(hsla(p.muted))
                                    .child(crate::app::window::native_modal_kit::tr_text(
                                        caption.to_string(),
                                    )),
                            ),
                    ),
            )
            .child(div().flex_shrink_0().child(control.element))
            .into_any_element()
    }

    /// `PermissionsList`.
    fn permissions_section(
        p: &SettingsPalette,
        permissions: &[String],
        websites: &[String],
    ) -> AnyElement {
        let mut labels: Vec<String> = permissions
            .iter()
            .map(|permission| permission_label(permission))
            .collect();
        if !websites.is_empty() {
            labels.push(ghostex_i18n::tr_args(
                "Connect to {websites}",
                &[("websites", &website_names(websites))],
            ));
        }
        let rows: Vec<AnyElement> = if labels.is_empty() {
            vec![
                h_flex()
                    .w_full()
                    .min_h(px(44.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .items_center()
                    .text_size(px(14.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("No additional permissions requested."))
                    .into_any_element(),
            ]
        } else {
            labels
                .into_iter()
                .map(|label| {
                    h_flex()
                        .w_full()
                        .min_h(px(40.0))
                        .px(px(16.0))
                        .py(px(10.0))
                        .items_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .size(px(6.0))
                                .rounded_full()
                                .bg(hsla(p.foreground_alpha(0.2))),
                        )
                        .child(
                            div()
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .text_color(hsla(p.muted))
                                .min_w_0()
                                .child(crate::app::window::native_modal_kit::tr_text(label)),
                        )
                        .into_any_element()
                })
                .collect()
        };
        v_flex()
            .w_full()
            .gap(px(10.0))
            .child(section_label(p, "Permissions"))
            .child(detail_group(p, rows))
            .into_any_element()
    }

    /// `InstalledExtensionDetail`.
    fn render_installed_detail(
        &mut self,
        p: &SettingsPalette,
        extension: &InstalledExtension,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = extension.id();
        let pending = self.browser.locked(&id);
        let outdated = self.browser.outdated();
        let icon_bytes = self.extension_icon(&id, &extension.icon(), cx);
        let has_source = self.has_transport(cx) && !extension.icon().is_empty();
        let header = self.detail_header(
            p,
            extension_icon_tile(p, icon_bytes, has_source, true),
            extension.title(),
            extension.description(),
            self.browser
                .catalog_entry(&id)
                .and_then(|entry| entry.source_url()),
            |page: &mut Self, _window, cx| {
                page.browser.selected_installed = None;
                page.preferences_draft = None;
                cx.notify();
            },
            cx,
        );
        let definitions = extension.preferences();
        // What the app remembers of an earlier visit has no values: they come with this one's list.
        let waits = self.browser.waits(cx);
        self.preferences_draft.take_if(|draft| draft.id != id);
        if !waits.locked() {
            let read = preference_values(&definitions, &extension.stored_preferences());
            match &mut self.preferences_draft {
                Some(draft) => draft.follow(read),
                None => self.preferences_draft = Some(PreferencesDraft::new(id.clone(), read)),
            }
        }
        let draft = self.preferences_draft.as_ref();
        let draft = draft.map_or_else(Map::new, |draft| draft.values().clone());
        let mut main: Vec<AnyElement> = Vec::new();
        if extension.is_terminal_pane() {
            let control = {
                let id = id.clone();
                stock_segmented(
                    p,
                    "extension-terminal-placement",
                    &[
                        ("splitRight".to_string(), "Split right".to_string()),
                        ("tab".to_string(), "New tab".to_string()),
                    ],
                    Some(extension.terminal_placement().as_str()),
                    outdated,
                    false,
                    move |page: &mut Self, value, _window, cx| {
                        page.set_extension_state(
                            id.clone(),
                            json!({ "terminalPlacement": value }),
                            cx,
                        )
                    },
                    cx,
                )
            };
            main.push(
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    .child(section_label(p, "Terminal placement"))
                    .child(detail_group(
                        p,
                        vec![Self::detail_control_row(
                            p,
                            None,
                            "Open location",
                            "Choose how its terminal pane opens.",
                            control,
                        )],
                    ))
                    .into_any_element(),
            );
        } else if !extension.placements().is_empty() {
            // A sidebar extension lists no placements: its own mode and the side panel are where
            // it opens, so it gets no empty picker.
            let options: Vec<(String, String)> = extension
                .placements()
                .into_iter()
                .map(|placement| {
                    let label = capitalize(&placement);
                    (placement, label)
                })
                .collect();
            let control = {
                let id = id.clone();
                stock_segmented(
                    p,
                    "extension-placement",
                    &options,
                    Some(extension.placement().as_str()),
                    outdated,
                    false,
                    move |page: &mut Self, value, _window, cx| {
                        page.set_extension_state(id.clone(), json!({ "placement": value }), cx)
                    },
                    cx,
                )
            };
            main.push(
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    .child(section_label(p, "Placement"))
                    .child(detail_group(
                        p,
                        vec![Self::detail_control_row(
                            p,
                            None,
                            "Open location",
                            "Choose where this extension opens.",
                            control,
                        )],
                    ))
                    .into_any_element(),
            );
        }
        if !definitions.is_empty() {
            let missing = if waits.locked() {
                extension.missing_preferences()
            } else {
                missing_required_preferences(&definitions, &draft)
            };
            let form = self.render_preferences_form(
                p,
                &id,
                &definitions,
                &draft,
                &missing,
                waits,
                window,
                cx,
            );
            let save = {
                let id = id.clone();
                settings_sized_button(
                    p,
                    "extension-save-preferences",
                    "Save preferences",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    waits.or(pending || !missing.is_empty()),
                    None,
                    move |page: &mut Self, _window, cx| {
                        let draft = page.preferences_draft.as_ref();
                        let draft = draft.filter(|draft| draft.id == id);
                        let values = draft.map_or_else(Map::new, |draft| draft.changed());
                        if values.is_empty() {
                            return;
                        }
                        page.set_extension_state(
                            id.clone(),
                            json!({ "preferences": Value::Object(values) }),
                            cx,
                        )
                    },
                    cx,
                )
            };
            main.push(
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    .child(section_label(p, "Preferences"))
                    .child(
                        v_flex()
                            .w_full()
                            .p(px(16.0))
                            .rounded(px(MODAL_RADIUS_SECTION))
                            .border_1()
                            .border_color(hsla(p.modal.hairline))
                            .bg(hsla(p.modal.panel))
                            .child(
                                div()
                                    .mb(px(16.0))
                                    .text_size(px(13.0))
                                    .line_height(px(18.57))
                                    .text_color(hsla(p.muted))
                                    .child(ghostex_i18n::tr(
                                        "Required preferences must be completed before first use.",
                                    )),
                            )
                            .child(form)
                            .child(div().mt(px(16.0)).flex().child(save)),
                    )
                    .into_any_element(),
            );
        }
        main.push(Self::permissions_section(
            p,
            &extension.granted_permissions(),
            &extension.granted_hosts(),
        ));
        let catalog_version = self.browser.catalog_entry(&id).map(CatalogEntry::version);
        let update_available = catalog_version
            .as_deref()
            .is_some_and(|version| is_version_newer(version, &extension.version()));
        let enabled_switch = {
            let id = id.clone();
            small_switch_control(
                p,
                "extension-detail-enabled",
                "Enabled",
                extension.enabled(),
                pending,
                None,
                move |page: &mut Self, next, _window, cx| {
                    page.set_extension_state(id.clone(), json!({ "enabled": next }), cx)
                },
                cx,
            )
        };
        let pinned_switch = {
            let id = id.clone();
            small_switch_control(
                p,
                "extension-detail-pinned",
                "Pinned",
                extension.pinned(),
                pending,
                None,
                move |page: &mut Self, next, _window, cx| {
                    page.set_extension_state(id.clone(), json!({ "pinned": next }), cx)
                },
                cx,
            )
        };
        let dot = div()
            .mt(px(6.0))
            .flex_shrink_0()
            .size(px(6.0))
            .rounded_full()
            .bg(hsla(if extension.enabled() {
                modal_rgba(0x34d399, 0.8)
            } else {
                p.foreground_alpha(0.2)
            }))
            .into_any_element();
        let pin = div()
            .mt(px(2.0))
            .flex_shrink_0()
            .child(settings_icon("modals/settings/pin.svg", 16.0, p.muted))
            .into_any_element();
        // A terminal pane has no view tab, so its page says where it opens from.
        let enabled_subtitle = if extension.is_sidebar() {
            // An extension that draws nothing (Work items) has no panel to claim.
            match (
                extension.declares_sidebar(),
                extension.declares_side_panel(),
            ) {
                (true, true) => "Shows its panel in the sidebar and the side panel.".to_string(),
                (true, false) => "Shows its panel in the sidebar.".to_string(),
                (false, true) => "Shows its panel in the side panel.".to_string(),
                (false, false) => {
                    "Turns it on. It adds nothing to the sidebar or side panel.".to_string()
                }
            }
        } else if extension.is_terminal_pane() {
            ghostex_i18n::tr_args(
                "Open it from its header icon while pinned, Quick Access (Open {title}), or Extensions in the rail's ⋯ menu.",
                &[("title", &extension.title())],
            )
        } else {
            "Available from its configured placement.".to_string()
        };
        let mut status_rows = vec![Self::detail_control_row(
            p,
            Some(dot),
            "Enabled",
            &enabled_subtitle,
            enabled_switch,
        )];
        if extension.opens() {
            let message = json!({ "type": "launchExtension", "extensionId": id });
            let open = open_button(p, "extension-detail-open", message, cx);
            status_rows.insert(
                0,
                Self::detail_control_row(p, None, "Open", INSTALLED_PLACE_LINE, open),
            );
        }
        // A sidebar extension has no header icon to pin.
        if !extension.is_sidebar() {
            status_rows.push(Self::detail_control_row(
                p,
                Some(pin),
                "Pinned",
                "Show its icon in the work area header.",
                pinned_switch,
            ));
        }
        // CDXC:Extensions 2026-11-14 WHY:
        // The coordinator's phase 2 brief: Settings > Extensions turns a sidebar extension's own mode and its Projects-list sections on or off, each only when its manifest has one. They depend on Enabled, so they show only while it is on (CDXC:Settings 2026-11-14, dependent rows hidden while their parent is off).
        if extension.is_sidebar() && extension.enabled() {
            let switches = [
                (
                    extension.declares_sidebar_mode(),
                    "Sidebar mode",
                    "A button in the sidebar's top row that shows its panel instead of your projects.",
                    "extension-detail-sidebar-mode",
                    "sidebarModeHidden",
                    extension.sidebar_mode_hidden(),
                ),
                (
                    extension.declares_sidebar_sections(),
                    "Sections in Projects",
                    "Its sections above or below your projects.",
                    "extension-detail-sidebar-sections",
                    "sidebarSectionsHidden",
                    extension.sidebar_sections_hidden(),
                ),
            ];
            for (declared, title, caption, element_id, key, hidden) in switches {
                if !declared {
                    continue;
                }
                let id = id.clone();
                let switch = small_switch_control(
                    p,
                    element_id,
                    title,
                    !hidden,
                    pending,
                    None,
                    move |page: &mut Self, next, _window, cx| {
                        page.set_extension_state(id.clone(), json!({ key: !next }), cx)
                    },
                    cx,
                );
                status_rows.push(Self::detail_control_row(p, None, title, caption, switch));
            }
        }
        status_rows.push(Self::detail_row(p, "Author", extension.author()));
        status_rows.push(Self::detail_row(
            p,
            "Installed version",
            format!("v{}", extension.version()),
        ));
        if update_available {
            let name = id.clone();
            status_rows.push(
                div()
                    .w_full()
                    .p(px(12.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .child(settings_sized_button(
                                p,
                                "extension-detail-update",
                                ghostex_i18n::tr_args(
                                    "Update to v{version}",
                                    &[("version", &catalog_version.clone().unwrap_or_default())],
                                ),
                                None,
                                None,
                                SizedButtonVariant::Outline,
                                SizedButtonSize::Sm,
                                pending,
                                None,
                                // An update can ask for more than the installed version did, so it
                                // goes through the same consent as an install.
                                move |page: &mut Self, window, cx| {
                                    page.open_consent(name.clone(), window, cx)
                                },
                                cx,
                            )),
                    )
                    .into_any_element(),
            );
        }
        let uninstall = {
            let id = id.clone();
            settings_sized_button(
                p,
                "extension-detail-uninstall",
                "Uninstall",
                Some(super::super::super::fields::icon::TRASH),
                None,
                SizedButtonVariant::Destructive,
                SizedButtonSize::Sm,
                pending,
                None,
                move |page: &mut Self, _window, cx| page.uninstall_extension(id.clone(), cx),
                cx,
            )
        };
        let aside = vec![
            section_label(p, "Status"),
            detail_group(p, status_rows),
            div().mt(px(8.0)).flex().child(uninstall).into_any_element(),
        ];
        let columns = self.detail_columns(main, aside, 10.0, window);
        v_flex()
            .w_full()
            .gap(px(24.0))
            .child(header)
            .child(columns)
            .into_any_element()
    }

    /// `PreferencesForm`. While it `waits` for its values it is dimmed and takes no input.
    #[allow(clippy::too_many_arguments)]
    fn render_preferences_form(
        &mut self,
        p: &SettingsPalette,
        extension_id: &str,
        definitions: &[Preference],
        values: &Map<String, Value>,
        missing: &[String],
        waits: Off,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut fields: Vec<AnyElement> = Vec::new();
        for definition in definitions {
            let invalid = missing.contains(&definition.name);
            let name = definition.name.clone();
            let value = values
                .get(&definition.name)
                .cloned()
                .or_else(|| definition.default.clone())
                .unwrap_or_else(|| {
                    if definition.kind == "checkbox" {
                        json!(false)
                    } else {
                        json!("")
                    }
                });
            let control = match definition.kind.as_str() {
                "checkbox" => {
                    let name = name.clone();
                    switch_control(
                        p,
                        SharedString::from(format!("preference-{extension_id}-{name}")),
                        definition.title.clone(),
                        value.as_bool() == Some(true),
                        waits,
                        None,
                        move |page: &mut Self, next, _window, cx| {
                            page.set_preference(&name, json!(next), cx)
                        },
                        cx,
                    )
                    .into_any_element()
                }
                "dropdown" => {
                    let options: Vec<SettingOption> = definition
                        .options
                        .iter()
                        .map(|(title, value)| SettingOption {
                            label: title.clone(),
                            value: value.clone(),
                        })
                        .collect();
                    let name = name.clone();
                    settings_select(
                        self,
                        p,
                        SharedString::from(format!(
                            "preference-{extension_id}-{}",
                            definition.name
                        )),
                        &options,
                        &preference_string(Some(&value)),
                        None,
                        waits,
                        None,
                        move |page: &mut Self, next, _window, cx| {
                            page.set_preference(&name, json!(next), cx)
                        },
                        window,
                        cx,
                    )
                }
                _ => {
                    let placeholder =
                        definition
                            .placeholder
                            .clone()
                            .or_else(|| match definition.kind.as_str() {
                                "file" => Some("Choose or enter a file path".to_string()),
                                "directory" => Some("Choose or enter a directory path".to_string()),
                                _ => None,
                            });
                    let field_id = SharedString::from(format!(
                        "preference-{extension_id}-{}",
                        definition.name
                    ));
                    let input = FieldStates::text_state(
                        self,
                        &field_id,
                        &preference_string(Some(&value)),
                        placeholder.as_deref(),
                        move |page: &mut Self, text, _window, cx| {
                            page.set_preference(&name, json!(text), cx)
                        },
                        window,
                        cx,
                    );
                    super::super::accounts::widgets::sync_masked(
                        &mut self.masked_inputs,
                        &field_id,
                        &input,
                        definition.kind == "password",
                        window,
                        cx,
                    );
                    let input = settings_text_input_with_disabled(
                        p, &input, None, false, waits, window, cx,
                    );
                    div()
                        .w_full()
                        .flex()
                        .when(waits.dimmed(), |this| this.opacity(0.5))
                        .child(input)
                        .into_any_element()
                }
            };
            let label = h_flex()
                .gap(px(2.0))
                .text_size(px(13.0))
                .line_height(px(18.57))
                .text_color(hsla(if invalid { p.destructive } else { p.muted }))
                .child(definition.title.clone())
                .when(definition.required, |this| this.child("*"));
            fields.push(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(label)
                    .when(!definition.description.is_empty(), |this| {
                        this.child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(18.85))
                                .text_color(hsla(p.muted))
                                .child(definition.description.clone()),
                        )
                    })
                    .child(div().w_full().flex().child(control))
                    .when(invalid, |this| {
                        this.child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(18.57))
                                .text_color(hsla(p.destructive))
                                .child(ghostex_i18n::tr_args(
                                    "{title} is required.",
                                    &[("title", &definition.title)],
                                )),
                        )
                    })
                    .into_any_element(),
            );
        }
        v_flex()
            .w_full()
            .gap(px(16.0))
            .children(fields)
            .into_any_element()
    }

    fn set_preference(&mut self, name: &str, value: Value, cx: &mut Context<Self>) {
        // A field that is only filled anew says so too.
        if !self.browser.fresh {
            return;
        }
        if let Some(draft) = self.preferences_draft.as_mut() {
            draft.set(name, value);
            cx.notify();
        }
    }

    /// `StoreExtensionDetail`.
    fn render_store_detail(
        &mut self,
        p: &SettingsPalette,
        entry: &CatalogEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = entry.name();
        let installed_version = self
            .browser
            .installed_extension(&name)
            .map(InstalledExtension::version);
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
        let header = self.detail_header(
            p,
            extension_icon_tile(p, icon_bytes, has_source, true),
            entry.title(),
            entry.description(),
            entry.source_url(),
            |page: &mut Self, _window, cx| page.select_store_entry(None, cx),
            cx,
        );
        let update_available = installed_version
            .as_deref()
            .is_some_and(|installed| is_version_newer(&entry.version(), installed));
        let action_label = if update_available {
            ghostex_i18n::tr_args("Update to v{version}", &[("version", &entry.version())])
        } else if installed_version.is_some() {
            "Installed".to_string()
        } else {
            "Install".to_string()
        };
        let mut main: Vec<AnyElement> = Vec::new();
        let urls = screenshot_urls(&self.browser, entry);
        let mut shots: Vec<AnyElement> = Vec::new();
        for url in &urls {
            if let ScreenshotSlot::Ready(image, width, height) = self.screenshot(url, cx) {
                let shown_width = if height > 0.0 {
                    176.0 * width / height
                } else {
                    176.0
                };
                shots.push(
                    img(image)
                        .flex_shrink_0()
                        .h(px(176.0))
                        .w(px(shown_width))
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(p.modal.hairline))
                        .bg(hsla(p.modal.raised))
                        .into_any_element(),
                );
            }
        }
        // Only screenshots that loaded are drawn: while none has (none listed, still loading, or
        // every one failed) there is no strip at all, never an empty framed bar.
        if !shots.is_empty() {
            let scroll = self.browser.screenshots_scroll.clone();
            main.push(
                div()
                    .relative()
                    .w_full()
                    .child(
                        h_flex()
                            .id("extension-screenshots")
                            .w_full()
                            .gap(px(12.0))
                            .p(px(12.0))
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&scroll)
                            .rounded(px(MODAL_RADIUS_SECTION))
                            .border_1()
                            .border_color(hsla(p.modal.hairline))
                            .bg(hsla(p.modal.panel))
                            .children(shots),
                    )
                    .child(strip_wheel_layer(&scroll, &self.browser.screenshots_wheel))
                    .into_any_element(),
            );
        }
        let readme: AnyElement = if self.browser.loading_content {
            markdown_group(
                p,
                div()
                    .text_size(px(14.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("Loading extension details…"))
                    .into_any_element(),
            )
        } else if let Some(markdown) = self.browser.readme.clone() {
            markdown_view(
                p,
                SharedString::from(format!("extension-readme-{name}")),
                markdown,
            )
        } else {
            markdown_group(
                p,
                div()
                    .text_size(px(14.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("Extension README could not be loaded."))
                    .into_any_element(),
            )
        };
        main.push(
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(section_label(
                    p,
                    ghostex_i18n::tr_args("About {title}", &[("title", &entry.title())]),
                ))
                .child(readme)
                .into_any_element(),
        );
        if let Some(changelog) = self.browser.changelog.clone() {
            main.push(
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    .child(section_label(p, "Changelog"))
                    .child(markdown_view(
                        p,
                        SharedString::from(format!("extension-changelog-{name}")),
                        changelog,
                    ))
                    .into_any_element(),
            );
        }
        let blocked = self.install_needs_removed_browser(&name, cx);
        let install = {
            let name = name.clone();
            settings_sized_button(
                p,
                "extension-store-install",
                action_label,
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                (installed_version.is_some() && !update_available) || blocked,
                None,
                move |page: &mut Self, window, cx| page.open_consent(name.clone(), window, cx),
                cx,
            )
        };
        // The extension draws web views and the user uninstalled the built-in browser: one line
        // why, and the button that installs the browser again (CDXC:CefRuntime 2026-12-08 in
        // app/helpers/web_runtime_removed.rs).
        let browser_needed = blocked.then(|| {
            v_flex()
                .w_full()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr(super::data::NEEDS_BUILT_IN_BROWSER_REASON)),
                )
                .child(div().flex().child(settings_sized_button(
                    p,
                    "extension-store-install-browser",
                    "Install built-in browser",
                    Some("modals/settings/download.svg"),
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    |page: &mut Self, _window, cx| page.install_built_in_browser(cx),
                    cx,
                )))
                .into_any_element()
        });
        let mut aside = vec![
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(section_label(p, "Details"))
                .child(detail_group(
                    p,
                    vec![
                        Self::detail_row(p, "Author", entry.author()),
                        Self::detail_row(p, "Version", format!("v{}", entry.version())),
                    ],
                ))
                .into_any_element(),
            Self::permissions_section(p, &entry.permissions(), &entry.allowed_hosts()),
            div().flex().child(install).into_any_element(),
        ];
        aside.extend(browser_needed);
        let columns = self.detail_columns(main, aside, 24.0, window);
        v_flex()
            .w_full()
            .gap(px(24.0))
            .child(header)
            .child(columns)
            .into_any_element()
    }

    /// `InstallConsentDialog`.
    pub(crate) fn render_consent(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entry = self.browser.consent_entry()?.clone();
        let name = entry.name();
        let installing = self.browser.pending.contains(&name);
        let permissions = entry.permissions();
        let background_process = entry.runs_background_process();
        let remote_url = entry.remote_url();
        let m = p.modal;
        let item = |glyph: &'static str, title: String, description: String| -> AnyElement {
            h_flex()
                .w_full()
                .items_start()
                .gap(px(12.0))
                .p(px(12.0))
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(m.hairline))
                .bg(hsla(m.panel))
                .text_size(px(13.0))
                .child(
                    div()
                        .mt(px(2.0))
                        .flex_shrink_0()
                        .child(settings_icon(glyph, 24.0, m.muted)),
                )
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .text_color(hsla(m.foreground))
                                .child(title),
                        )
                        .child(
                            div()
                                .mt(px(2.0))
                                .text_size(px(13.0))
                                .line_height(px(20.0))
                                .text_color(hsla(m.muted))
                                .child(description),
                        ),
                )
                .into_any_element()
        };
        let websites = entry.allowed_hosts();
        let body: AnyElement = if permissions.is_empty()
            && websites.is_empty()
            && !background_process
            && remote_url.is_none()
        {
            div()
                .text_size(px(13.0))
                .text_color(hsla(m.muted))
                .child(ghostex_i18n::tr(
                    "This extension does not request additional permissions.",
                ))
                .into_any_element()
        } else {
            let mut items: Vec<AnyElement> = permissions
                .iter()
                .map(|permission| {
                    item(
                        "modals/settings/shield-check.svg",
                        permission_label(permission),
                        permission_description(permission).to_string(),
                    )
                })
                .collect();
            if !websites.is_empty() {
                items.push(item(
                    "modals/settings/shield-check.svg",
                    ghostex_i18n::tr("Connect to websites").to_string(),
                    websites_description(&websites),
                ));
            }
            if background_process {
                items.push(item(
                    super::super::super::fields::icon::ALERT_TRIANGLE,
                    "Runs a background process".into(),
                    "Server extensions run outside a sandbox. Open-source review remains the primary trust boundary.".into(),
                ));
            }
            if let Some(url) = remote_url {
                items.push(item(
                    super::super::super::fields::icon::ALERT_TRIANGLE,
                    "Loads a remote website".into(),
                    ghostex_i18n::tr_args("This extension opens {url} directly. The page runs outside Ghostex and cannot use the extension bridge, but it sees whatever you type into it.", &[("url", &url)]),
                ));
            }
            super::folder_install::consent_list("extension-consent-list", items)
        };
        // An extension that ships an agent skill asks whether to install it too, unless an earlier
        // install already did (an update refreshes that one).
        let skill = entry
            .skill_name()
            .filter(|_| {
                !self.browser.installed.iter().any(|extension| {
                    extension.id() == name && extension.skill_installed().is_some()
                })
            })
            .map(|skill| {
                super::folder_install::skill_choice(
                    p,
                    "extension-consent-skill",
                    &skill,
                    self.browser.consent_skill,
                    |page: &mut Self, checked, _window, cx| {
                        page.browser.consent_skill = checked;
                        cx.notify();
                    },
                    cx,
                )
            });
        let cancel = modal_action_button(
            &m,
            "extension-consent-cancel",
            "Cancel",
            None,
            ModalButtonTone::Neutral,
            installing,
            |page: &mut Self, _window, cx| {
                page.browser.consent = None;
                cx.notify();
            },
            cx,
        );
        let updating = self
            .browser
            .installed
            .iter()
            .any(|extension| extension.id() == name);
        let confirm = {
            let name = name.clone();
            modal_action_button(
                &m,
                "extension-consent-install",
                match (installing, updating) {
                    (true, true) => "Updating…",
                    (true, false) => "Installing…",
                    (false, true) => "Update",
                    (false, false) => "Install",
                },
                None,
                ModalButtonTone::Neutral,
                installing,
                move |page: &mut Self, _window, cx| page.install_extension(name.clone(), cx),
                cx,
            )
        };
        let focus = self.consent_focus.clone();
        let sheet = super::super::super::fields::settings_dialog_surface(p, v_flex())
            .id("extension-consent")
            .track_focus(&focus)
            .occlude()
            .w(px(520.0))
            .max_w(window.viewport_size().width - px(32.0))
            .max_h(window.viewport_size().height - px(32.0))
            .p(px(MODAL_WINDOW_PADDING))
            .gap(px(MODAL_SECTION_GAP))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(m.foreground))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(
                cx.listener(move |page, event: &gpui::KeyDownEvent, _window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        let installing = page
                            .browser
                            .consent
                            .as_ref()
                            .is_some_and(|name| page.browser.pending.contains(name));
                        if !installing {
                            page.browser.consent = None;
                            cx.notify();
                        }
                    }
                }),
            )
            .child(modal_header(
                &m,
                ghostex_i18n::tr_args("Install {title}?", &[("title", &entry.title())]),
                Some("Review the access this audited extension declares before installing it."),
            ))
            .child(body)
            .children(skill)
            .child(modal_footer(vec![cancel, confirm]))
            .into_any_element();
        Some(super::super::super::fields::settings_dialog_overlay(
            "extension-consent",
            sheet,
            |page: &mut Self, _window, cx| {
                let installing = page
                    .browser
                    .consent
                    .as_ref()
                    .is_some_and(|name| page.browser.pending.contains(name));
                if !installing {
                    page.browser.consent = None;
                    cx.notify();
                }
            },
            window,
            cx,
        ))
    }
}

/// A README or changelog: long ones scroll in their own box, so the page keeps its place.
fn markdown_view(p: &SettingsPalette, id: SharedString, markdown: String) -> AnyElement {
    MarkdownBox::new(id, markdown, p)
        .web_page()
        .framed()
        .scrolls_within(480.0)
        .text_size(14.0)
        .into_any_element()
}

/// The box that stands where the README goes while there is none to show.
fn markdown_group(p: &SettingsPalette, content: AnyElement) -> AnyElement {
    div()
        .w_full()
        .p(px(20.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hsla(p.modal.hairline))
        .bg(hsla(p.modal.panel))
        .child(content)
        .into_any_element()
}
