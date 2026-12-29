//! The cards under a message for the films, PDFs, documents and archives it links (`mediaFiles`,
//! packages/gx-chat-core/src/transcript/media_files.rs, with the user's decision). A click opens the
//! file as its link does, a right-click opens the link's menu, and Download saves it.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, relative, svg,
};
use serde_json::{Value, json};

use super::appearance::ChatAppearance;
use super::cursor::ChatCursor as _;
use super::file_actions::FileMenuExt as _;
use super::state::NativeChatView;
use super::transcript::text;

const CARD_WIDTH: f32 = 280.0;

impl NativeChatView {
    /// `at_end`: the message is a bubble on the right.
    pub(super) fn media_file_cards(
        &self,
        message: &Value,
        at_end: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let files = message["mediaFiles"]
            .as_array()
            .filter(|all| !all.is_empty())?;
        let s = p.scale;
        let id = text(message, "id");
        let mut row = div()
            .flex()
            .flex_wrap()
            .w_full()
            .min_w_0()
            .gap(px(6.0 * s))
            .py(px(2.0 * s))
            .when(at_end && !p.left_aligned(), |row| row.justify_end());
        for (index, file) in files.iter().enumerate() {
            row = row.child(self.media_file_card(&format!("{id}:{index}"), file, p, cx));
        }
        Some(row.into_any_element())
    }

    fn media_file_card(
        &self,
        id: &str,
        file: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let (path, name) = (text(file, "path"), text(file, "name"));
        let (icon, kind) = match file["kind"].as_str() {
            Some("Video") => ("titlebar/movie.svg", ghostex_i18n::tr("Video")),
            Some("Audio") => ("titlebar/music.svg", ghostex_i18n::tr("Audio")),
            Some("PDF") => ("titlebar/file-text.svg", "PDF"),
            Some("File") => ("titlebar/archive.svg", ghostex_i18n::tr("File")),
            _ => ("titlebar/file-text.svg", ghostex_i18n::tr("Document")),
        };
        let open = path.clone();
        div()
            .id(SharedString::from(format!("chat-media-file:{id}")))
            .role(gpui::Role::Button)
            .aria_label(format!("Open {name}"))
            .w(px(CARD_WIDTH * s))
            .max_w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.0 * s))
            .px(px(12.0 * s))
            .py(px(8.0 * s))
            .rounded(px(10.0 * s))
            .border_1()
            .border_color(p.border)
            .bg(p.card_panel)
            .chat_cursor_pointer()
            .hover(|card| card.border_color(p.muted.opacity(0.5)))
            .on_click(cx.listener(move |chat, _, _, cx| {
                cx.stop_propagation();
                chat.invoke(
                    json!({"type":"openMarkdownLink","href":open,"external":false}),
                    cx,
                );
            }))
            .file_menu(Some(path.clone()), cx)
            .child(
                svg()
                    .path(icon)
                    .size(px(20.0 * s))
                    .flex_none()
                    .text_color(p.muted),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .line_height(relative(1.35))
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px((13.0 * s).max(11.0)))
                            .text_color(p.foreground)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px((12.0 * s).max(11.0)))
                            .text_color(p.muted)
                            .child(kind),
                    ),
            )
            .children(self.file_download_press(&path, cx).map(|press| {
                crate::app::helpers::download_button::download_button(
                    format!("chat-media-file-download:{id}"),
                    &name,
                    p.muted,
                    s,
                    press,
                )
            }))
            .into_any_element()
    }
}
