//! The file view: an instructions file, a skill's file or an agent's settings file in the editor,
//! who reads it, and what to do when it changed on disk since it was opened.
use super::super::native_modal_kit::hsla;
use super::editor::editor_body;
use super::library_ui::*;
use super::model::*;
use super::palette::HubPalette;
use super::widgets::*;
use super::window::{AgentsHubModalCommand, GpuiAgentsHubModalWindow};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{h_flex, v_flex};

impl GpuiAgentsHubModalWindow {
    pub(crate) fn render_file_view(
        &mut self,
        target: HubFileTarget,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hp = self.hp;
        let file = self.file.clone().unwrap_or_default();
        let ready = !file.loading
            && file.error.is_none()
            && self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.path == target.path);
        let actions = self.file_actions(&hp, &target, &file, ready, cx);
        let mut head = v_flex()
            .flex_shrink_0()
            .w_full()
            .px(px(24.0))
            .pt(px(18.0))
            .pb(px(14.0))
            .gap(px(10.0))
            .child(self.render_back(cx))
            .child(detail_head(
                &hp,
                Some(lead_icon(&hp, ICON_FILE_TEXT)),
                &target.title,
                &target.subtitle,
                actions,
            ));
        if target.instructions
            && let Some(library) = self.library.as_ref()
        {
            let names = agent_names(&target.readers, library);
            let mut text = if target.readers.is_empty() {
                "No agent reads this file here.".to_string()
            } else if target.subtitle.starts_with("~/") {
                format!("{names} read this file in every project.")
            } else {
                format!("{names} read this file when they work here.")
            };
            if ready && !file.exists {
                text.push_str(" It doesn't exist yet: Save creates it.");
            }
            head = head.child(info_strip(&hp, text));
        } else if ready && !file.exists {
            head = head.child(info_strip(
                &hp,
                "This file doesn't exist yet. Save creates it.",
            ));
        }
        if file.conflict.is_some() {
            head = head.child(self.conflict_strip(&hp, cx));
        }
        let body = if let Some(error) = file.error.clone() {
            empty_note(&hp, format!("Couldn't open this file. {error}"))
        } else if !ready {
            empty_note(&hp, "Opening the file…")
        } else {
            self.editor_or_cover(&hp, &target.path, cx)
        };
        page_frame(&hp)
            .child(head)
            .child(hairline(&hp))
            .child(v_flex().flex_1().min_h_0().w_full().child(body))
            .into_any_element()
    }

    /// The editor, or Broadcast mode's cover over a file that holds what looks like a secret.
    ///
    /// CDXC:ScreenshotMode 2026-12-16 WHY: MCP configs and hooks often hold API keys, and the
    /// editor can only draw its own buffer, so while Broadcast mode is on a file that holds
    /// something the screen mask finds (or is named like a secret file) is covered until Show
    /// this file (the plan's "mask in its editor, or cover the file").
    fn editor_or_cover(&self, hp: &HubPalette, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = self.editor.as_ref().map(|editor| editor.state.clone()) else {
            return empty_note(hp, "Opening the file…");
        };
        if crate::app::screenshot_mode::screenshot_mode_on() {
            use crate::app::broadcast_cover::{
                CoverKey, allow_broadcast_cover_key, broadcast_covers, broadcast_file_cover_card,
                secret_file_name,
            };
            let key = CoverKey::File(path.to_string());
            let text = editor.read(cx).value().to_string();
            let private = secret_file_name(path)
                || !ghostex_gx_chat_core::screen_mask::screen_spans(&text).is_empty();
            if private && broadcast_covers(&key) {
                return broadcast_file_cover_card(
                    "agents-hub-broadcast-cover".to_string(),
                    move |window, _cx| {
                        allow_broadcast_cover_key(key.clone());
                        window.refresh();
                    },
                )
                .into_any_element();
            }
        }
        editor_body(hp, &editor)
    }

    /// Copy path, Open folder, Open in the built-in editor, wrap, and Save.
    ///
    /// CDXC:AgentLauncher 2026-06-04-20:08:
    /// Editor toolbar actions are compact icon-only buttons with hover tooltips. Open File/Folder Location sits beside the built-in editor action so users can choose filesystem or in-app navigation. Refresh is gone with design A (2026-12-21): the file is read when it opens, and a save never writes over a change made on disk meanwhile.
    fn file_actions(
        &self,
        hp: &HubPalette,
        target: &HubFileTarget,
        file: &super::window::HubFileState,
        ready: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let dirty = self.editor.as_ref().is_some_and(|editor| editor.dirty);
        let copied = self.path_copied();
        let copy_path = target.path.clone();
        let folder_path = target.path.clone();
        let editor_path = target.path.clone();
        let can_save = ready && !file.saving && (dirty || !file.exists);
        let mut buttons = vec![
            toolbar_button(
                hp,
                "agents-hub-copy-path",
                if copied { ICON_CHECK } else { ICON_COPY },
                if copied {
                    "Path copied"
                } else {
                    "Copy file path"
                },
                false,
                move |this: &mut Self, _window, cx| this.copy_path(copy_path.clone(), cx),
                cx,
            ),
            toolbar_button(
                hp,
                "agents-hub-open-folder",
                ICON_FOLDER_OPEN,
                "Open containing folder",
                !file.exists,
                move |this: &mut Self, _window, cx| {
                    this.send(
                        AgentsHubModalCommand::OpenPath {
                            path: folder_path.clone(),
                        },
                        cx,
                    )
                },
                cx,
            ),
            toolbar_button(
                hp,
                "agents-hub-open-editor",
                ICON_EDIT,
                "Open in built-in editor",
                !file.exists,
                move |this: &mut Self, _window, cx| {
                    this.send(
                        AgentsHubModalCommand::OpenInBuiltInEditor {
                            file_path: editor_path.clone(),
                        },
                        cx,
                    )
                },
                cx,
            ),
            wrap_button(hp, self.word_wrap, cx),
            hub_button(
                hp,
                "agents-hub-save",
                HubButtonVariant::Quiet,
                HubButtonSize::Default,
                Some(ICON_SAVE),
                Some(SharedString::from(if file.saving {
                    "Saving…"
                } else {
                    "Save"
                })),
                !can_save,
                |this: &mut Self, window, cx| this.save_file(window, cx),
                cx,
            )
            .into_any_element(),
        ];
        // Open containing folder and the built-in editor are this computer's; the file isn't.
        if target.place.is_some() {
            buttons.drain(1..3);
        }
        buttons
    }

    /// The file changed on disk after it was opened: keep this text, or take the disk's.
    fn conflict_strip(&self, hp: &HubPalette, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .w_full()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(hp.warn_border()))
            .bg(hsla(hp.warn_fill()))
            .child(icon(ICON_ALERT, 16.0, hp.warn))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(hp.foreground))
                            .child("This file changed on disk"),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(hsla(hp.muted))
                            .child("It was saved somewhere else after you opened it. Keep yours, or use the one on disk."),
                    ),
            )
            .child(
                hub_button(
                    hp,
                    "agents-hub-conflict-theirs",
                    HubButtonVariant::Outline,
                    HubButtonSize::Small,
                    None,
                    Some(SharedString::from("Use the one on disk")),
                    false,
                    |this: &mut Self, window, cx| this.take_disk_version(window, cx),
                    cx,
                )
                .into_any_element(),
            )
            .child(
                hub_button(
                    hp,
                    "agents-hub-conflict-mine",
                    HubButtonVariant::Quiet,
                    HubButtonSize::Small,
                    None,
                    Some(SharedString::from("Keep yours")),
                    false,
                    |this: &mut Self, window, cx| this.keep_my_version(window, cx),
                    cx,
                )
                .into_any_element(),
            )
            .into_any_element()
    }
}

/// A 32px outline icon button (8px radius, the Hub hairline, muted glyph), the raised-hover fill
/// on hover, 40% opacity when disabled, and its label as a tooltip even while disabled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn toolbar_button(
    hp: &HubPalette,
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    disabled: bool,
    on_click: impl Fn(
        &mut GpuiAgentsHubModalWindow,
        &mut Window,
        &mut Context<GpuiAgentsHubModalWindow>,
    ) + 'static,
    cx: &mut Context<GpuiAgentsHubModalWindow>,
) -> AnyElement {
    let hover = hp.raised_hover;
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(hp.line))
        .when(disabled, |this| this.opacity(0.4))
        .when(!disabled, |this| {
            this.cursor_pointer()
                .hover(move |this| this.bg(hsla(hover)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    on_click(this, window, cx);
                }))
        })
        .tooltip(move |window, cx| crate::app::screenshot_mode::tooltip(label).build(window, cx))
        .child(icon(glyph, 16.0, hp.muted))
        .into_any_element()
}

/// The wrap toggle: [`toolbar_button`]'s shape with the raised fill while wrapping is on, and the
/// Files view's icon and tooltips.
fn wrap_button(
    hp: &HubPalette,
    word_wrap: bool,
    cx: &mut Context<GpuiAgentsHubModalWindow>,
) -> AnyElement {
    let hover = hp.raised_hover;
    div()
        .id("agents-hub-word-wrap")
        .flex_shrink_0()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(hp.line))
        .cursor_pointer()
        .when(word_wrap, |this| this.bg(hsla(hover)))
        .hover(move |this| this.bg(hsla(hover)))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.toggle_word_wrap(window, cx);
        }))
        .tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip(if word_wrap {
                "Turn off line wrapping"
            } else {
                "Wrap long lines"
            })
            .build(window, cx)
        })
        .child(icon(
            ICON_TEXT_WRAP,
            16.0,
            if word_wrap { hp.foreground } else { hp.muted },
        ))
        .into_any_element()
}
