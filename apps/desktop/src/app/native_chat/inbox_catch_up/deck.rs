//! One chat's Catch up as a deck of cards (`CardDeck`, look.rs).

use super::*;

impl CardDeck for NativeChatView {
    fn look(&self) -> &CatchUpLook {
        &self.board.catch_up_look
    }

    fn look_mut(&mut self) -> &mut CatchUpLook {
        &mut self.board.catch_up_look
    }

    fn deck_is_open(&self, _: &gpui::App) -> bool {
        self.inbox_catch_up().is_object()
    }

    fn cards_to_come(&self, _: &gpui::App) -> usize {
        self.inbox_catch_up()["listView"]["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|section| section["items"].as_array())
            .flatten()
            .filter(|item| item["state"] == "left")
            .count()
    }

    fn deck_list_width(&self) -> f32 {
        list::LIST_WIDTH
    }

    fn whole_tip(&self) -> &'static str {
        "Fill the window"
    }

    fn redraw_deck(&mut self, cx: &mut Context<Self>) {
        self.notify_composer(cx);
    }

    #[cfg(not(ghostex_web))]
    fn page_behind(&mut self) -> &mut look::PageBehind {
        &mut self.board.catch_up_page.behind
    }

    #[cfg(not(ghostex_web))]
    fn page_surface(&self) -> Option<gpui::Entity<crate::app::element::CefSurface>> {
        self.board.catch_up_page.surface.clone()
    }

    #[cfg(not(ghostex_web))]
    fn page_load_url(&self) -> &str {
        &self.board.catch_up_page.load_url
    }

    /// What fills a page's card while there is no page to show: its picture, or a line that opens
    /// it in its own window.
    fn page_stand_in(
        &mut self,
        page: &PageCard<'_>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let picture = (!page.page_id.is_empty())
            .then(|| self.page_thumbnail(&page.page_id, page.url, false, p.light, cx))
            .flatten();
        if let Some((image, _)) = picture {
            return img(image)
                .size_full()
                .object_fit(gpui::ObjectFit::Cover)
                .into_any_element();
        }
        let open = page.open.clone();
        div()
            .id("inbox-catch-up-page-opening")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0 * s))
            .text_color(p.card_muted)
            .chat_cursor_pointer()
            .child(
                svg()
                    .path("titlebar/file.svg")
                    .size(px(22.0 * s))
                    .text_color(p.card_muted),
            )
            .child("Opening the page\u{2026}")
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_catch_up_page(&open, cx);
            }))
            .into_any_element()
    }
}
