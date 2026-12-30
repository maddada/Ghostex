//! What the page draws while the installed list and the Community catalog are still on their way
//! (fields/steady.rs): as many skeleton cards as each list had the last time, each as large as the
//! real one.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{skeleton, waiting_bar, waiting_name};
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;
use super::cards::{CARD_MIN_HEIGHT, CARD_ROW_HEIGHT, CARD_SUB_ROW_HEIGHT, GridCell, icon_tile};
use super::data::{ExtensionFilter, InstalledExtension, filter_store};
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, App, Context, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_component::{h_flex, v_flex};

/// A list of cards that both answers bring, and how it is named in `SettingsStore::skeleton_rows`.
#[derive(Clone, Copy)]
pub(super) enum CardList {
    /// Staff picks > From the Community.
    Featured,
    /// The installed ones on the On tab.
    On,
    Installed,
    Community,
}

impl CardList {
    /// The number of its cards, and of those with a second row (an extension that opens somewhere).
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Featured => ("extensions/featured", "extensions/featuredOpen"),
            Self::On => ("extensions/on", "extensions/onOpen"),
            Self::Installed => ("extensions/installed", "extensions/installedOpen"),
            Self::Community => ("extensions/community", "extensions/communityOpen"),
        }
    }

    /// Its cards before it was ever read.
    fn likely(self) -> usize {
        match self {
            Self::On => 0,
            Self::Featured | Self::Installed => 1,
            Self::Community => 12,
        }
    }
}

/// A card that is still to come, as large as `grid_card`'s: quiet blocks for its icon and its
/// control, bars for its name and its line. `said` stands in the place of the line.
fn card_to_come(
    p: &SettingsPalette,
    index: usize,
    second_row: bool,
    said: Option<AnyElement>,
) -> AnyElement {
    let hairline = hsla(p.hairline);
    let control = div().w(px(64.0)).h(px(24.0));
    let line = said.unwrap_or_else(|| waiting_bar(p, 320.0, 17.0).into_any_element());
    v_flex()
        .w_full()
        .min_w_0()
        .min_h(px(CARD_MIN_HEIGHT))
        .justify_center()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .border_1()
        .border_color(hairline)
        .bg(hsla(p.raised))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .h(px(CARD_ROW_HEIGHT))
                .flex_shrink_0()
                .items_center()
                .gap(px(10.0))
                .child(skeleton(p, icon_tile(p, None, false)).flex_shrink_0())
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(waiting_name(p, index, 20.0))
                        .child(line),
                )
                .child(skeleton(p, control).flex_shrink_0()),
        )
        .when(second_row, |card| {
            card.child(
                h_flex()
                    .w_full()
                    .h(px(CARD_SUB_ROW_HEIGHT))
                    .mt(px(10.0))
                    .pt(px(1.0))
                    .flex_shrink_0()
                    .items_center()
                    .border_t_1()
                    .border_color(hairline)
                    .child(waiting_bar(p, 200.0, 18.0)),
            )
        })
        .into_any_element()
}

impl ExtensionsTab {
    /// How many cards of `list` are still to come.
    pub(super) fn cards_coming(&self, list: CardList, cx: &App) -> usize {
        // The installed ones don't need the catalog.
        let known = matches!(list, CardList::On | CardList::Installed) && self.browser.fresh;
        if known || !self.browser.unread() || self.page_filter(cx).is_active() {
            return 0;
        }
        self.store
            .read(cx)
            .skeleton_rows(list.names().0, list.likely())
    }

    /// The cards of `list` while they are still to come. `said` stands in the first one.
    pub(super) fn cards_to_come(
        &self,
        p: &SettingsPalette,
        list: CardList,
        said: Option<AnyElement>,
        cx: &App,
    ) -> Vec<GridCell> {
        let second_rows = self.store.read(cx).skeleton_rows(list.names().1, 0);
        let mut said = said;
        (0..self.cards_coming(list, cx))
            .map(|index| GridCell::card(card_to_come(p, index, index < second_rows, said.take())))
            .collect()
    }

    /// Keeps how many cards each list has, once this visit read both: only the numbers.
    pub(super) fn remember_cards(&self, cx: &mut Context<Self>) {
        if !self.browser.fresh || self.browser.catalog.is_none() {
            return;
        }
        let all = ExtensionFilter::default();
        let installed = &self.browser.installed;
        let (_, community) = filter_store(&all, self.browser.catalog_entries(), installed);
        let opens = |extension: &&InstalledExtension| extension.opens();
        let on = || installed.iter().filter(|extension| extension.enabled());
        let featured = self.featured_store_entries(&all);
        let featured_open = (featured.iter())
            .filter_map(|entry| self.browser.installed_extension(&entry.name()))
            .filter(opens)
            .count();
        let lists = [
            (CardList::Featured, featured.len(), featured_open),
            (CardList::On, on().count(), on().filter(opens).count()),
            (
                CardList::Installed,
                installed.len(),
                installed.iter().filter(opens).count(),
            ),
            (CardList::Community, community.len(), 0),
        ];
        self.store.update(cx, |store, cx| {
            for (list, cards, second_rows) in lists {
                let names = list.names();
                store.remember_rows(names.0, cards, cx);
                store.remember_rows(names.1, second_rows, cx);
            }
        });
    }
}
