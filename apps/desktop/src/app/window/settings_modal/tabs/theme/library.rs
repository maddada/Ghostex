//! The themes library at the top of the Themes group: two tabs, Built-in themes (Default, the art
//! themes and the agent-made looks, `gallery_themes`) and Community themes (community.rs), a
//! search field with the page arrows, and one card per theme of the setup on show (Dark or Light)
//! with its picture, name and author (Applied on the theme that setup uses). One click on a card
//! applies it to that setup; the look from before trying is kept (user_themes.rs,
//! `BEFORE_TRYING_KEY`) and comes back from the Your theme card, first in the grid. Under it, the
//! applied theme's line with Keep this theme while that look is kept.
//!
//! CDXC:Theming 2026-12-03 DECISION:
//! User: "i don't like the area here scrolling inside the scroll of the themes, let's make it pages instead please and show just 1 row at a time ... i dont wanna show light mode themes when i'm in dark mode configuratino". Q5957 picked arrows and "1 / 5" beside the search: the grid shows one row of cards (as many as fit across) and pages sideways, never scrolling inside the page; only the setup on show's themes are listed, so All / Dark / Light is gone. A new search goes back to page 1, and the library opens on the page holding the setup's applied theme. This replaces the 2026-11-30 two and a half rows that scrolled.
//!
//! CDXC:Theming 2026-11-30 DECISION:
//! User, on the Community themes Ship-it page (Q5542 note): "show max of 2.5 rows (scroll to see the rest) keep area same height always". (The rows became pages on 2026-12-03; the area keeps one height.) The grid scrolls inside an area two and a half cards tall on both tabs, whatever the number of cards; what shows instead of cards (loading, nothing found) takes the same area.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, of the community themes mockups: "i want the ui for themes to be like the library you're showing below and it shouldn't be a pop up should be in the same themes page and include the built in themes and community themes as 2 tabs and i want people to be able to submit themes basically to ghostex extensions". The sideways themes row (2026-11-08) is this library: no popup, both tabs draw the same grid of cards (picture, name, "by <author>", Applied) with search and All / Dark / Light. The applied theme says Applied on its card in its own tab; community themes join no other row. The applied line stays under the library (its Undo gave way to the Your theme card on 2026-11-30). The first community themes are eleven of the presets Cagatay Ünlü made (removed from the built-in themes on 2026-11-28), credited to them, each Catppuccin one with its MIT note.
//! SEE-ALSO: community.rs (the catalog calls), submit.rs (Submit to Community themes), server/src/theme/ (the community ops), apps/mobile/app/src/screens/settings/ThemePage.tsx (the phone's library).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonVariant, SizedButtonSize, SizedButtonVariant, settings_icon, settings_icon_button,
    settings_sized_button, settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::ThemeTab;
use super::community::CatalogState;
use super::controls::{ICON_DARK, ICON_LIGHT};
use super::prompt_gallery::{applied_theme, gallery_themes};
use super::user_themes::look_before_trying;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Image, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, Subscription, Window, canvas, div, img, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The narrowest a card gets before the grid drops a column, the gap between cards and the
/// library's side padding inside the Themes card.
const MIN_CARD_WIDTH: f32 = 236.0;
const MAX_COLUMNS: usize = 4;
const GRID_GAP: f32 = 12.0;
const INSET: f32 = 16.0;
/// A card's picture is this much of its width tall (the screenshots are 16:9-ish).
const PICTURE_RATIO: f32 = 0.56;
/// The card under its picture: name, author and one credit line, so every card is as tall.
const META_HEIGHT: f32 = 79.0;
const AUTHOR_BUILT_IN: &str = "Ghostex";

/// Which tab of the library shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LibraryTab {
    #[default]
    BuiltIn,
    Community,
}

/// The library's tab, its page, its search field and its last measured width.
#[derive(Default)]
pub(super) struct ThemeLibrary {
    tab: LibraryTab,
    /// The page of cards on show, from 0.
    page: usize,
    /// The tab and setup (light or not) the page was last opened for; while they differ from what
    /// shows, the page goes to the applied theme's.
    opened_for: Option<(LibraryTab, bool)>,
    search: Option<Entity<InputState>>,
    _search_subscription: Option<Subscription>,
    query: String,
    width: Rc<Cell<f32>>,
}

/// What a card presses.
#[derive(Clone)]
enum CardAction {
    BuiltIn(String),
    Community(String),
    /// The look from before trying themes.
    YourTheme,
}

/// One card of the grid.
struct Card {
    key: String,
    name: String,
    author: String,
    /// The line under the name ("by <author>").
    byline: String,
    description: String,
    credits: Option<String>,
    dark: bool,
    picture: Option<Arc<Image>>,
    /// A drawn picture instead (the Your theme card's little window).
    drawn: Option<AnyElement>,
    tint: Option<gpui::Rgba>,
    applied: bool,
    busy: bool,
    action: CardAction,
    /// A built-in look's prompt, for its Make it your own button.
    prompt: Option<String>,
}

impl Card {
    /// Whether the card belongs to the `light` setup and matches the search `query`.
    fn matches(&self, query: &str, light: bool) -> bool {
        self.dark != light
            && (query.is_empty()
                || [&self.name, &self.author, &self.description]
                    .iter()
                    .any(|text| text.to_lowercase().contains(query)))
    }
}

impl ThemeTab {
    /// The search field, made once the page has a window.
    fn ensure_library_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.search.is_some() {
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(ghostex_i18n::tr("Search themes")));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |page: &mut Self, input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().trim().to_lowercase();
                    if query != page.library.query {
                        page.library.query = query;
                        page.library.page = 0;
                    }
                    cx.notify();
                }
            },
        );
        self.library.search = Some(input);
        self.library._search_subscription = Some(subscription);
    }

    /// The preview binary's `theme-community…` states.
    pub(super) fn preview_library_community(&mut self, cx: &mut Context<Self>) {
        self.set_library_tab(LibraryTab::Community, cx);
    }

    fn set_library_tab(&mut self, tab: LibraryTab, cx: &mut Context<Self>) {
        self.library.tab = tab;
        if tab == LibraryTab::Community {
            self.load_community(true, cx);
        }
        cx.notify();
    }

    /// The built-in themes' cards.
    fn built_in_cards(&mut self, values: &SettingsValues, community_on: bool) -> Vec<Card> {
        let themes = gallery_themes();
        // While a community theme is on, no built-in theme is (gxserver's `read` says the same).
        let applied = (!community_on)
            .then(|| applied_theme(&themes, values).map(|(theme, _, _)| theme.id.clone()))
            .flatten();
        let busy = self.prompt_gallery.busy.clone();
        themes
            .into_iter()
            .map(|theme| Card {
                key: format!("builtin-{}", theme.id),
                picture: self.gallery_picture(&theme.id),
                applied: applied.as_deref() == Some(theme.id.as_str()),
                busy: busy.as_deref() == Some(theme.id.as_str()),
                author: AUTHOR_BUILT_IN.to_string(),
                byline: format!("by {AUTHOR_BUILT_IN}"),
                drawn: None,
                description: theme.prompt.clone(),
                credits: None,
                dark: theme.dark,
                tint: None,
                prompt: (theme.id != ghostex_settings_catalog::DEFAULT_LOOK_ID)
                    .then(|| theme.prompt.clone()),
                action: CardAction::BuiltIn(theme.id),
                name: theme.name,
            })
            .collect()
    }

    /// The community themes' cards.
    fn community_cards(&self) -> Vec<Card> {
        let busy = self.community.busy.clone();
        self.community
            .themes()
            .iter()
            .map(|theme| Card {
                key: format!("community-{}", theme.id),
                name: theme.name.clone(),
                author: theme.author.clone(),
                byline: format!("by {}", theme.author),
                drawn: None,
                description: theme.description.clone(),
                credits: theme.credits.clone(),
                dark: theme.dark,
                picture: theme.picture.clone(),
                tint: theme
                    .tint
                    .as_deref()
                    .and_then(|hex| gpui::Rgba::try_from(hex).ok()),
                applied: theme.applied,
                busy: busy.as_deref() == Some(theme.id.as_str()),
                action: CardAction::Community(theme.id.clone()),
                prompt: None,
            })
            .collect()
    }

    /// The Your theme card, while the look from before trying themes is kept.
    fn your_theme_card(&mut self, values: &SettingsValues, width: f32) -> Option<Card> {
        let kept = look_before_trying(values)?;
        let (_, card_width) = grid_columns(width);
        let picture_height = (card_width * PICTURE_RATIO).round();
        let (drawn, dark) = self.look_before_trying_preview(&kept, values, picture_height);
        Some(Card {
            key: "your-theme".to_string(),
            name: "Your theme".to_string(),
            author: String::new(),
            byline: "The look you had before".to_string(),
            description: String::new(),
            credits: None,
            dark,
            picture: None,
            drawn: Some(drawn),
            tint: None,
            applied: false,
            busy: false,
            action: CardAction::YourTheme,
            prompt: None,
        })
    }

    /// One click on a card: the look on screen is kept first (once), then the theme applies.
    fn press_card(&mut self, action: &CardAction, cx: &mut Context<Self>) {
        if self.prompt_gallery.busy.is_some() || self.community.busy.is_some() {
            return;
        }
        match action {
            CardAction::BuiltIn(id) => {
                self.keep_look_before_trying(cx);
                self.apply_gallery_theme(id, cx);
            }
            CardAction::Community(id) => {
                self.keep_look_before_trying(cx);
                self.apply_community_theme(id, cx);
            }
            CardAction::YourTheme => self.back_to_look_before_trying(cx),
        }
    }

    /// The library: tabs, search and the page arrows, then one row of the setup's cards (or what
    /// the Community tab is waiting on).
    pub(super) fn theme_library(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ensure_library_search(window, cx);
        let community_on = self.community.applied_theme().is_some();
        let query = self.library.query.clone();
        let light = self.store.read(cx).setup_light();
        let built_in: Vec<Card> = self
            .built_in_cards(values, community_on)
            .into_iter()
            .filter(|card| card.matches(&query, light))
            .collect();
        let community: Vec<Card> = self
            .community_cards()
            .into_iter()
            .filter(|card| card.matches(&query, light))
            .collect();
        let community_count = match self.community.catalog {
            CatalogState::Ready(_) => Some(community.len().to_string().into()),
            _ => None,
        };
        let tabs = [
            ModalRailItem {
                label: "Built-in themes".into(),
                trailing: Some(built_in.len().to_string().into()),
                dot: None,
            },
            ModalRailItem {
                label: "Community themes".into(),
                trailing: community_count,
                dot: None,
            },
        ];
        let tab_strip = modal_bordered_segmented_control(
            p.foreground,
            p.hairline,
            p.muted,
            "theme-library-tabs",
            &tabs,
            match self.library.tab {
                LibraryTab::BuiltIn => 0,
                LibraryTab::Community => 1,
            },
            |page: &mut Self, index, _window, cx| {
                page.set_library_tab(
                    if index == 1 {
                        LibraryTab::Community
                    } else {
                        LibraryTab::BuiltIn
                    },
                    cx,
                );
            },
            cx,
        )
        .w_full();
        let width = match self.library.width.get() {
            measured if measured > 1.0 => measured,
            _ => 640.0,
        };
        // The look from before trying is the whole look (both setups), so it is read from the
        // saved settings, not the setup on show.
        let raw = self.store.read(cx).raw_values();
        let your_theme = self.your_theme_card(&raw, width);
        let (columns, _) = grid_columns(width);
        let shown = match self.library.tab {
            LibraryTab::BuiltIn => &built_in,
            LibraryTab::Community => &community,
        };
        let count = shown.len() + usize::from(your_theme.is_some());
        let pages = count.div_ceil(columns).max(1);
        if self.library.opened_for != Some((self.library.tab, light)) {
            // Opened (or switched tab or setup): go to the page holding the applied theme.
            let applied = shown.iter().position(|card| card.applied);
            self.library.page = applied.map_or(0, |index| {
                (index + usize::from(your_theme.is_some())) / columns
            });
            if self.library.tab == LibraryTab::BuiltIn
                || matches!(self.community.catalog, CatalogState::Ready(_))
            {
                self.library.opened_for = Some((self.library.tab, light));
            }
        }
        self.library.page = self.library.page.min(pages - 1);
        let page = self.library.page;
        let pager = library_pager(p, page, pages, cx);
        let search = self.library.search.clone().map(|input| {
            div()
                .flex_1()
                .min_w_0()
                .w_full()
                .child(settings_text_input(p, &input, None, false, window, cx))
        });
        let tools = h_flex()
            .w_full()
            .gap(px(10.0))
            .items_center()
            .children(search)
            .child(pager)
            .into_any_element();
        let body = match self.library.tab {
            LibraryTab::BuiltIn => self.library_grid(p, your_theme, built_in, width, page, cx),
            LibraryTab::Community => match &self.community.catalog {
                CatalogState::Ready(themes) if themes.is_empty() && your_theme.is_none() => {
                    library_note(p, "No community themes yet.", None)
                }
                CatalogState::Ready(_) => {
                    self.library_grid(p, your_theme, community, width, page, cx)
                }
                CatalogState::Idle | CatalogState::Loading => {
                    library_note(p, "Loading community themes\u{2026}", None)
                }
                CatalogState::TooOld => library_note(
                    p,
                    "Update Ghostex on this computer to see community themes.",
                    None,
                ),
                CatalogState::Failed(reason) => {
                    let retry = settings_sized_button(
                        p,
                        "theme-library-retry",
                        "Try again",
                        None,
                        None,
                        SizedButtonVariant::Secondary,
                        SizedButtonSize::Sm,
                        false,
                        None,
                        |page: &mut Self, _window, cx| page.retry_community(cx),
                        cx,
                    );
                    library_note(
                        p,
                        &format!("Community themes didn\u{2019}t load. {reason}"),
                        Some(retry),
                    )
                }
            },
        };
        let footer = (self.library.tab == LibraryTab::Community).then(|| {
            div()
                .w_full()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(hsla(p.muted))
                .child(
                    "Made a theme you like? Save it under Your themes, then choose Submit to Community themes in its \u{2026} menu.",
                )
        });
        let measured = self.library.width.clone();
        let entity = cx.entity_id();
        Some(
            v_flex()
                .relative()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .px(px(INSET))
                .pt(px(12.0))
                .pb(px(14.0))
                .child(tab_strip)
                .child(tools)
                .child(
                    div()
                        .w_full()
                        .h(px(grid_area_height(width)))
                        .flex_shrink_0()
                        .child(body),
                )
                .children(footer)
                .child(
                    canvas(
                        move |bounds, _, cx| {
                            let next = f32::from(bounds.size.width) - 2.0 * INSET;
                            if (measured.replace(next) - next).abs() > 0.5 {
                                cx.notify(entity);
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .into_any_element(),
        )
    }

    /// Page `page` of the cards, `width` wide: one row of as many columns as fit, with the Your
    /// theme card first.
    fn library_grid(
        &mut self,
        p: &SettingsPalette,
        your_theme: Option<Card>,
        cards: Vec<Card>,
        width: f32,
        page: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if cards.is_empty() && your_theme.is_none() {
            return library_note(p, "No themes match.", None);
        }
        let (columns, card_width) = grid_columns(width);
        let picture_height = (card_width * PICTURE_RATIO).round();
        let any_busy = self.prompt_gallery.busy.is_some() || self.community.busy.is_some();
        let mut cards = your_theme
            .into_iter()
            .chain(cards)
            .skip(page * columns)
            .take(columns);
        let mut row = Vec::with_capacity(columns);
        for _ in 0..columns {
            let element = match cards.next() {
                Some(card) => self.library_card(p, card, picture_height, any_busy, cx),
                None => div().into_any_element(),
            };
            row.push(div().flex_1().min_w_0().child(element));
        }
        h_flex()
            .id("theme-library-grid")
            .w_full()
            .gap(px(GRID_GAP))
            .children(row)
            .into_any_element()
    }

    /// One card, pressed anywhere to apply its theme: the picture (the theme's tint while it has
    /// none), its name with a moon or sun, "by <author>", the credit line, and Applied (or
    /// Applying…).
    fn library_card(
        &mut self,
        p: &SettingsPalette,
        card: Card,
        picture_height: f32,
        any_busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rim = p.foreground_alpha(0.1);
        let group = SharedString::from(format!("theme-card-{}", card.key));
        let corner = card.prompt.as_ref().map(|prompt| {
            let draft = format!("{prompt} Then change this: ");
            // It floats over the picture, so it sits on the popups' own surface to stay
            // readable on a dark picture in light mode.
            click_shield(div().rounded(px(7.0)).bg(hsla(p.popup_background)).child(
                settings_icon_button(
                    p,
                    SharedString::from(format!("theme-card-own-{}", card.key)),
                    "modals/settings/sparkles.svg",
                    12.0,
                    22.0,
                    ButtonVariant::Outline,
                    Some("Make it your own".into()),
                    false,
                    move |page: &mut Self, window, cx| page.ask_agent_to_theme(&draft, window, cx),
                    cx,
                ),
            ))
        });
        let picture = div()
            .relative()
            .w_full()
            .h(px(picture_height))
            .overflow_hidden()
            .border_b_1()
            .border_color(hsla(rim))
            .bg(hsla(card.tint.unwrap_or(p.raised)))
            .when(card.busy, |this| this.opacity(0.55))
            .when_some(card.drawn, |this, drawn| {
                this.child(div().absolute().top_0().left_0().size_full().child(drawn))
            })
            .when_some(card.picture, |this, picture| {
                this.child(
                    img(picture)
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when_some(corner, |this, corner| {
                this.child(
                    div()
                        .absolute()
                        .top(px(6.0))
                        .right(px(6.0))
                        .opacity(0.0)
                        .group_hover(group.clone(), |this| this.opacity(1.0))
                        .child(corner),
                )
            });
        let state = (card.applied || card.busy).then(|| {
            h_flex()
                .flex_shrink_0()
                .gap(px(4.0))
                .items_center()
                .when(card.applied, |this| {
                    this.child(settings_icon("modals/settings/check.svg", 12.0, p.muted))
                })
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(p.muted))
                        .child(if card.applied {
                            "Applied"
                        } else {
                            "Applying\u{2026}"
                        }),
                )
        });
        let heading = h_flex()
            .w_full()
            .items_start()
            .gap(px(8.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                settings_icon(
                                    if card.dark { ICON_DARK } else { ICON_LIGHT },
                                    12.0,
                                    p.muted,
                                )
                                .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(hsla(p.foreground))
                                    .child(card.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(p.muted))
                            .child(card.byline.clone()),
                    ),
            )
            .children(state);
        // The credit line runs the card's full width under the name, on one line so every card
        // is as tall.
        let meta = v_flex()
            .w_full()
            .h(px(META_HEIGHT))
            .flex_shrink_0()
            .gap(px(6.0))
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(12.0))
            .child(heading)
            .when_some(card.credits.clone(), |this, credits| {
                this.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .line_height(px(15.0))
                        .text_color(hsla(css_fade(p.muted, 0.85)))
                        .child(credits),
                )
            });
        let pressable = !card.applied && !any_busy;
        let action = card.action.clone();
        let label = match &card.action {
            CardAction::YourTheme => "Go back to your theme".to_string(),
            _ if card.author.is_empty() => format!("Apply {}", card.name),
            _ => format!("Apply {} by {}", card.name, card.author),
        };
        v_flex()
            .id(SharedString::from(format!("theme-card-{}", card.key)))
            .group(group)
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(label))
            .aria_selected(card.applied)
            .w_full()
            .rounded(px(10.0))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(rim))
            .when(pressable, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(hsla(p.foreground_alpha(0.04))))
                    .on_click(cx.listener(move |page, _event, _window, cx| {
                        page.press_card(&action, cx);
                    }))
            })
            .child(picture)
            .child(meta)
            .into_any_element()
    }

    /// Under the library: the community theme on screen ("… by … is applied."), or the built-in
    /// theme's line, with Keep this theme while the look from before trying is kept.
    pub(super) fn library_applied_row(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let kept = look_before_trying(&self.store.read(cx).raw_values()).is_some();
        let keep = kept.then(|| {
            settings_sized_button(
                p,
                "theme-library-keep",
                "Keep this theme",
                None,
                None,
                SizedButtonVariant::Secondary,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| page.forget_look_before_trying(cx),
                cx,
            )
        });
        let Some(theme) = self.community.applied_theme().cloned() else {
            return self.look_applied_row(p, values, keep, cx);
        };
        let line = if theme.author.is_empty() {
            format!("{} is applied.", theme.name)
        } else {
            format!("{} by {} is applied.", theme.name, theme.author)
        };
        Some(
            h_flex()
                .w_full()
                .gap(px(16.0))
                .px(px(16.0))
                .py(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .line_height(px(19.0))
                        .text_color(hsla(p.foreground))
                        .child(line),
                )
                .children(keep)
                .into_any_element(),
        )
    }
}

/// How many columns fit in `width`, and how wide each card is.
fn grid_columns(width: f32) -> (usize, f32) {
    let columns =
        (((width + GRID_GAP) / (MIN_CARD_WIDTH + GRID_GAP)).floor() as usize).clamp(1, MAX_COLUMNS);
    (
        columns,
        (width - GRID_GAP * (columns as f32 - 1.0)) / columns as f32,
    )
}

/// The grid's area: one row of cards at `width`, the same on both tabs.
fn grid_area_height(width: f32) -> f32 {
    let (_, card_width) = grid_columns(width);
    (card_width * PICTURE_RATIO).round() + META_HEIGHT + 2.0
}

/// Beside the search: the previous page arrow, "1 / 5" and the next page arrow.
fn library_pager(
    p: &SettingsPalette,
    page: usize,
    pages: usize,
    cx: &mut Context<ThemeTab>,
) -> AnyElement {
    let back = settings_icon_button(
        p,
        "theme-library-previous",
        "modals/settings/chevron-left.svg",
        12.0,
        28.0,
        ButtonVariant::Outline,
        Some("Previous themes".into()),
        page == 0,
        |page: &mut ThemeTab, _window, cx| {
            page.library.page = page.library.page.saturating_sub(1);
            cx.notify();
        },
        cx,
    );
    let next = settings_icon_button(
        p,
        "theme-library-next",
        "modals/settings/chevron-right.svg",
        12.0,
        28.0,
        ButtonVariant::Outline,
        Some("More themes".into()),
        page + 1 >= pages,
        |page: &mut ThemeTab, _window, cx| {
            page.library.page += 1;
            cx.notify();
        },
        cx,
    );
    h_flex()
        .flex_shrink_0()
        .gap(px(6.0))
        .items_center()
        .child(back)
        .child(
            div()
                .min_w(px(44.0))
                .text_center()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(hsla(p.muted))
                .child(format!("{} / {}", page + 1, pages)),
        )
        .child(next)
        .into_any_element()
}

/// A quiet line in place of the grid, with an optional button.
fn library_note(p: &SettingsPalette, text: &str, action: Option<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .gap(px(12.0))
        .items_center()
        .py(px(18.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(p.muted))
                .child(text.to_string()),
        )
        .children(action)
        .into_any_element()
}
