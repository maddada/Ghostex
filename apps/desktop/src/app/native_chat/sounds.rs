//! The players under a message: the sounds an agent's tool made and the sound files the message
//! links (`sounds`, packages/gx-chat-core/src/transcript/sounds.rs). The player itself is the
//! app's one (`sound_player/`), with Download; a right-click on it opens the menu of a file link.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use serde_json::Value;

use super::appearance::ChatAppearance;
use super::file_actions::FileMenuExt as _;
use super::state::{NativeChatConfig, NativeChatView};
use super::transcript::text;
use crate::app::helpers::download_button::DownloadPress;
use crate::app::sound_player::{SoundLoad, SoundLook, SoundSource, sound_player};

/// What the keys of a chat's sounds start with (`SoundStage::playing_key`).
pub(crate) fn chat_sound_prefix(machine_id: &str, project_id: &str, session_id: &str) -> String {
    format!("chat\n{machine_id}\n{project_id}\n{session_id}\n")
}

fn sound_look(p: &ChatAppearance) -> SoundLook {
    SoundLook {
        fill: p.card_panel,
        border: p.border,
        foreground: p.foreground,
        muted: p.muted,
        accent: p.control_primary,
        on_accent: p.background,
        error: p.error(),
        scale: p.scale,
        shows_name: true,
    }
}

impl NativeChatView {
    /// `at_end`: the message is a bubble on the right.
    pub(super) fn sound_players(
        &mut self,
        message: &Value,
        at_end: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sounds = message["sounds"].as_array().filter(|all| !all.is_empty())?;
        let s = p.scale;
        let mut column = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(6.0 * s))
            .py(px(2.0 * s));
        if at_end && !p.left_aligned() {
            column = column.items_end();
        }
        for (index, sound) in sounds.iter().enumerate() {
            let line = no_sound_line(sound);
            column = column.child(match (line, sound["path"].as_str()) {
                (None, Some(path)) => {
                    let id = format!("chat-sound:{}:{index}", text(message, "id"));
                    div()
                        .id(SharedString::from(id))
                        .w_full()
                        .max_w(px(420.0 * s))
                        .min_w_0()
                        .file_menu(Some(path.to_string()), cx)
                        .child(sound_player(
                            self.sound_source(path, sound)
                                .download(self.sound_download(path, sound, cx)),
                            sound_look(p),
                        ))
                        .into_any_element()
                }
                (line, _) => div()
                    .text_size(px(13.0 * s))
                    .text_color(p.muted)
                    .child(SharedString::from(line.unwrap_or_default()))
                    .into_any_element(),
            });
        }
        Some(column.into_any_element())
    }

    /// Download on a sound that is there already.
    fn sound_download(
        &self,
        path: &str,
        sound: &Value,
        cx: &Context<Self>,
    ) -> Option<DownloadPress> {
        (sound["state"] != "coming").then(|| self.file_download_press(path, cx))?
    }

    fn sound_source(&self, path: &str, sound: &Value) -> SoundSource {
        let NativeChatConfig {
            machine_id,
            project_id,
            session_id,
            shell_session_id,
            app,
            ..
        } = &self.config;
        let key = format!(
            "{}{path}",
            chat_sound_prefix(machine_id, project_id, session_id)
        );
        let name = sound["name"].as_str();
        let name = name.unwrap_or(ghostex_i18n::tr("Sound")).to_string();
        let length = sound["lengthMs"].as_u64().map(Duration::from_millis);
        let coming = sound["state"] == "coming";
        #[cfg(not(ghostex_web))]
        if machine_id == "local" && !coming && std::path::Path::new(path).is_absolute() {
            let file = crate::app::sound_player::SoundData::File(path.into());
            return SoundSource::new(key, name, SoundLoad::Ready(file)).length(length);
        }
        let path = path.to_string();
        #[cfg(ghostex_web)]
        let load = {
            let _ = (app, shell_session_id);
            let (project, session) = (project_id.clone(), session_id.clone());
            SoundLoad::Fetch(Rc::new(move |cx| {
                crate::app::chat_sounds::session_chat_sound(
                    project.clone(),
                    session.clone(),
                    path.clone(),
                    coming,
                    cx,
                )
            }))
        };
        #[cfg(not(ghostex_web))]
        let (app, session) = (app.clone(), *shell_session_id);
        #[cfg(not(ghostex_web))]
        let load = SoundLoad::Fetch(Rc::new(move |cx| {
            app.as_ref()
                .and_then(|app| {
                    app.update(cx, |app, cx| {
                        app.session_chat_sound(session, &path, coming, cx)
                    })
                    .ok()
                })
                .unwrap_or_else(|| {
                    gpui::Task::ready(Err(crate::app::sound_player::SoundFailure::Unreachable))
                })
        }));
        SoundSource::new(key, name, load).length(length)
    }
}

/// The line that stands where a sound could not be made or saved.
fn no_sound_line(sound: &Value) -> Option<String> {
    use ghostex_i18n::tr;
    if let Some(reason) = sound["failure"].as_str() {
        return Some(
            format!("{} {reason}", tr("The sound couldn't be made."))
                .trim()
                .to_string(),
        );
    }
    (sound["state"] == "ended" || sound["path"].is_null())
        .then(|| tr("The link to this sound ended before Ghostex could save it.").to_string())
}
