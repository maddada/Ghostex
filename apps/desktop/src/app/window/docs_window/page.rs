//! CDXC:GhostexDocs 2026-12-21 DECISION: Draw downloaded Markdown natively.
//! Keep all articles in the Docs window so changing pages needs no network round trip.
use super::super::native_modal_kit::hsla;
use super::model::{DOCS_SITE, page_url, route_of_path};
use super::view::{DocsWindowCommand, GpuiDocsWindow};
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use gpui_component::text::TextView;

impl GpuiDocsWindow {
    pub(super) fn article(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(page) = self
            .groups
            .iter()
            .flat_map(|g| &g.pages)
            .find(|p| p.route == self.route)
        else {
            let message = if self.groups.is_empty() {
                "Downloading the guide…"
            } else {
                "This article is unavailable. Choose another page."
            };
            return div().p_5().child(message).into_any_element();
        };
        if self.jump && self.section.is_some() {
            // GPUI resolves the target relative to the previous viewport. On a
            // deep link the first prepaint has no viewport yet.
            if self.article_scroll.bounds().size.height == px(0.) {
                cx.notify();
            } else {
                self.jump = false;
                if let Some(index) = page
                    .blocks
                    .iter()
                    .position(|(id, _)| !id.is_empty() && Some(id) == self.section.as_ref())
                {
                    self.article_scroll.scroll_to_top_of_item(index + 1);
                }
            }
        }
        let palette = &self.palette;
        let images = ghostex_paths::GhostexPaths::resolve()
            .config_dir
            .join("docs/images");
        let mut body = div()
            .id("docs-article")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.article_scroll)
            .rounded(px(10.))
            .border_1()
            .border_color(hsla(palette.hairline))
            .px(px(26.))
            .py(px(20.))
            .text_color(hsla(palette.foreground))
            .child(
                div()
                    .text_size(px(28.))
                    .line_height(px(36.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .pb_3()
                    .child(page.title.clone()),
            );
        for (i, (_, md)) in page.blocks.iter().enumerate() {
            let view = cx.weak_entity();
            let images = images.clone();
            let id = SharedString::from(format!("article-{}-{i}", page.route));
            let block = TextView::markdown(id, md.clone())
                .style(
                    gpui_component::text::TextViewStyle::default().strong_weight(FontWeight::BOLD),
                )
                .parse_synchronously(true)
                .scrollable(false)
                .selectable(true)
                .image_source(move |uri| {
                    let raw = uri.to_string();
                    let name = raw
                        .strip_prefix("images/")
                        .filter(|n| {
                            !n.starts_with('.')
                                && n.bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                        })
                        .unwrap_or("missing");
                    images.join(name).into()
                })
                .on_link_click(move |href, _, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        let link = href.as_ref();
                        let (path, hash) = link.split_once('#').unwrap_or((link, ""));
                        let section = (!hash.is_empty()).then(|| hash.to_string());
                        let route = if path.is_empty() {
                            this.route.clone()
                        } else if let Some(route) = path
                            .strip_prefix(DOCS_SITE)
                            .filter(|s| s.is_empty() || s.starts_with('/'))
                        {
                            route.trim_matches('/').to_string()
                        } else if let Some(route) = route_of_path(path) {
                            route
                        } else if path.starts_with("https://") || path.starts_with("http://") {
                            (this.host)(DocsWindowCommand::OpenExternal(link.to_string()), cx);
                            return;
                        } else if path.contains(':') || path.starts_with("//") {
                            return;
                        } else {
                            path.trim_matches('/').to_string()
                        };
                        if this
                            .groups
                            .iter()
                            .flat_map(|g| &g.pages)
                            .any(|p| p.route == route)
                        {
                            this.go_to(route, section, window, cx);
                        } else {
                            (this.host)(
                                DocsWindowCommand::OpenExternal(page_url(
                                    &route,
                                    section.as_deref(),
                                )),
                                cx,
                            );
                        }
                    });
                })
                .w_full()
                .min_w_0()
                .text_size(px(16.))
                .line_height(px(25.))
                .text_color(hsla(palette.foreground));
            body = body.child(div().w_full().pb_3().child(block));
        }
        body.into_any_element()
    }
}
