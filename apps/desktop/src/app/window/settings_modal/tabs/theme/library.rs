//! The themes library at the top of the setup's themes: one toolbar with three tabs (Built-in
//! themes: Default, the art themes and the agent-made looks, `gallery_themes`; Community themes,
//! community.rs; Your themes, the looks the user saved, user_themes.rs), the search field and the
//! page arrows, then one row of four cards of the setup on show (Dark or Light) with their picture,
//! name and author (Applied on the theme that setup uses). One click on a card applies it to that
//! setup; the look from before trying is kept (user_themes.rs, `BEFORE_TRYING_KEY`), and the trial
//! bar under the cards puts it back (Go back) or keeps the new one.
//!
//! CDXC:Theming 2026-12-06 DECISION:
//! User, on the Themes page redesign: "i see my theme twice" (the Your theme card beside the same look saved under Your themes), "i see a line touching the buttons", and of Your themes' row of buttons "i dont like those i want these in a 3 dot menu when i hover over my theme thumbnail"; then picked Four smaller cards (Q696), Trial bar under the cards (Q697) and Third gallery tab (Q698). The tabs, search and arrows share one toolbar and a page holds up to four cards. Your themes is the third tab: saved looks are full-size cards (a little Ghostex window in their colours), a Save this look card leads while the look on screen isn't saved, and a ⋯ on a card's picture, shown on hover, opens Rename, Update to current look, Submit to Community themes and Delete in a menu built like the sidebar's context menu. While a theme is being tried (built-in, community or saved), a bar under the cards says Trying <name> with Go back and Keep <name>; nothing shows once you settle, so the Default is applied line, its Keep this theme and its Change them go (Fine-tune colours and the Theme editor change colours). Supersedes the Your theme card of the 2026-11-30 decision (user_themes.rs) and Your themes' strip of small tiles with a row of buttons under it (2026-11-22).
//!
//! CDXC:Theming 2026-12-03 DECISION:
//! User: "i don't like the area here scrolling inside the scroll of the themes, let's make it pages instead please and show just 1 row at a time ... i dont wanna show light mode themes when i'm in dark mode configuratino". Q5957 picked arrows and "1 / 5" beside the search: the grid shows one row of cards and pages sideways, never scrolling inside the page; only the setup on show's themes are listed, so All / Dark / Light is gone. A new search goes back to page 1, and the library opens on the page holding the setup's applied theme. This replaces the 2026-11-30 two and a half rows that scrolled.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User, of the community themes mockups: "i want the ui for themes to be like the library you're showing below and it shouldn't be a pop up should be in the same themes page and include the built in themes and community themes as 2 tabs and i want people to be able to submit themes basically to ghostex extensions". The library has no popup; every tab draws the same grid of cards (picture, name, "by <author>", Applied) with search. The applied theme says Applied on its card in its own tab; community themes join no other row. The first community themes are eleven of the presets Cagatay Ünlü made (removed from the built-in themes on 2026-11-28), credited to them, each Catppuccin one with its MIT note. Your themes joined as the third tab on 2026-12-06.
//! SEE-ALSO: community.rs (the catalog calls), submit.rs (Submit to Community themes), user_themes.rs (saved looks, the look from before trying, the ⋯ menu), server/src/theme/ (the community ops), apps/mobile/app/src/screens/settings/ThemeLibrary.tsx (the phone's library).
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ButtonVariant, SizedButtonSize, SizedButtonVariant, settings_icon, settings_icon_button,
    settings_segmented, settings_sized_button, settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::ThemeTab;
use super::base_theme::ThemeSource;
use super::community::CatalogState;
use super::controls::{ICON_DARK, ICON_LIGHT};
use super::mini_window::{community_theme_preview, gallery_theme_values, theme_preview};
use super::prompt_gallery::{GalleryTheme, applied_theme, gallery_themes};
use super::user_themes::{SavedTheme, is_current, look_before_trying, saved_themes};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, canvas, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value};
use std::cell::Cell;
use std::rc::Rc;

/// The narrowest a card gets before the grid drops a column, the most cards a page holds, the gap
/// between cards and the library's side padding inside the Themes card.
const MIN_CARD_WIDTH: f32 = 170.0;
const MAX_COLUMNS: usize = 4;
const GRID_GAP: f32 = 12.0;
const INSET: f32 = 16.0;
/// A card's picture is this much of its width tall (16:9-ish, like a window).
const PICTURE_RATIO: f32 = 0.56;
/// The card under its picture: name, author and one credit line, so every card is as tall.
const META_HEIGHT: f32 = 84.0;
/// The same in the narrow Themes pop-up, which has no credit line, and its rows of cards per page:
/// two of two, so a page still holds four.
const META_HEIGHT_NARROW: f32 = 58.0;
const ROWS_NARROW: usize = 2;
const AUTHOR_BUILT_IN: &str = "Ghostex";

/// Which tab of the library shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LibraryTab {
    #[default]
    BuiltIn,
    Community,
    Yours,
}

/// The library's tab, its page, its search field and its last measured width.
#[derive(Default)]
pub(super) struct ThemeLibrary {
    pub(super) tab: LibraryTab,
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

impl ThemeLibrary {
    /// The library in a card `card` wide.
    pub(super) fn start_at_width(&self, card: f32) {
        self.width.set(card - 2.0 * INSET);
    }
}

/// What a card presses.
#[derive(Clone)]
enum CardAction {
    BuiltIn(String),
    Community(String),
    /// One of Your themes.
    Saved(String),
    /// Save this look: names the look on screen as a new saved theme.
    SaveLook,
}

/// What floats over a card's picture while it is hovered.
enum Corner {
    /// Make it your own, with the built-in look's prompt.
    MakeOwn(String),
    /// A saved theme's ⋯ and its menu.
    Menu(SavedTheme),
}

/// What a card's picture is drawn from. Drawn only for the cards on show (`card_picture`).
enum CardPicture {
    BuiltIn(GalleryTheme),
    /// A community theme's settings, and the id and version its artwork is asked for by when
    /// it comes with one.
    Community(SettingsValues, Option<(String, String)>),
    Saved(SavedTheme),
    /// Save this look's +.
    SaveLook,
}

/// One card of the grid.
struct Card {
    key: String,
    name: String,
    author: String,
    /// The line under the name ("by <author>", "Saved 3 Dec").
    byline: String,
    description: String,
    credits: Option<String>,
    dark: bool,
    picture: CardPicture,
    applied: bool,
    busy: bool,
    action: CardAction,
    corner: Option<Corner>,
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

/// "Saved 3 Dec" from a saved theme's RFC 3339 time.
fn saved_on(saved_at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(saved_at)
        .map(|at| {
            ghostex_i18n::tr_args(
                "Saved {day}",
                &[(
                    "day",
                    &crate::app::window::settings_modal::fields::dates::date(
                        at.with_timezone(&chrono::Local),
                        "%-d %b",
                    ),
                )],
            )
        })
        .unwrap_or_else(|_| ghostex_i18n::tr("Saved").to_string())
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

    /// Empties the theme search; false when it was empty.
    pub(super) fn clear_library_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(input) = self.library.search.clone() else {
            return false;
        };
        if input.read(cx).value().is_empty() {
            return false;
        }
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.library.query.clear();
        self.library.page = 0;
        cx.notify();
        true
    }

    /// The preview binary's `theme-community…` states.
    pub(super) fn preview_library_community(&mut self, cx: &mut Context<Self>) {
        self.set_library_tab(LibraryTab::Community, cx);
    }

    pub(super) fn set_library_tab(&mut self, tab: LibraryTab, cx: &mut Context<Self>) {
        if tab != self.library.tab {
            // The name field and the Submit form belong to Your themes.
            self.cancel_naming(cx);
            self.close_submit(cx);
        }
        self.library.tab = tab;
        if tab == LibraryTab::Community {
            self.community.forget_failed_thumbnails();
            self.load_community(true, cx);
        }
        cx.notify();
    }

    /// The built-in themes' cards.
    fn built_in_cards(&self, values: &SettingsValues, community_on: bool) -> Vec<Card> {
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
                applied: applied.as_deref() == Some(theme.id.as_str()),
                busy: busy.as_deref() == Some(theme.id.as_str()),
                author: AUTHOR_BUILT_IN.to_string(),
                byline: ghostex_i18n::tr_args("by {author}", &[("author", &AUTHOR_BUILT_IN)]),
                description: theme.prompt.clone(),
                credits: None,
                dark: theme.dark,
                corner: (theme.id != ghostex_settings_catalog::DEFAULT_LOOK_ID)
                    .then(|| Corner::MakeOwn(theme.prompt.clone())),
                action: CardAction::BuiltIn(theme.id.clone()),
                name: theme.name.clone(),
                picture: CardPicture::BuiltIn(theme),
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
                byline: ghostex_i18n::tr_args("by {author}", &[("author", &theme.author)]),
                description: theme.description.clone(),
                credits: theme.credits.clone(),
                dark: theme.dark,
                picture: CardPicture::Community(
                    theme.values.clone(),
                    theme
                        .artwork
                        .then(|| (theme.id.clone(), theme.version.clone())),
                ),
                applied: theme.applied,
                busy: busy.as_deref() == Some(theme.id.as_str()),
                action: CardAction::Community(theme.id.clone()),
                corner: None,
            })
            .collect()
    }

    /// Your themes' cards: Save this look first while the look on screen isn't saved
    /// (and no name is being typed), then each saved look as a little Ghostex window. A saved look
    /// belongs to both setups' tabs, drawn in the setup on show.
    fn saved_cards(&self, values: &SettingsValues, light: bool) -> Vec<Card> {
        let themes = saved_themes(values);
        let current = themes.iter().any(|theme| is_current(theme, values));
        let mut cards = Vec::new();
        if !current && !self.naming_new_theme() {
            cards.push(Card {
                key: "save-look".to_string(),
                name: "Save this look".to_string(),
                author: String::new(),
                byline: "Keep it under Your themes".to_string(),
                description: String::new(),
                credits: None,
                dark: !light,
                picture: CardPicture::SaveLook,
                applied: false,
                busy: false,
                action: CardAction::SaveLook,
                corner: None,
            });
        }
        for theme in themes {
            cards.push(Card {
                key: format!("saved-{}", theme.id),
                applied: is_current(&theme, values),
                byline: saved_on(theme.saved_at()),
                author: String::new(),
                description: String::new(),
                credits: None,
                dark: !light,
                picture: CardPicture::Saved(theme.clone()),
                busy: false,
                action: CardAction::Saved(theme.id.clone()),
                name: theme.name.clone(),
                corner: Some(Corner::Menu(theme)),
            });
        }
        cards
    }

    /// A card's picture, `height` tall: the theme as a little Ghostex window.
    fn card_picture(
        &mut self,
        picture: &CardPicture,
        dark: bool,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match picture {
            CardPicture::BuiltIn(theme) => theme_preview(
                &gallery_theme_values(theme),
                dark,
                &mut |id| self.artwork_thumbnail(id),
                height,
                0.0,
                cx,
            ),
            CardPicture::Community(values, artwork) => {
                let thumbnail = artwork
                    .as_ref()
                    .and_then(|(id, version)| self.community_thumbnail(id, version, cx));
                community_theme_preview(values, dark, thumbnail, height, 0.0, cx)
            }
            CardPicture::Saved(theme) => {
                let values = self.store.read(cx).raw_values();
                self.saved_theme_preview(theme, &values, !dark, height, cx)
            }
            CardPicture::SaveLook => save_look_picture(),
        }
    }

    /// One click on a card: the look on screen is kept first (once), then the theme applies.
    fn press_card(&mut self, action: &CardAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_gallery.busy.is_some() || self.community.busy.is_some() {
            return;
        }
        match action {
            CardAction::BuiltIn(id) => {
                self.theme_asked(ThemeSource::BuiltIn(id.clone()), cx);
                self.keep_look_before_trying(cx);
                self.apply_gallery_theme(id, cx);
            }
            CardAction::Community(id) => {
                self.theme_asked(ThemeSource::Community(id.clone()), cx);
                self.keep_look_before_trying(cx);
                self.apply_community_theme(id, cx);
            }
            CardAction::Saved(id) => {
                self.theme_asked(ThemeSource::Saved(id.clone()), cx);
                self.switch_to_saved_theme(id, cx);
                self.theme_answered(true, cx);
            }
            CardAction::SaveLook => self.start_naming(None, window, cx),
        }
    }

    /// The library: the toolbar (tabs, search, page arrows), then one row of the setup's cards (or
    /// what the Community tab is waiting on), then the trial bar, the name field or the Submit form
    /// under them. `searching` shows Your themes alone, for a Settings search hit on it.
    pub(super) fn theme_library(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        searching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ensure_library_search(window, cx);
        let tab = if searching {
            LibraryTab::Yours
        } else {
            self.library.tab
        };
        let community_on = self.community.applied_theme().is_some();
        let query = if searching {
            String::new()
        } else {
            self.library.query.clone()
        };
        let light = self.store.read(cx).setup_light();
        let width = self.library.width.get();
        // Saved themes and the look from before trying are whole looks (both setups), so they are
        // read from the saved settings, not the setup on show.
        let raw = self.store.read(cx).raw_values();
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
        let yours: Vec<Card> = self
            .saved_cards(&raw, light)
            .into_iter()
            .filter(|card| card.matches(&query, light))
            .collect();
        let community_count = late_count(self.community.is_ready().then_some(community.len()));
        let saved_count = saved_themes(&raw).len();
        let tabs = [
            ModalRailItem {
                label: "Built-in".into(),
                trailing: Some(built_in.len().to_string().into()),
                dot: None,
            },
            ModalRailItem {
                label: "Community".into(),
                trailing: Some(community_count.into()),
                dot: None,
            },
            ModalRailItem {
                label: "Your themes".into(),
                trailing: Some(saved_count.to_string().into()),
                dot: None,
            },
        ];
        let selected = match tab {
            LibraryTab::BuiltIn => 0,
            LibraryTab::Community => 1,
            LibraryTab::Yours => 2,
        };
        let pick = |page: &mut Self, index: usize, cx: &mut Context<Self>| {
            page.set_library_tab(
                match index {
                    1 => LibraryTab::Community,
                    2 => LibraryTab::Yours,
                    _ => LibraryTab::BuiltIn,
                },
                cx,
            );
        };
        let tab_strip = (!searching).then(|| {
            if width < TABS_BESIDE_FROM {
                // The list rows' segments, which wrap.
                let options: Vec<SettingOption> = tabs
                    .iter()
                    .enumerate()
                    .map(|(index, item)| SettingOption {
                        label: format!(
                            "{} {}",
                            ghostex_i18n::tr(&item.label),
                            item.trailing.as_deref().unwrap_or_default()
                        ),
                        value: index.to_string(),
                    })
                    .collect();
                return settings_segmented(
                    p,
                    "theme-library-tabs",
                    &options,
                    Some(options[selected].value.as_str()),
                    move |page: &mut Self, value, _window, cx| {
                        pick(page, value.parse().unwrap_or_default(), cx)
                    },
                    cx,
                );
            }
            modal_bordered_segmented_control(
                p.foreground,
                p.hairline,
                p.muted,
                "theme-library-tabs",
                &tabs,
                selected,
                move |page: &mut Self, index, _window, cx| pick(page, index, cx),
                cx,
            )
            .into_any_element()
        });
        let (columns, _) = grid_columns(width);
        let shown = match tab {
            LibraryTab::BuiltIn => built_in,
            LibraryTab::Community => community,
            LibraryTab::Yours => yours,
        };
        let per_page = columns * grid_rows(p);
        let pages = shown.len().div_ceil(per_page).max(1);
        if self.library.opened_for != Some((tab, light)) {
            // Opened (or switched tab or setup): go to the page holding the applied theme.
            let applied = shown.iter().position(|card| card.applied);
            self.library.page = applied.map_or(0, |index| index / per_page);
            if tab != LibraryTab::Community
                || matches!(self.community.catalog, CatalogState::Ready(_))
            {
                self.library.opened_for = Some((tab, light));
            }
        }
        self.library.page = self.library.page.min(pages - 1);
        let page = self.library.page;
        let pager = library_pager(p, page, pages, cx);
        let search = (!searching)
            .then(|| self.library.search.clone())
            .flatten()
            .map(|input| {
                div()
                    .flex_1()
                    .min_w(px(120.0))
                    .child(settings_text_input(p, &input, None, false, window, cx))
            });
        let tools = h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(10.0))
            .items_center()
            .children(tab_strip)
            .children(search)
            .when(searching, |this| {
                this.child(
                    div()
                        .flex_1()
                        .text_size(px(13.0))
                        .line_height(px(19.0))
                        .text_color(hsla(p.foreground))
                        .child(ghostex_i18n::tr("Your themes")),
                )
            })
            .child(pager)
            .into_any_element();
        let body = match tab {
            LibraryTab::BuiltIn => self.library_grid(p, shown, width, page, cx),
            // The first look is being named: there is nothing to list yet.
            LibraryTab::Yours if shown.is_empty() && self.naming_new_theme() => {
                library_note(p, "Name this look to keep it here.", None)
            }
            LibraryTab::Yours if shown.is_empty() => {
                library_note(p, "No saved themes match.", None)
            }
            LibraryTab::Yours => self.library_grid(p, shown, width, page, cx),
            LibraryTab::Community => match &self.community.catalog {
                CatalogState::Ready(themes) if themes.is_empty() => {
                    library_note(p, "No community themes yet.", None)
                }
                CatalogState::Ready(_) => self.library_grid(p, shown, width, page, cx),
                CatalogState::Idle | CatalogState::Loading => loading_cards(p, width),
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
                        &format!(
                            "{} {reason}",
                            ghostex_i18n::tr("Community themes didn’t load.")
                        ),
                        Some(retry),
                    )
                }
            },
        };
        let footer = (tab == LibraryTab::Community).then(|| {
            div()
                .w_full()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(hsla(p.muted))
                .child(ghostex_i18n::tr(
                    "Made a look you like? Save it in Your themes, then pick Submit to Community themes from its \u{22ef} menu.",
                ))
        });
        // Under the cards: the name field, the Submit form, or the trial bar, one at a time.
        let under = match self.user_themes_under_grid(p, &raw, window, cx) {
            Some(element) => Some(element),
            None => self.trial_bar(p, values, &raw, cx),
        };
        let measured = self.library.width.clone();
        let entity = cx.entity_id();
        Some(
            v_flex()
                .relative()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .px(px(INSET))
                .pt(px(14.0))
                .pb(px(16.0))
                .child(tools)
                .child(
                    div()
                        .w_full()
                        .h(px(grid_area_height(p, width)))
                        .flex_shrink_0()
                        .child(body),
                )
                .children(under)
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

    /// Page `page` of the cards, `width` wide: as many columns as fit (up to four), in
    /// one row, or two in the pop-up.
    fn library_grid(
        &mut self,
        p: &SettingsPalette,
        cards: Vec<Card>,
        width: f32,
        page: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if cards.is_empty() {
            return library_note(p, "No themes match.", None);
        }
        let (columns, card_width) = grid_columns(width);
        let picture_height = (card_width * PICTURE_RATIO).round();
        let any_busy = self.prompt_gallery.busy.is_some() || self.community.busy.is_some();
        let per_page = columns * grid_rows(p);
        let mut cards = cards
            .into_iter()
            .skip(page * per_page)
            .take(per_page)
            .peekable();
        let mut rows = Vec::with_capacity(grid_rows(p));
        while cards.peek().is_some() {
            let mut row = Vec::with_capacity(columns);
            for _ in 0..columns {
                let element = match cards.next() {
                    Some(card) => self.library_card(p, card, picture_height, any_busy, cx),
                    None => div().into_any_element(),
                };
                row.push(div().flex_1().min_w_0().child(element));
            }
            rows.push(h_flex().w_full().gap(px(GRID_GAP)).children(row));
        }
        v_flex()
            .id("theme-library-grid")
            .w_full()
            .gap(px(GRID_GAP))
            .children(rows)
            .into_any_element()
    }

    /// One card, pressed anywhere to apply its theme: the theme as a little window, its name with a moon or sun, the byline, the credit line, and Applied (or
    /// Applying…). Make it your own or a saved theme's ⋯ floats over the picture on hover.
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
        let mut corner_pinned = false;
        let corner = card.corner.map(|corner| match corner {
            Corner::MakeOwn(prompt) => {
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
                        move |page: &mut Self, window, cx| {
                            page.ask_agent_to_theme(&draft, window, cx)
                        },
                        cx,
                    ),
                ))
                .into_any_element()
            }
            Corner::Menu(theme) => {
                corner_pinned = self.saved_menu_open(&theme.id);
                self.saved_theme_menu(p, &theme, cx)
            }
        });
        let drawn = self.card_picture(&card.picture, card.dark, picture_height, cx);
        let picture = div()
            .relative()
            .w_full()
            .h(px(picture_height))
            .border_b_1()
            .border_color(hsla(rim))
            .bg(hsla(p.raised))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .overflow_hidden()
                    .rounded_t(px(9.0))
                    .when(card.busy, |this| this.opacity(0.55))
                    .child(drawn),
            )
            .when_some(corner, |this, corner| {
                this.child(
                    div()
                        .absolute()
                        .top(px(6.0))
                        .right(px(6.0))
                        .when(!corner_pinned, |this| {
                            this.opacity(0.0)
                                .group_hover(group.clone(), |this| this.opacity(1.0))
                        })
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
                // The pop-up's narrow cards keep the room for the name: the check says it.
                .when(!(p.narrow && card.applied), |this| {
                    this.child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(p.muted))
                            .child(crate::app::window::native_modal_kit::tr_text(
                                if card.applied {
                                    "Applied"
                                } else {
                                    "Applying\u{2026}"
                                },
                            )),
                    )
                })
        });
        let save_look = matches!(card.action, CardAction::SaveLook);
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
                            .when(!save_look, |this| {
                                this.child(
                                    settings_icon(
                                        if card.dark { ICON_DARK } else { ICON_LIGHT },
                                        12.0,
                                        p.muted,
                                    )
                                    .flex_shrink_0(),
                                )
                            })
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
            .h(px(meta_height(p)))
            .flex_shrink_0()
            .gap(px(6.0))
            .px(px(12.0))
            .pt(px(10.0))
            .pb(px(12.0))
            .child(heading)
            .when_some(
                card.credits.clone().filter(|_| !p.narrow),
                |this, credits| {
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
                },
            );
        let pressable = !card.applied && !any_busy;
        let action = card.action.clone();
        let label = match &card.action {
            CardAction::SaveLook => "Save this look under Your themes".to_string(),
            CardAction::Saved(_) => {
                ghostex_i18n::tr_args("Switch to {name}", &[("name", &card.name)])
            }
            _ if card.author.is_empty() => {
                ghostex_i18n::tr_args("Apply {name}", &[("name", &card.name)])
            }
            _ => ghostex_i18n::tr_args(
                "Apply {name} by {author}",
                &[("name", &card.name), ("author", &card.author)],
            ),
        };
        v_flex()
            .id(SharedString::from(format!("theme-card-{}", card.key)))
            .group(group)
            .role(gpui::Role::Button)
            .aria_label(SharedString::from(label))
            .aria_selected(card.applied)
            .w_full()
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(rim))
            .when(pressable, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(hsla(p.foreground_alpha(0.04))))
                    .on_click(cx.listener(move |page, _event, window, cx| {
                        page.press_card(&action, window, cx);
                    }))
            })
            .child(picture)
            .child(meta)
            .into_any_element()
    }

    /// Under the cards while a theme is being tried: Trying <name>, which look is kept, Go back
    /// and Keep <name>. Nothing once the look is settled.
    fn trial_bar(
        &mut self,
        p: &SettingsPalette,
        values: &SettingsValues,
        raw: &SettingsValues,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let kept = look_before_trying(raw)?;
        let saved = saved_themes(raw);
        // A saved theme's name before a built-in one's: Default matches any look without colours.
        let trying = self
            .community
            .applied_theme()
            .map(|theme| theme.name.clone())
            .or_else(|| {
                saved
                    .iter()
                    .find(|theme| is_current(theme, raw))
                    .map(|theme| theme.name.clone())
            })
            .or_else(|| {
                applied_theme(&gallery_themes(), values).map(|(theme, _, _)| theme.name.clone())
            });
        let kept_name = {
            let mut map: Map<String, Value> = raw.map().clone();
            map.extend(kept);
            let kept_values = SettingsValues::from_map(map);
            saved
                .iter()
                .find(|theme| is_current(theme, &kept_values))
                .map(|theme| theme.name.clone())
        };
        let title = match &trying {
            Some(name) => ghostex_i18n::tr_args("Trying {name}", &[("name", &name)]),
            None => "Trying a new look".to_string(),
        };
        let detail = match &kept_name {
            Some(name) => ghostex_i18n::tr_args(
                "Your look, {name}, is kept until you choose.",
                &[("name", &name)],
            ),
            None => "Your look is kept until you choose.".to_string(),
        };
        let go_back = settings_sized_button(
            p,
            "theme-trial-go-back",
            "Go back",
            Some("modals/settings/arrow-back-up.svg"),
            None,
            SizedButtonVariant::Secondary,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.back_to_look_before_trying(cx),
            cx,
        );
        let keep_label = match &trying {
            Some(name) => ghostex_i18n::tr_args("Keep {name}", &[("name", &name)]),
            None => "Keep this look".to_string(),
        };
        let keep = settings_sized_button(
            p,
            "theme-trial-keep",
            keep_label,
            Some("modals/settings/check.svg"),
            None,
            SizedButtonVariant::Secondary,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.forget_look_before_trying(cx),
            cx,
        );
        Some(
            h_flex()
                .id("theme-trial-bar")
                .w_full()
                // Narrow, the buttons go under the words.
                .flex_wrap()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(hsla(p.foreground_alpha(0.1)))
                .child(
                    v_flex()
                        .flex_1()
                        .flex_basis(px(200.0))
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(hsla(p.foreground))
                                .child(crate::app::window::native_modal_kit::tr_text(title)),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(17.0))
                                .text_color(hsla(p.muted))
                                .child(crate::app::window::native_modal_kit::tr_text(detail)),
                        ),
                )
                .child(go_back)
                .child(keep)
                .into_any_element(),
        )
    }
}

/// The Community tab while its list is on its way: a page of empty cards of the same size, so
/// nothing moves when the themes arrive.
fn loading_cards(p: &SettingsPalette, width: f32) -> AnyElement {
    let (columns, card_width) = grid_columns(width);
    let picture_height = (card_width * PICTURE_RATIO).round();
    let bar = |width: f32, height: f32| {
        div()
            .w(gpui::relative(width))
            .h(px(height))
            .rounded(px(3.0))
            .bg(hsla(p.foreground_alpha(0.07)))
    };
    let row = || {
        h_flex()
            .w_full()
            .gap(px(GRID_GAP))
            .children((0..columns).map(|_| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(hsla(p.foreground_alpha(0.1)))
                    .child(
                        div()
                            .w_full()
                            .h(px(picture_height))
                            .rounded_t(px(9.0))
                            .bg(hsla(p.foreground_alpha(0.04))),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .h(px(meta_height(p)))
                            .gap(px(8.0))
                            .px(px(12.0))
                            .pt(px(14.0))
                            .child(bar(0.6, 10.0))
                            .child(bar(0.4, 8.0)),
                    )
            }))
    };
    v_flex()
        .id("theme-library-loading")
        .role(gpui::Role::Status)
        .aria_label(SharedString::from(ghostex_i18n::tr(
            "Loading community themes\u{2026}",
        )))
        .w_full()
        .gap(px(GRID_GAP))
        .children((0..grid_rows(p)).map(|_| row()))
        .into_any_element()
}

/// Save this look's picture: a quiet + on a faint fill.
fn save_look_picture() -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(settings_icon(
            "modals/settings/plus.svg",
            18.0,
            gpui::Rgba {
                r: 0.6,
                g: 0.6,
                b: 0.6,
                a: 1.0,
            },
        ))
        .into_any_element()
}

/// The gallery's width from which its three tabs fit beside each other.
const TABS_BESIDE_FROM: f32 = 330.0;

/// How many columns fit in `width`, and how wide each card is.
fn grid_columns(width: f32) -> (usize, f32) {
    let columns =
        (((width + GRID_GAP) / (MIN_CARD_WIDTH + GRID_GAP)).floor() as usize).clamp(1, MAX_COLUMNS);
    (
        columns,
        (width - GRID_GAP * (columns as f32 - 1.0)) / columns as f32,
    )
}

fn grid_rows(p: &SettingsPalette) -> usize {
    if p.narrow { ROWS_NARROW } else { 1 }
}

fn meta_height(p: &SettingsPalette) -> f32 {
    if p.narrow {
        META_HEIGHT_NARROW
    } else {
        META_HEIGHT
    }
}

/// The grid's area: a page of cards at `width`, the same on every tab.
fn grid_area_height(p: &SettingsPalette, width: f32) -> f32 {
    let (_, card_width) = grid_columns(width);
    let row = (card_width * PICTURE_RATIO).round() + meta_height(p) + 2.0;
    let rows = grid_rows(p) as f32;
    row * rows + GRID_GAP * (rows - 1.0)
}

/// At the toolbar's end: the previous page arrow, "1 / 5" and the next page arrow.
pub(super) fn library_pager(
    p: &SettingsPalette,
    page: usize,
    pages: usize,
    cx: &mut Context<ThemeTab>,
) -> AnyElement {
    page_arrows(
        p,
        "theme-library",
        "Previous themes",
        "More themes",
        page,
        pages,
        |tab, step| {
            tab.library.page = tab.library.page.saturating_add_signed(step);
        },
        cx,
    )
}

/// Two page arrows with "1 / 5" between them; `turn` moves the page by -1 or 1.
pub(super) fn page_arrows(
    p: &SettingsPalette,
    id: &'static str,
    back_label: &'static str,
    next_label: &'static str,
    page: usize,
    pages: usize,
    turn: fn(&mut ThemeTab, isize),
    cx: &mut Context<ThemeTab>,
) -> AnyElement {
    let back = settings_icon_button(
        p,
        SharedString::from(format!("{id}-previous")),
        "modals/settings/chevron-left.svg",
        12.0,
        28.0,
        ButtonVariant::Outline,
        Some(back_label.into()),
        page == 0,
        move |page: &mut ThemeTab, _window, cx| {
            turn(page, -1);
            cx.notify();
        },
        cx,
    );
    let next = settings_icon_button(
        p,
        SharedString::from(format!("{id}-next")),
        "modals/settings/chevron-right.svg",
        12.0,
        28.0,
        ButtonVariant::Outline,
        Some(next_label.into()),
        page + 1 >= pages,
        move |page: &mut ThemeTab, _window, cx| {
            turn(page, 1);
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
                .min_w(px(40.0))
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
                .child(crate::app::window::native_modal_kit::tr_text(
                    text.to_string(),
                )),
        )
        .children(action)
        .into_any_element()
}
