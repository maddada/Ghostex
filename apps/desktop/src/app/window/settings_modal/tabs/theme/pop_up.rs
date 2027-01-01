//! The Themes view inside the Themes pop-up (theme_editor/): the same library, Artwork and folded
//! groups Settings > Themes draws, by the same code, narrow and in one scrolling column. A setting
//! added to one of those groups is in both places. What is only here: the accent dots, Terminal
//! colours as a group, a colour role as one short line whose Pick Color dialog holds its opacity,
//! Undo (look_undo.rs), and the way back to the theme's own values (base_theme.rs).
//!
//! CDXC:Theming 2026-12-28 DECISION:
//! User: "please add all the themeing settings to the themes pop up including dither ascii etc". The pop-up shows every look setting Settings > Themes has: the themes with Community and Your themes, the artwork with its Style, Black and white, Strength, Dimming and Blur, transparency, and all colours. It is drawn by this view instead of a second, shorter list of its own, which had fallen behind (it had no Style, Black and white, tints or community themes).
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::fields::{
    FieldStates, SliderSaver, centered_tint_picker_overlay, settings_icon, tooltip_text,
};
use super::super::super::model::SettingsTabId;
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{SettingsStore, SettingsValues};
use super::base_theme::BaseThemes;
use super::look_undo::LookUndo;
use super::role_defaults::role_default;
use super::roles::{
    SliderReads, field_key, fold_rows, hex_of, role_opacity_slider, save_role_opacity, saved_role,
    with_role,
};
use super::{CARD_BORDERS, ThemeCx, ThemeTab, custom_tint_key};
use ghostex_settings_catalog::theme_roles::{RoleValue, THEME_ROLES_SETTING, format_role_value};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

/// The settings of the Themes page that are not part of the look.
const NOT_A_LOOK_SETTING: &str = "popUpSeconds";

const ACCENT_DOTS: [&str; 8] = [
    "#86d3f8", "#7cb8f7", "#d8664f", "#7ecdc5", "#a7c080", "#d8a657", "#d69bb5", "#bd93f9",
];

/// Around the pop-up's groups.
const BODY_PADDING: f32 = 12.0;

/// What the pop-up keeps beside the page's own state.
pub(super) struct PopUp {
    scroll: ScrollHandle,
    pub(super) undo: LookUndo,
    /// The themes the setups are made from: Reset goes back to them.
    pub(super) base: BaseThemes,
}

/// The Themes view for the pop-up.
pub(crate) fn theme_pop_up_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ThemeTab> {
    let raw = store.read(cx).raw_values();
    cx.new(|cx| {
        let mut page = ThemeTab::new(store.clone(), SettingsTabId::Theme, window, cx);
        page.pop_up = Some(PopUp {
            scroll: ScrollHandle::new(),
            undo: LookUndo::new(raw),
            base: BaseThemes::default(),
        });
        // A window of its own, without the page list.
        let window_width = f32::from(window.viewport_size().width);
        page.start_at_width(window_width - 2.0 * BODY_PADDING - CARD_BORDERS);
        page
    })
}

impl ThemeTab {
    /// The settings changed (the store's observer): Undo and Reset take note.
    pub(super) fn note_look_change(&mut self, cx: &mut Context<Self>) {
        let raw = self.store.read(cx).raw_values();
        if let Some(pop_up) = self.pop_up.as_mut() {
            let change = pop_up.undo.note(raw, pop_up.base.known());
            pop_up.base.look_changed(change);
        }
    }

    pub(crate) fn can_undo_look(&self) -> bool {
        self.pop_up
            .as_ref()
            .is_some_and(|pop_up| !pop_up.undo.is_empty())
    }

    /// Puts back what the last change replaced.
    pub(crate) fn undo_look(&mut self, cx: &mut Context<Self>) {
        let step = self.pop_up.as_mut().and_then(|pop_up| pop_up.undo.take());
        if let Some(step) = step {
            self.save_look(step.before, cx);
            let raw = self.store.read(cx).raw_values();
            if let Some(pop_up) = self.pop_up.as_mut() {
                pop_up.undo.undone(raw);
                pop_up.base.undone(step.themes);
            }
        }
        cx.notify();
    }

    /// Escape: closes the open menu, the name field or the Submit form, or empties the theme search.
    /// False when there was none, so the pop-up itself may close.
    pub(crate) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_open_form(cx) || self.clear_library_search(window, cx)
    }

    /// The pop-up's body: the groups in one scrolling column, and the open Pick Color dialog over
    /// them.
    pub(super) fn render_pop_up(
        &mut self,
        t: ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = ThemeCx {
            p: t.p.for_pop_up(),
            searching: false,
            // Power User Flags have no fold here: their rows stand in the groups they belong to.
            visible: Rc::new(|key: &str| key != NOT_A_LOOK_SETTING),
            ..t
        };
        let p = t.p;
        let mut blocks: Vec<PageBlock> = Vec::new();
        let plain = |section: AnyElement| PageBlock::plain(section);
        blocks.extend(self.appearance_section(&t, cx).map(plain));
        blocks.extend(self.themes_section(&t, window, cx).map(plain));
        blocks.extend(self.artwork_section(&t, window, cx).map(plain));
        blocks.extend(self.customize_blocks(&t, window, cx));
        let overlay = self.pop_up_picker(&t, window, cx);
        let scroll = self
            .pop_up
            .as_ref()
            .map(|pop_up| pop_up.scroll.clone())
            .unwrap_or_default();
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("theme-pop-up-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(BODY_PADDING))
                            .pt(px(BODY_PADDING))
                            .pb(px(16.0))
                            .children(blocks.into_iter().enumerate().map(|(index, block)| {
                                // The groups of Customize this look are one card: a negative
                                // margin there means "joined to the block above".
                                let gap = match block.margin_top {
                                    _ if index == 0 => 0.0,
                                    margin if margin <= -24.0 => 0.0,
                                    margin if margin < 0.0 => 10.0,
                                    _ => 18.0,
                                };
                                div()
                                    .w_full()
                                    .flex_shrink_0()
                                    .mt(px(gap))
                                    .text_color(hsla(p.foreground))
                                    .child(block.element)
                            })),
                    ),
            )
            .children(overlay)
            .into_any_element()
    }

    /// Accent, in the Colours group: eight dots, and + for any colour. A dot sets the accent and
    /// the keyboard focus ring together.
    pub(super) fn accent_row(&mut self, t: &ThemeCx, cx: &mut Context<Self>) -> AnyElement {
        let p = t.p;
        let light = self.store.read(cx).setup_light();
        let saved = t.values.value(THEME_ROLES_SETTING);
        let default = role_default(&saved, "accent", light);
        let current = saved_role(&saved, light, "accent")
            .or(default)
            .map(|value| hex_of(value, light, self.base_rgb(&t.values, light)))
            .unwrap_or_else(|| ACCENT_DOTS[0].to_string());
        let mut dots: Vec<AnyElement> = ACCENT_DOTS
            .iter()
            .map(|&hex| {
                let selected = current.eq_ignore_ascii_case(hex);
                accent_dot(&p, format!("theme-accent-{hex}"), selected)
                    .bg(super::super::super::fields::hex_rgba(hex))
                    .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                        page.set_accent(hex, light, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        dots.push(
            accent_dot(&p, "theme-accent-custom".to_string(), false)
                .border_dashed()
                .tooltip(tooltip_text("Pick any colour"))
                .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                    page.open_role_picker("accent", light, &current, default, window, cx);
                }))
                .child(settings_icon("modals/settings/plus.svg", 10.0, p.muted))
                .into_any_element(),
        );
        super::super::super::fields::setting_row(
            &p,
            "theme-accent",
            super::super::super::fields::RowSpec::new("Accent"),
            None,
            h_flex()
                .flex_wrap()
                .gap(px(7.0))
                .items_center()
                .children(dots)
                .into_any_element(),
            cx,
        )
    }

    fn set_accent(&mut self, hex: &str, light: bool, cx: &mut Context<Self>) {
        let current = self.store.read(cx).values().value(THEME_ROLES_SETTING);
        let next = with_role(&current, light, "accent", Some(hex.to_string()));
        let next = with_role(&next, light, "focusRing", Some(hex.to_string()));
        self.save(THEME_ROLES_SETTING, next, cx);
    }

    fn base_rgb(&self, values: &SettingsValues, light: bool) -> u32 {
        ghostex_settings_catalog::theme_colours::work_area_background_for_variant(
            values.map(),
            light,
        )
    }

    /// A colour role's control: its value and a swatch that opens the Pick Color dialog.
    pub(super) fn role_swatch_line(
        &mut self,
        t: &ThemeCx,
        role: &'static str,
        light: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = t.p;
        let saved = t.values.value(THEME_ROLES_SETTING);
        let base_rgb = self.base_rgb(&t.values, light);
        let value = saved_role(&saved, light, role);
        let default = role_default(&saved, role, light);
        let shown = value.or(default);
        let hex = shown.map_or_else(
            || "#808080".to_string(),
            |shown| hex_of(shown, light, base_rgb),
        );
        let fill = shown.map(|shown| {
            let [r, g, b, a] = shown.rgba_on_base(light, base_rgb);
            gpui::Hsla::from(gpui::Rgba { r, g, b, a })
        });
        h_flex()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .whitespace_nowrap()
                    .child(shown.map(format_role_value).unwrap_or_default()),
            )
            .child(
                div()
                    .id(SharedString::from(format!("theme-pop-up-role-{role}")))
                    .flex_shrink_0()
                    .size(px(22.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .when(value.is_none(), |swatch| {
                        swatch
                            .border_dashed()
                            .border_color(hsla(p.foreground_alpha(0.4)))
                    })
                    .bg(hsla(p.surface))
                    .when_some(fill, |swatch, fill| {
                        swatch.child(div().size_full().rounded(px(5.0)).bg(fill))
                    })
                    .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                        page.open_role_picker(role, light, &hex, default, window, cx);
                    })),
            )
            .into_any_element()
    }

    /// The open Pick Color dialog (the custom colour's or a role's), centred over the pop-up
    /// instead of beside its square, where a narrow window would cut it off.
    fn pop_up_picker(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = t.p;
        let light = self.store.read(cx).setup_light();
        let width = f32::from(window.viewport_size().width);
        let open = |fields: &FieldStates, key: &'static str| {
            fields
                .colors
                .get(key)
                .is_some_and(|state| state.picker.open)
        };
        let tint_key = custom_tint_key(!light);
        if open(&self.fields, tint_key) {
            let tint = t.values.string(tint_key);
            return centered_tint_picker_overlay(
                self, &p, tint_key, &tint, width, None, window, cx,
            );
        }
        let (role, _, _, reads) =
            fold_rows().find(|(role, ..)| open(&self.fields, field_key("colour", role, light)))?;
        let saved = t.values.value(THEME_ROLES_SETTING);
        let default = role_default(&saved, role, light);
        let shown = saved_role(&saved, light, role).or(default);
        let hex = shown.map_or_else(
            || "#808080".to_string(),
            |shown| hex_of(shown, light, self.base_rgb(&t.values, light)),
        );
        let opacity = shown.map(|shown| {
            self.role_opacity_line(&p, role, light, reads, shown, default, window, cx)
        });
        centered_tint_picker_overlay(
            self,
            &p,
            field_key("colour", role, light),
            &hex,
            width,
            opacity,
            window,
            cx,
        )
    }

    /// The opacity line of role `role`'s Pick Color dialog: the slider and readout of Settings'
    /// role rows, saving the same value (`#e6707a99`, or `8%` for an opacity).
    #[allow(clippy::too_many_arguments)]
    fn role_opacity_line(
        &mut self,
        p: &SettingsPalette,
        role: &'static str,
        light: bool,
        reads: SliderReads,
        shown: RoleValue,
        default: Option<RoleValue>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let saver: SliderSaver = Rc::new(move |store, percent, commit, cx| {
            store.update(cx, |store, cx| {
                save_role_opacity(store, light, role, reads, default, percent, commit, cx)
            });
        });
        let slider = role_opacity_slider(
            self,
            p,
            field_key("alpha", role, light),
            shown,
            reads,
            true,
            saver,
            window,
            cx,
        );
        h_flex()
            .w_full()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(match reads {
                        SliderReads::SeeThrough => "See-through",
                        SliderReads::Opacity => "Opacity",
                    })),
            )
            .child(slider)
            .into_any_element()
    }

    /// The preview binary: opens every group and scrolls the column `y` points down.
    #[allow(dead_code)]
    pub(crate) fn show_for_demo(&mut self, open_groups: bool, y: f32, cx: &mut Context<Self>) {
        if open_groups {
            self.folds = [true; super::customize::FOLD_COUNT];
        }
        if let Some(pop_up) = &self.pop_up {
            pop_up.scroll.set_offset(gpui::point(px(0.0), px(-y)));
        }
        cx.notify();
    }

    /// The preview binary: the Pick Color dialog of `role`, or of the custom colour without one.
    #[allow(dead_code)]
    pub(crate) fn open_picker_for_demo(
        &mut self,
        role: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (values, light) = {
            let store = self.store.read(cx);
            (store.values(), store.setup_light())
        };
        let Some(role) = role else {
            self.pick_custom_colour(!light, window, cx);
            return;
        };
        let saved = values.value(THEME_ROLES_SETTING);
        let default = role_default(&saved, role, light);
        let hex = saved_role(&saved, light, role).or(default).map_or_else(
            || "#808080".to_string(),
            |value| hex_of(value, light, self.base_rgb(&values, light)),
        );
        self.open_role_picker(role, light, &hex, default, window, cx);
    }
}

/// One accent dot, ringed while it is the accent.
fn accent_dot(p: &SettingsPalette, id: String, selected: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .size(px(19.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .border_color(hsla(if selected {
            p.foreground
        } else {
            p.foreground_alpha(0.25)
        }))
        .map(|dot| {
            if selected {
                dot.border_2()
            } else {
                dot.border_1()
            }
        })
}
