//! Settings › Browser Profiles: the Browser's profiles of the window that opened Settings, each
//! renamed, given an icon or deleted (CDXC:Browser 2026-12-06 DECISION at `BrowserProfileModel`
//! in apps/desktop/src/app/model/browser_profiles.rs). The app keeps the profiles and answers every
//! `browserProfiles` message with the list as it is now (app/browser_profile_settings.rs); this
//! page only draws it. The rows are the catalog's
//! (`packages/settings-catalog/src/pages/browser_profiles.rs`).
use super::super::super::native_modal_kit::*;
use super::super::super::space_editor_modal::SPACE_EDITOR_ICONS;
use super::super::fields::{
    ButtonVariant, FieldStates, SettingsDialogSpec, SettingsPage, card_inset, command_icon_glyph,
    dialog_footer, is_command_icon, settings_button, settings_dialog, settings_icon,
    settings_icon_button, settings_list_item, settings_section, settings_text_input, tooltip_text,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::{SettingsStore, post_store_message};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

/// `.settings-page-width grid gap-6 px-5 py-5`: 20px above the first section on top of its own 12px.
const PAGE_TOP_PADDING: f32 = 20.0;
const ICON_TRASH: &str = "modals/settings/trash.svg";
const ICON_PENCIL: &str = "modals/settings/pencil.svg";
/// What a profile without a picked icon wears in the Profile menu (`BROWSER_ICON_USER_CIRCLE`).
const ICON_PERSON: &str = "titlebar/user-circle.svg";
const PROFILES: &str = "browserProfilesList";
const DELETE: &str = "browserProfileDelete";
/// The longest name a profile keeps (`BROWSER_PROFILE_NAME_MAX_CHARS`).
const NAME_MAX_CHARS: usize = 40;

pub(crate) fn browser_profiles_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| BrowserProfilesTab::new(store.clone(), window, cx))
        .into()
}

/// One profile as the app sends it (`browserProfiles`).
#[derive(Clone)]
struct ProfileRow {
    id: u64,
    label: String,
    default_label: String,
    name: String,
    icon: Option<String>,
    is_default: bool,
    used_by: Vec<String>,
}

pub(crate) struct BrowserProfilesTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    /// The profile whose name and icon are open for editing.
    editing: Option<u64>,
    name: Entity<InputState>,
    /// The profile Delete asks about.
    confirming_delete: Option<u64>,
    confirm_focus: FocusHandle,
    preview_applied: bool,
}

impl SettingsPage for BrowserProfilesTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl super::HoldsUnsavedInput for BrowserProfilesTab {
    /// A name is being typed, or Delete is waiting for its answer.
    fn holds_unsaved_input(&self, _cx: &App) -> bool {
        self.editing.is_some() || self.confirming_delete.is_some()
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

impl BrowserProfilesTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let name = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &name,
            window,
            |page: &mut Self, _input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    page.finish_editing(cx);
                }
            },
        )
        .detach();
        let page = Self {
            store,
            fields: FieldStates::default(),
            editing: None,
            name,
            confirming_delete: None,
            confirm_focus: cx.focus_handle(),
            preview_applied: false,
        };
        page.post(json!({ "op": "read" }), cx);
        page
    }

    /// The preview binary's page states (`preview_state`), once the list is in:
    /// `browser-profiles-edit` opens profile 2's name and icon, `browser-profiles-delete` asks
    /// to delete it.
    fn apply_preview_state(
        &mut self,
        profiles: &[ProfileRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview_applied || profiles.is_empty() {
            return;
        }
        self.preview_applied = true;
        let Some(profile) = profiles.iter().find(|profile| profile.id == 2).cloned() else {
            return;
        };
        match self.store.read(cx).request().preview_state.as_deref() {
            Some("browser-profiles-edit") => self.start_editing(&profile, window, cx),
            Some("browser-profiles-delete") => self.ask_delete(profile.id, window, cx),
            _ => {}
        }
    }

    fn post(&self, mut message: Value, cx: &mut App) {
        message["type"] = json!("browserProfiles");
        post_store_message(&self.store, message, cx);
    }

    /// The list the app last sent; `None` until it answered.
    fn profiles(&self, cx: &App) -> Option<Vec<ProfileRow>> {
        let payload = self.store.read(cx).host_payload("browserProfiles")?;
        Some(
            payload["profiles"]
                .as_array()
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .filter_map(|row| {
                    Some(ProfileRow {
                        id: row.get("id").and_then(Value::as_u64)?,
                        label: text(row, "label"),
                        default_label: text(row, "defaultLabel"),
                        name: text(row, "name"),
                        icon: row
                            .get("icon")
                            .and_then(Value::as_str)
                            .filter(|icon| is_command_icon(icon))
                            .map(str::to_string),
                        is_default: row["isDefault"] == true,
                        used_by: row["usedBy"]
                            .as_array()
                            .map_or(&[][..], Vec::as_slice)
                            .iter()
                            .filter_map(|user| user.as_str().map(str::to_string))
                            .collect(),
                    })
                })
                .collect(),
        )
    }

    fn start_editing(&mut self, profile: &ProfileRow, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(cx);
        self.editing = Some(profile.id);
        let (name, placeholder) = (profile.name.clone(), profile.default_label.clone());
        self.name.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value(name, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Saves the typed name of the profile being edited (empty: back to "Profile N") and closes
    /// the editor.
    fn finish_editing(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.editing.take() else {
            return;
        };
        let name: String = self
            .name
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(NAME_MAX_CHARS)
            .collect();
        self.post(json!({ "op": "rename", "profileId": id, "name": name }), cx);
        cx.notify();
    }

    fn pick_icon(&mut self, id: u64, icon: Option<&'static str>, cx: &mut Context<Self>) {
        self.post(
            json!({ "op": "setIcon", "profileId": id, "icon": icon.unwrap_or_default() }),
            cx,
        );
    }

    fn ask_delete(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(cx);
        self.confirming_delete = Some(id);
        self.confirm_focus.focus(window, cx);
        cx.notify();
    }

    fn close_delete(&mut self, cx: &mut Context<Self>) {
        self.confirming_delete = None;
        cx.notify();
    }

    /// The profile's mark: its picked icon, else its number (Default wears the person).
    fn mark(p: &SettingsPalette, profile: &ProfileRow, size: f32) -> AnyElement {
        let tile = div()
            .flex_shrink_0()
            .size(px(size))
            .rounded(px(9.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.foreground_alpha(0.035)))
            .flex()
            .items_center()
            .justify_center();
        match (&profile.icon, profile.is_default) {
            (Some(icon), _) => tile.child(settings_icon(command_icon_glyph(icon), 17.0, p.muted)),
            (None, true) => tile.child(settings_icon(ICON_PERSON, 17.0, p.muted)),
            (None, false) => tile
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(hsla(p.muted))
                .child(profile.id.to_string()),
        }
        .into_any_element()
    }

    fn used_by_line(profile: &ProfileRow) -> String {
        let used = if profile.used_by.is_empty() {
            "No open pages use it".to_string()
        } else {
            format!("Used by {}", profile.used_by.join(", "))
        };
        if profile.is_default {
            format!("Default profile · {used}")
        } else {
            used
        }
    }

    fn profile_row(
        &mut self,
        p: &SettingsPalette,
        profile: &ProfileRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut controls = h_flex().gap(px(4.0)).items_center();
        let edit = profile.clone();
        controls = controls.child(settings_icon_button(
            p,
            SharedString::from(format!("browser-profile-edit-{}", profile.id)),
            ICON_PENCIL,
            14.0,
            24.0,
            ButtonVariant::Ghost,
            Some("Rename or change icon".into()),
            false,
            move |page: &mut Self, window, cx| {
                if page.editing == Some(edit.id) {
                    page.finish_editing(cx);
                } else {
                    page.start_editing(&edit, window, cx);
                }
            },
            cx,
        ));
        if !profile.is_default {
            let id = profile.id;
            controls = controls.child(settings_icon_button(
                p,
                SharedString::from(format!("browser-profile-delete-{}", profile.id)),
                ICON_TRASH,
                14.0,
                24.0,
                ButtonVariant::Ghost,
                Some("Delete profile".into()),
                false,
                move |page: &mut Self, window, cx| page.ask_delete(id, window, cx),
                cx,
            ));
        }
        settings_list_item(
            p,
            None,
            Some(Self::mark(p, profile, 34.0)),
            profile.label.clone(),
            Some(div().child(Self::used_by_line(profile)).into_any_element()),
            Some(controls.into_any_element()),
        )
    }

    /// The open editor under a profile's row: its name field and the icon grid (Default first: the
    /// number, or the person for the Default profile).
    fn editor(
        &mut self,
        p: &SettingsPalette,
        profile: &ProfileRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tile = |key: String,
                    label: SharedString,
                    content: AnyElement,
                    icon: Option<&'static str>,
                    selected: bool,
                    cx: &mut Context<Self>| {
            let id = profile.id;
            div()
                .id(SharedString::from(format!(
                    "browser-profile-icon-{id}-{key}"
                )))
                .size(px(32.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.0))
                .border_1()
                .border_color(hsla(if selected {
                    css_fade(p.foreground, 0.55)
                } else {
                    p.hairline
                }))
                .when(selected, |tile| tile.bg(hsla(p.foreground_alpha(0.08))))
                .cursor_pointer()
                .hover(|tile| tile.bg(hsla(p.foreground_alpha(0.06))))
                .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                    page.pick_icon(id, icon, cx);
                }))
                .tooltip(tooltip_text(label))
                .child(content)
                .into_any_element()
        };
        let color = |selected: bool| if selected { p.foreground } else { p.muted };
        let unpicked = profile.icon.is_none();
        let first = if profile.is_default {
            settings_icon(ICON_PERSON, 16.0, color(unpicked)).into_any_element()
        } else {
            div()
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(hsla(color(unpicked)))
                .child(profile.id.to_string())
                .into_any_element()
        };
        let mut tiles = vec![tile(
            "none".to_string(),
            if profile.is_default {
                "Person".into()
            } else {
                "Number".into()
            },
            first,
            None,
            unpicked,
            cx,
        )];
        for icon in SPACE_EDITOR_ICONS.iter() {
            let selected = profile.icon.as_deref() == Some(icon.id);
            tiles.push(tile(
                icon.id.to_string(),
                icon.label.into(),
                settings_icon(command_icon_glyph(icon.id), 16.0, color(selected))
                    .into_any_element(),
                Some(icon.id),
                selected,
                cx,
            ));
        }
        let label = |text: &'static str| {
            div()
                .text_size(px(11.0))
                .line_height(px(15.7))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(text))
        };
        card_inset(
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(label("NAME"))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(8.0))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(settings_text_input(p, &self.name, None, false, window, cx)),
                        )
                        .child(settings_button(
                            p,
                            SharedString::from(format!("browser-profile-done-{}", profile.id)),
                            "Done",
                            None,
                            ButtonVariant::Outline,
                            false,
                            None,
                            |page: &mut Self, _window, cx| page.finish_editing(cx),
                            cx,
                        )),
                )
                .child(label("ICON"))
                .child(h_flex().w_full().flex_wrap().gap(px(6.0)).children(tiles)),
        )
    }

    /// Delete's question, naming what still uses the profile.
    fn render_delete_dialog(
        &mut self,
        p: &SettingsPalette,
        profiles: &[ProfileRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = self.confirming_delete?;
        let Some(profile) = profiles
            .iter()
            .find(|profile| profile.id == id && !profile.is_default)
        else {
            self.confirming_delete = None;
            return None;
        };
        let p = &p.nested_dialog();
        let cancel = settings_button(
            p,
            "browser-profile-delete-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.close_delete(cx),
            cx,
        );
        let confirm = settings_button(
            p,
            "browser-profile-delete-confirm",
            "Delete profile",
            None,
            ButtonVariant::DestructiveDialog,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.close_delete(cx);
                page.post(json!({ "op": "delete", "profileId": id }), cx);
            },
            cx,
        );
        let description = if profile.used_by.is_empty() {
            "Its cookies, sign-ins and history are removed. This can't be undone.".to_string()
        } else {
            format!(
                "Still used by {}. Those pages move to the Default profile, and this profile's cookies, sign-ins and history are removed.",
                profile.used_by.join(", ")
            )
        };
        let focus = self.confirm_focus.clone();
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new(
                "browser-profile-delete-dialog",
                format!("Delete {}?", profile.label),
            )
            .width(400.0)
            .spacing(20.0, 16.0)
            .description(description.into_any_element()),
            Vec::new(),
            Some(dialog_footer(vec![cancel, confirm])),
            Some(&focus),
            |page: &mut Self, _window, cx| page.close_delete(cx),
            window,
            cx,
        ))
    }
}

impl Render for BrowserProfilesTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.tab_search(SettingsTabId::BrowserProfiles),
                matching,
            )
        };
        let profiles = self.profiles(cx);
        if let Some(profiles) = &profiles {
            self.apply_preview_state(profiles, window, cx);
        }
        let mut blocks = Vec::new();
        if search.row_visible("profiles", PROFILES) || search.row_visible("profiles", DELETE) {
            let mut rows = Vec::new();
            match &profiles {
                None => rows.push(card_inset(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child(ghostex_i18n::tr("Reading your Browser profiles…")),
                )),
                Some(profiles) => {
                    for profile in profiles {
                        rows.push(self.profile_row(&p, profile, cx));
                        if self.editing == Some(profile.id) {
                            rows.push(self.editor(&p, profile, window, cx));
                        }
                    }
                }
            }
            if let Some(section) = settings_section(
                &p,
                "",
                Some(
                    "Each profile keeps its own cookies, sign-ins and history. Pick one for a page from the Browser toolbar's Profile menu."
                        .into(),
                ),
                None,
                rows,
            ) {
                let mut block = PageBlock::section("profiles", section);
                block.margin_top += PAGE_TOP_PADDING;
                blocks.push(block);
            }
        }
        if search.tab.is_searching && !search.tab.has_visible() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::BrowserProfiles,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }
        let dialog =
            self.render_delete_dialog(&p, profiles.as_deref().unwrap_or_default(), window, cx);
        div()
            .size_full()
            .child(settings_page(
                &self.store,
                SettingsTabId::BrowserProfiles,
                &p,
                blocks,
                cx,
            ))
            .children(dialog)
    }
}
