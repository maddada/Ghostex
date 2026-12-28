#[path = "../../app/app_zoom.rs"]
pub(crate) mod app_zoom;
pub(crate) mod native_chat {
    /// The picture measuring of `native_chat/image_viewer/render.rs`; the real file needs the chat.
    pub(crate) mod image_viewer {
        pub(crate) mod render {
            pub(crate) fn header_size(picture: &gpui::Image) -> Option<gpui::Size<gpui::Pixels>> {
                let reader =
                    image::ImageReader::new(std::io::Cursor::new(picture.bytes.as_slice()))
                        .with_guessed_format()
                        .ok()?;
                let (width, height) = reader.into_dimensions().ok()?;
                (width > 0 && height > 0)
                    .then(|| gpui::size(gpui::px(width as f32), gpui::px(height as f32)))
            }
        }
    }
    pub(crate) mod fonts {
        pub(crate) const CHAT_MONO: &str = "JetBrainsMono Nerd Font";
    }
    pub(crate) mod markdown_style {
        use gpui_component::highlighter::HighlightTheme;
        use std::sync::{Arc, LazyLock};

        #[derive(serde::Deserialize)]
        struct CodeThemes {
            dark: HighlightTheme,
            light: HighlightTheme,
        }

        static THEMES: LazyLock<(Arc<HighlightTheme>, Arc<HighlightTheme>)> = LazyLock::new(|| {
            let themes: CodeThemes = serde_json::from_str(include_str!(
                "../../../../../packages/gx-chat-core/visual/code-theme.json"
            ))
            .expect("shared code theme");
            (Arc::new(themes.dark), Arc::new(themes.light))
        });

        pub(crate) fn highlight_theme(light: bool) -> Arc<HighlightTheme> {
            if light {
                THEMES.1.clone()
            } else {
                THEMES.0.clone()
            }
        }
    }
}
#[path = "drawings.rs"]
pub(crate) mod drawings;
#[path = "helpers.rs"]
pub(crate) mod helpers;
#[path = "native_docs.rs"]
pub(crate) mod native_docs;
#[path = "window.rs"]
pub(crate) mod window;

/// The link menu (app/link_menu.rs), which the preview leaves out.
pub(crate) mod link_menu {
    pub(crate) fn open_link(url: &str, _computer: Option<String>, cx: &mut gpui::App) {
        cx.open_url(url);
    }

    pub(crate) fn text_view_link_menu(
        _computer: Option<String>,
    ) -> impl Fn(&str, gpui::Modifiers, &mut gpui::Window, &mut gpui::App) + Send + Sync + 'static
    {
        |_, _, _, _| {}
    }
}

/// Broadcast mode (app/screenshot_mode.rs): the preview reads no settings, so it is always off.
#[allow(dead_code)]
pub(crate) mod screenshot_mode {
    pub(crate) fn screenshot_mode_on() -> bool {
        false
    }

    pub(crate) fn mask_for_screen(text: &str) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(text)
    }

    pub(crate) fn masked_string(text: impl Into<String>) -> String {
        text.into()
    }

    pub(crate) fn masked_markdown(text: &str) -> (String, Option<String>) {
        (text.to_string(), None)
    }

    pub(crate) fn real_href(_shown: &str, _real: Option<&str>, href: &str) -> String {
        href.to_string()
    }

    pub(crate) fn tooltip(
        text: impl Into<gpui_component::text::Text>,
    ) -> gpui_component::tooltip::Tooltip {
        gpui_component::tooltip::Tooltip::new(text)
    }
}

/// Broadcast mode's private values (app/broadcast_known_values.rs): the preview registers none.
#[allow(dead_code)]
pub(crate) mod broadcast_known_values {
    pub(crate) fn contribute(
        _source: &'static str,
        _values: impl IntoIterator<Item = ghostex_gx_chat_core::screen_mask::KnownValue>,
    ) {
    }

    pub(crate) fn values<'a>(
        _texts: impl IntoIterator<Item = &'a str>,
    ) -> Vec<ghostex_gx_chat_core::screen_mask::KnownValue> {
        Vec::new()
    }
}
