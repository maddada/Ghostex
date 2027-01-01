//! Themes > Customize this look: the groups under the themes (Colours, Window transparency, Chat
//! colours, Fine-tune colours) as folded rows of one card. Terminal colours was the last of them
//! until it moved to Settings > Terminal (CDXC:Settings 2026-12-27 in the settings catalog's
//! general/terminal.rs). Each row has the
//! group's icon, title, a summary of what it is set to and a chevron, and opens in place; a search
//! opens every group with a hit and leaves the others out. Each group stays its own page block
//! (`theming`, `transparency`, `chatColours`, `themeColours`), joined to the one
//! above it, so deep links and the rail still land on it, and a deep link opens it.
//!
//! CDXC:Theming 2026-12-06 DECISION:
//! User, on the Themes page redesign, picked Folded groups for the settings under the themes (Q700): "Each group is one row with a summary that opens in place", under a "Customize this look" heading. The groups start closed and stay as they were left for the rest of the app run (like More colour options, CDXC:Settings 2026-11-25 in mod.rs); a search opens the one that matches.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::{module, settings_catalog};
use super::super::super::fields::{icon_tile, settings_icon, settings_section_heading};
use super::super::super::page::PageBlock;
use super::super::super::palette::SettingsPalette;
use super::artwork;
use super::colours::{colourfulness_name, colourfulness_step_index, preset_label};
use super::controls::{
    CARD_INSET_X, ICON_CHAT, ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_COLOURFULNESS, ICON_MORE,
    ICON_TERMINAL, ICON_TRANSPARENCY, card_inset_x,
};
use super::{ThemeCx, ThemeTab};
use ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;
use std::cell::Cell;

/// One group of Customize this look.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fold {
    Colours,
    Transparency,
    ChatColours,
    FineTune,
    /// The pop-up's only: in Settings these rows are on Terminal.
    Terminal,
}

/// How many groups there are.
pub(super) const FOLD_COUNT: usize = 5;

const FOLDS: [Fold; FOLD_COUNT] = [
    Fold::Colours,
    Fold::Transparency,
    Fold::ChatColours,
    Fold::Terminal,
    Fold::FineTune,
];

impl Fold {
    fn index(self) -> usize {
        match self {
            Fold::Colours => 0,
            Fold::Transparency => 1,
            Fold::ChatColours => 2,
            Fold::FineTune => 3,
            Fold::Terminal => 4,
        }
    }

    /// The page block anchor deep links and the rail use.
    fn anchor(self) -> &'static str {
        match self {
            Fold::Colours => "theming",
            Fold::Transparency => "transparency",
            Fold::ChatColours => "chatColours",
            Fold::FineTune => "themeColours",
            Fold::Terminal => "terminalColours",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Fold::Colours => "Colours",
            Fold::Transparency => "Window transparency",
            Fold::ChatColours => "Chat colours",
            Fold::FineTune => "Fine-tune colours",
            Fold::Terminal => "Terminal colours",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Fold::Colours => ICON_COLOURFULNESS,
            Fold::Transparency => ICON_TRANSPARENCY,
            Fold::ChatColours => ICON_CHAT,
            Fold::FineTune => ICON_MORE,
            Fold::Terminal => ICON_TERMINAL,
        }
    }

    /// The group a deep link's section names.
    pub(super) fn for_anchor(anchor: &str) -> Option<Self> {
        FOLDS.into_iter().find(|fold| fold.anchor() == anchor)
    }
}

thread_local! {
    /// Each group stays open or closed as it was left for the rest of this app run.
    static REMEMBERED_FOLDS: Cell<[bool; FOLD_COUNT]> =
        const { Cell::new([false; FOLD_COUNT]) };
}

/// What an open group shows: an optional line about it, then its rows.
pub(super) struct GroupBody {
    pub(super) note: Option<SharedString>,
    pub(super) rows: Vec<AnyElement>,
}

impl GroupBody {
    /// `rows` with `note` over them, or nothing when no row is left (a search hid them all).
    pub(super) fn of(note: Option<SharedString>, rows: Vec<AnyElement>) -> Option<Self> {
        (!rows.is_empty()).then_some(Self { note, rows })
    }
}

/// Where a group's rows start, under its title: past the icon tile and its gap.
const BODY_INDENT: f32 = 44.0;

impl ThemeTab {
    /// Which groups are open, as remembered for this app run.
    pub(super) fn remembered_folds() -> [bool; FOLD_COUNT] {
        REMEMBERED_FOLDS.with(Cell::get)
    }

    fn set_fold_open(&mut self, fold: Fold, open: bool, cx: &mut Context<Self>) {
        self.folds[fold.index()] = open;
        let remembered = self.folds;
        REMEMBERED_FOLDS.with(|cell| cell.set(remembered));
        cx.notify();
    }

    /// Opens the group deep link `anchor` names, if it names one.
    pub(super) fn open_fold_for(&mut self, anchor: &str) {
        if let Some(fold) = Fold::for_anchor(anchor) {
            self.folds[fold.index()] = true;
        }
    }

    /// A group's rows.
    fn fold_body(
        &mut self,
        fold: Fold,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<GroupBody> {
        match fold {
            Fold::Colours => self.colours_section(t, window, cx),
            Fold::Transparency => self.transparency_section(t, window, cx),
            Fold::ChatColours => self.chat_colours_section(t, window, cx),
            Fold::FineTune => self.theme_colours_section(t, window, cx),
            Fold::Terminal => GroupBody::of(None, self.terminal_colour_rows(t, window, cx)),
        }
    }

    /// What a closed group's row says it is set to, for the setup on show.
    fn fold_summary(&self, fold: Fold, t: &ThemeCx, cx: &Context<Self>) -> String {
        let values = &t.values;
        let light = self.store.read(cx).setup_light();
        let dark = !light;
        let option_label = |options: &str, key: &str| {
            let value = values.string(key);
            settings_catalog()
                .options(module::SETTINGS, options)
                .into_iter()
                .find(|option| option.value == value)
                .map(|option| option.label)
                .unwrap_or(value)
        };
        match fold {
            Fold::Colours => {
                let key = if dark {
                    "darkThemePreset"
                } else {
                    "lightThemePreset"
                };
                let preset = values.string(key);
                let colour = if preset == "custom" {
                    ghostex_i18n::tr("Custom").to_string()
                } else {
                    ghostex_i18n::tr(&preset_label(dark, &preset)).to_string()
                };
                let strength = if colourfulness_step_index(values).is_some() {
                    ghostex_i18n::tr(colourfulness_name(values.f64("themeSidebarContrast")))
                        .to_lowercase()
                } else {
                    ghostex_i18n::tr("set per area").to_string()
                };
                format!("{colour}, {strength}")
            }
            Fold::Transparency => {
                if t.glass_blocked {
                    "Off in your computer\u{2019}s settings".to_string()
                } else if artwork::painted_name(values, dark).is_some() {
                    "Paused while artwork is on".to_string()
                } else if values.string("windowGlass") == "opaque" {
                    "Off".to_string()
                } else {
                    "On".to_string()
                }
            }
            Fold::ChatColours => follows_app(option_label(
                "SESSION_CHAT_THEME_OPTIONS",
                "sessionChatTheme",
            )),
            Fold::Terminal => follows_app(option_label(
                "SESSION_CHAT_THEME_OPTIONS",
                "terminalColorScheme",
            )),
            Fold::FineTune => {
                let roles = values.value(THEME_ROLES_SETTING);
                let set = roles
                    .get(if light { "light" } else { "dark" })
                    .and_then(Value::as_object)
                    .map_or(0, |roles| {
                        roles
                            .values()
                            .filter(|value| value.as_str().is_some_and(|text| !text.is_empty()))
                            .count()
                    });
                match set {
                    0 => "The theme\u{2019}s own colours".to_string(),
                    1 => ghostex_i18n::tr("1 colour set").to_string(),
                    count => ghostex_i18n::tr_args(
                        "{count} colours set",
                        &[("count", &count.to_string())],
                    ),
                }
            }
        }
    }

    /// Customize this look: its heading, then one block per group, joined into one card.
    pub(super) fn customize_blocks(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let p = t.p;
        let mut groups: Vec<(Fold, bool, Option<GroupBody>)> = Vec::new();
        for fold in FOLDS {
            if fold == Fold::Terminal && self.pop_up.is_none() {
                continue;
            }
            // Fine-tune colours is one Power User Flag (`themeRoles`): while browsing it is drawn
            // in the page's flags fold instead (mod.rs), so its group leaves this card.
            if fold == Fold::FineTune && !t.searching && !t.visible(THEME_ROLES_SETTING) {
                continue;
            }
            if t.searching {
                // A search shows the groups with a hit, open.
                if let Some(body) = self.fold_body(fold, t, window, cx) {
                    groups.push((fold, true, Some(body)));
                }
            } else if self.folds[fold.index()] {
                let body = self.fold_body(fold, t, window, cx);
                groups.push((fold, true, body));
            } else {
                groups.push((fold, false, None));
            }
        }
        if groups.is_empty() {
            return Vec::new();
        }
        let mut blocks = vec![PageBlock::section(
            "customize",
            settings_section_heading(
                &p,
                "Customize this look",
                Some("Each part opens in place; search opens the one that matches.".into()),
                None,
            ),
        )];
        let last = groups.len() - 1;
        for (index, (fold, open, body)) in groups.into_iter().enumerate() {
            let summary = self.fold_summary(fold, t, cx);
            let header = fold_header(&p, fold, &summary, open, !t.searching, cx);
            let hairline = hsla(p.hairline);
            let body_rows: Vec<AnyElement> = body
                .map(|body| {
                    let note = body.note.filter(|_| !p.narrow).map(|note| {
                        div()
                            .px(px(CARD_INSET_X))
                            .pb(px(10.0))
                            .text_size(px(13.0))
                            .line_height(px(18.57))
                            .text_color(hsla(p.muted))
                            .child(note)
                            .into_any_element()
                    });
                    let has_note = note.is_some();
                    note.into_iter()
                        .chain(body.rows.into_iter().enumerate().map(|(row, element)| {
                            div()
                                .w_full()
                                .when(!p.narrow, |this| this.pl(px(BODY_INDENT)))
                                .when(row > 0 || has_note, |this| {
                                    this.border_t_1().border_color(hairline)
                                })
                                .child(element)
                                .into_any_element()
                        }))
                        .collect()
                })
                .unwrap_or_default();
            let element = v_flex()
                .w_full()
                .bg(hsla(p.raised))
                .border_x_1()
                .border_t_1()
                .border_color(hairline)
                .overflow_hidden()
                .when(index == 0, |this| this.rounded_t(px(MODAL_RADIUS_SECTION)))
                .when(index == last, |this| {
                    this.border_b_1().rounded_b(px(MODAL_RADIUS_SECTION))
                })
                .child(header)
                .children(body_rows)
                .into_any_element();
            // Joined to the block above: the page's 24px gap is taken back, less the heading's own
            // 12px gap above the first group.
            blocks.push(PageBlock {
                anchor: Some(fold.anchor().to_string()),
                element,
                margin_top: if index == 0 { -12.0 } else { -24.0 },
            });
        }
        blocks
    }
}

/// "Follow app" as a summary says it.
fn follows_app(label: String) -> String {
    if label.to_lowercase().starts_with("follow") {
        "Follows the app".to_string()
    } else {
        label
    }
}

/// A group's row: its icon, title, summary and chevron; pressed, it opens or closes the group
/// (not while searching, when every group with a hit is open).
fn fold_header(
    p: &SettingsPalette,
    fold: Fold,
    summary: &str,
    open: bool,
    toggles: bool,
    cx: &mut Context<ThemeTab>,
) -> AnyElement {
    let hover = p.foreground_alpha(0.04);
    h_flex()
        .id(SharedString::from(format!("theme-fold-{}", fold.anchor())))
        .role(gpui::Role::Button)
        .aria_label(crate::app::window::native_modal_kit::tr_text(fold.title()))
        .aria_expanded(open)
        .w_full()
        .px(px(card_inset_x(p)))
        .py(px(if p.narrow { 9.0 } else { 12.0 }))
        .gap(px(12.0))
        .items_center()
        .when(toggles, |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(hover)))
                .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                    page.set_fold_open(fold, !open, cx)
                }))
        })
        .when(!p.narrow, |this| this.child(icon_tile(p, fold.icon())))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(18.9))
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr(fold.title())),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.0))
                        .line_height(px(18.57))
                        .text_color(hsla(p.muted))
                        .child(crate::app::window::native_modal_kit::tr_text(
                            summary.to_string(),
                        )),
                ),
        )
        .when(toggles, |this| {
            this.child(
                settings_icon(
                    if open {
                        ICON_CHEVRON_DOWN
                    } else {
                        ICON_CHEVRON_RIGHT
                    },
                    16.0,
                    p.muted,
                )
                .flex_shrink_0(),
            )
        })
        .into_any_element()
}
