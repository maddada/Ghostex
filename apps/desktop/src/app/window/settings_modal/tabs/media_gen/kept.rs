//! "Where everything is kept": the computer that has the keys, the limits and the pictures, and the
//! folder on it.
use super::super::super::fields::{
    ButtonVariant, ComputerDropdownLook, ComputerOption, card_inset, computer_dropdown,
    settings_button, settings_list_item_wrapped, settings_section, settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::cost::wrapped_row;
use super::services::{cancel_button, form_buttons, quiet};
use super::snapshot::{MainComputer, Snapshot};
use super::{
    FolderForm, LINE, MediaGenTab, OpenForm, SAVE_TIMEOUT, control_to_come, words_to_come,
};
use gpui::{
    AnyElement, AppContext as _, Context, Div, IntoElement as _, ParentElement as _, Styled as _,
    Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

const COMPUTER_WIDTH: f32 = 220.0;

impl MediaGenTab {
    pub(super) fn kept_section(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        gallery: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let start = gallery.is_some();
        let mut rows: Vec<AnyElement> = gallery.into_iter().collect();
        if let Some(dropdown) = self.computer_picker(p, media, window, cx) {
            rows.push(wrapped_row(
                p,
                "Computer",
                if start {
                    "Your keys, limit and pictures go there. Your other computers use them from it."
                } else {
                    "Your keys, limit and pictures are on it. Your other computers use them from there."
                }
                .into(),
                control_to_come(p, self.waiting(), dropdown),
            ));
        }
        if !start {
            let change = settings_button(
                p,
                "media-gen-change-folder",
                "Change…",
                None,
                ButtonVariant::Outline,
                self.until_read(cx),
                None,
                |page: &mut Self, window, cx| page.open_folder_form(window, cx),
                cx,
            );
            let folder =
                crate::app::screenshot_mode::masked_string(media.effective_output_dir.clone());
            let folder = if self.waiting() {
                words_to_come(p, folder.to_string(), 0.0, LINE, window)
            } else {
                folder.to_string().into_any_element()
            };
            rows.push(settings_list_item_wrapped(
                p,
                ghostex_i18n::tr("Folder").to_string(),
                folder,
                Some(change),
            ));
            if matches!(self.form, Some(OpenForm::Folder(_))) {
                rows.push(self.folder_form(p, media, window, cx));
            }
        }
        settings_section(p, "Where everything is kept", None, None, rows)
    }

    /// The computers to choose from; `None` while there is only this one.
    pub(super) fn computer_picker(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let main = media.computers()?;
        let picked = match main.pick.as_str() {
            "computer" if main.this_computer => "this",
            "computer" => main.server_id.as_str(),
            other => other,
        };
        Some(computer_dropdown(
            p,
            "media-gen-main-computer",
            computer_options(main),
            picked,
            ComputerDropdownLook::fixed(COMPUTER_WIDTH),
            |page: &mut Self, pick, _window, cx| page.set_main_computer(pick, cx),
            window,
            cx,
        ))
    }

    fn set_main_computer(&mut self, pick: String, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setMediaMainComputer",
            json!({ "pick": pick }),
            SAVE_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result {
                        Ok(_) => page.acted = true,
                        Err(error) => page.toast_error("The computer wasn't changed", &error, cx),
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    fn open_folder_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(media) = &self.media else {
            return;
        };
        let own = media.config.output_dir.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::app::window::native_modal_kit::tr_text(
                    "Leave empty for the usual folder",
                ))
                .default_value(own)
        });
        let enter = cx.subscribe_in(
            &input,
            window,
            |page: &mut Self, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    page.save_folder(cx);
                }
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.form = Some(OpenForm::Folder(FolderForm {
            input,
            _enter: enter,
        }));
        cx.notify();
    }

    fn folder_form(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(OpenForm::Folder(form)) = &self.form else {
            return div().into_any_element();
        };
        let input = form.input.clone();
        // A folder window shows this computer's folders only.
        let browse = (cfg!(not(ghostex_web)) && media.kept_elsewhere().is_none()).then(|| {
            settings_button(
                p,
                "media-gen-browse-folder",
                "Choose…",
                None,
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, window, cx| page.browse_folder(window, cx),
                cx,
            )
        });
        let cancel = cancel_button(p, false, cx);
        let save = settings_button(
            p,
            "media-gen-save-folder",
            "Save Folder",
            None,
            ButtonVariant::Primary,
            false,
            None,
            |page: &mut Self, _window, cx| page.save_folder(cx),
            cx,
        );
        card_inset(
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(quiet(
                    p,
                    ghostex_i18n::tr_args(
                        "A folder on {computer} for new pictures, videos and sounds. The ones you have stay where they are.",
                        &[("computer", &media.keeper())],
                    ),
                ))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(8.0))
                        .child(settings_text_input(p, &input, None, false, window, cx))
                        .children(browse),
                )
                .child(form_buttons(None, vec![cancel, save])),
        )
    }

    fn browse_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |page, window, cx| {
                if let Some(OpenForm::Folder(form)) = &page.form {
                    let path = path.to_string_lossy().into_owned();
                    form.input
                        .clone()
                        .update(cx, |input, cx| input.set_value(path, window, cx));
                }
            });
        })
        .detach();
    }

    fn save_folder(&mut self, cx: &mut Context<Self>) {
        let Some(OpenForm::Folder(form)) = &self.form else {
            return;
        };
        let folder = form.input.read(cx).value().trim().to_string();
        let folder = if folder.is_empty() {
            Value::Null
        } else {
            json!(folder)
        };
        self.form = None;
        self.change_config(json!({ "outputDir": folder }), cx);
    }
}

fn computer_options(main: &MainComputer) -> Vec<ComputerOption> {
    let auto = main.sync_main.as_ref().map_or_else(
        || ghostex_i18n::tr("Auto (this computer)").to_string(),
        |main| ghostex_i18n::tr_args("Auto ({computer})", &[("computer", &main.name)]),
    );
    let mut options = vec![
        ComputerOption::choice("auto", auto),
        // This computer first, whatever the answer's order is.
        ComputerOption {
            id: "this".to_string(),
            name: crate::host_name::local_computer_name(),
            icon: Some(crate::app::gx_chat::session_directory::machine_icon(
                ghostex_gx_core::LOCAL_MACHINE_ID,
            )),
            this_computer: true,
            unavailable: None,
        },
    ];
    options.extend(
        main.choices
            .iter()
            .filter(|choice| !choice.this_computer)
            .map(|choice| ComputerOption {
                // One that is away can still be picked, so it is named, not greyed.
                name: if choice.connected {
                    choice.name.clone()
                } else {
                    ghostex_i18n::tr_args("{name} (offline)", &[("name", &choice.name)])
                },
                icon: Some(crate::app::gx_chat::session_directory::computer_icon(
                    &choice.server_id,
                )),
                this_computer: false,
                unavailable: None,
                id: choice.server_id.clone(),
            }),
    );
    options
}
