//! What a web view shows in place of its page while the web runtime is still loading (only its
//! short loading line), its download failed (with a Try again link) or it failed to start (with
//! Retry and Details) (CDXC:CefRuntime 2026-12-03 in app/helpers/web_runtime.rs and
//! app/web_runtime_install.rs).

use gpui::AnyElement;
use gpui::FontWeight;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Styled as _;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui_component::h_flex;

use crate::app::core::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::helpers::web_runtime::*;
use crate::app::model::project_editor_placeholders::*;
use crate::app::model::titlebar_mode::*;
use crate::app::render::sleeping_card::{view_card_button, view_card_frame};

/// The button that opens and closes a failure's exact reason, on every card and dialog that
/// shows the failure.
pub(crate) fn web_runtime_details_button_label(shown: bool) -> &'static str {
    if shown { "Hide details" } else { "Details" }
}

/// The failed download's Try again (Install it again once the user uninstalled the runtime): plain
/// underlined text, not a button, so it stays as calm as the loading line it replaces. The caller
/// adds its press.
pub(crate) fn web_runtime_try_again_link(
    id: impl Into<gpui::ElementId>,
    color: gpui::Hsla,
    text_size: gpui::Pixels,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor_pointer()
        .text_size(text_size)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .underline()
        .hover(|this| this.opacity(0.8))
        .child(
            ghostex_i18n::tr(
                web_runtime_download_failure()
                    .map(web_runtime_try_again_label)
                    .unwrap_or(WEB_RUNTIME_TRY_AGAIN),
            )
            .to_string(),
        )
}

impl GhostexGpuiApp {
    /// Details / Hide details on a failed web runtime card: every view that shows it follows.
    pub(crate) fn toggle_web_runtime_details(&mut self, cx: &mut gpui::Context<Self>) {
        toggle_web_runtime_details();
        self.refresh_web_runtime_views(cx);
    }

    /// The whole-view prompt for the web view `mode`, or `None` while the runtime can show pages.
    pub(crate) fn web_runtime_placeholder_signature(
        &self,
        mode: TitlebarMode,
    ) -> Option<ProjectEditorPlaceholderSignature> {
        let prompt = web_runtime_install_prompt()?;
        let mut actions = Vec::new();
        if prompt.action == Some(WebRuntimePromptAction::Retry) {
            if prompt.details_shown.is_some() {
                actions.push(ProjectEditorPlaceholderAction::ToggleWebRuntimeDetails);
            }
            actions.push(ProjectEditorPlaceholderAction::RetryWebRuntime);
        }
        if prompt.action == Some(WebRuntimePromptAction::TryDownloadAgain) {
            actions.push(ProjectEditorPlaceholderAction::TryWebRuntimeDownloadAgain);
        }
        Some(ProjectEditorPlaceholderSignature {
            mode,
            title: prompt.title,
            message: prompt.message,
            actions,
        })
    }

    /// The same card inside part of a view: an HTML file, drawing or media file in Files (which
    /// adds its Open in system app button), or a titlebar extension popup.
    pub(crate) fn render_web_runtime_prompt_card(
        &self,
        id: &'static str,
        prompt: WebRuntimePrompt,
        open_path: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let ink = chrome_ink();
        let mut buttons = h_flex()
            .mt(px(20.0))
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(8.0));
        if let Some(path) = open_path {
            buttons = buttons.child(
                view_card_button("Open in system app")
                    .id("ghostex-gpui-web-runtime-open-system-app")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.native_docs_open_with_system_app(&path, cx);
                        }),
                    ),
            );
        }
        if let Some(shown) = prompt.details_shown {
            buttons = buttons.child(
                view_card_button(web_runtime_details_button_label(shown))
                    .id("ghostex-gpui-web-runtime-details")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.toggle_web_runtime_details(cx);
                        }),
                    ),
            );
        }
        if prompt.action == Some(WebRuntimePromptAction::Retry) {
            buttons = buttons.child(
                view_card_button("Retry")
                    .id("ghostex-gpui-web-runtime-retry")
                    .bg(ink.opacity(0.14))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.retry_web_runtime(cx);
                        }),
                    ),
            );
        }
        let try_again =
            (prompt.action == Some(WebRuntimePromptAction::TryDownloadAgain)).then(|| {
                // Several cards can show at once (the work area, Files, a titlebar popup), so
                // the link's id comes from the card's own.
                web_runtime_try_again_link(
                    format!("{id}-try-again"),
                    ink.opacity(0.9).into(),
                    px(12.5),
                )
                .mt(px(10.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.try_web_runtime_download_again(cx);
                    }),
                )
            });
        let has_title = prompt.title.is_some();
        div()
            .id(id)
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.0))
            .child(
                view_card_frame()
                    .text_center()
                    .child(titlebar_svg_icon(
                        TitlebarMode::Browser.tab_icon(),
                        34.0,
                        ink.opacity(0.8).into(),
                    ))
                    .when_some(prompt.title, |this, title| {
                        this.child(
                            div()
                                .mt(px(8.0))
                                .text_center()
                                .text_size(px(15.0))
                                .line_height(px(21.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ink.opacity(0.9))
                                .child(crate::app::screenshot_mode::masked_string(title)),
                        )
                    })
                    .child(
                        div()
                            .mt(px(if has_title { 6.0 } else { 10.0 }))
                            .max_w_full()
                            .text_center()
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .text_color(ink.opacity(0.55))
                            .child(crate::app::screenshot_mode::masked_string(prompt.message)),
                    )
                    .children(try_again)
                    .child(buttons),
            )
            .into_any_element()
    }
}
