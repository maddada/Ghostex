//! Whose chat is open: the name and face over it, and the head of its details panel
//! (native_chat/session_details/air.rs draws the panel).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyElement, Context, Hsla, Window};

use super::faces::{Face, GX_AI_COLOR, coordinator_face, ghost_color, gx_ai_face};
use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar_project_text_color;
use crate::app::model::agents_terminal_startup::runtime_sessions::TerminalSessionId;
use crate::app::native_chat::session_details::AirHead;
use crate::app::native_sidebar::gbots_rows::GbotLook;
use crate::app::native_sidebar::gbots_space::gbot_face;

/// Draws a face on a background, in a light or dark window, at a size.
type DrawFace = Rc<dyn Fn(Hsla, bool, f32) -> AnyElement>;

pub(super) struct OpenFace {
    pub(super) name: String,
    pub(super) face: Option<DrawFace>,
    /// What the face is drawn from.
    face_of: String,
    /// The project this chat stands for, as its main coordinator.
    project: Option<String>,
    color: Option<u32>,
}

impl GhostexGpuiApp {
    /// `None` without a chat.
    pub(super) fn gx_air_open_face(&self) -> Option<OpenFace> {
        let title = self.workarea_header_session_title();
        let open = self.gx_air_open_chat_place();
        let row_id = open.row_id;
        let list = self.gx_air.sidebar.list.clone();
        let index = list.all().position(|project| {
            open.starting.as_ref() == Some(&project.group_id)
                || row_id
                    .as_deref()
                    .is_some_and(|row_id| project.holds(row_id))
        });
        let project = index.and_then(|index| list.all().nth(index));
        let is_main = open.starting.is_some()
            || project
                .and_then(|project| project.main.as_ref())
                .is_some_and(|main| Some(main.row_id.as_str()) == row_id.as_deref());
        // Ghostex AI, or one of its older chats, which goes by its own title.
        let ai = list
            .ai_chats()
            .position(|chat| Some(chat.row_id.as_str()) == row_id.as_deref());
        if let Some(at) = ai {
            let is_ai = at == 0 && list.ai.is_some();
            return Some(OpenFace {
                name: match is_ai {
                    true => ghostex_gx_core::CHIEF_TITLE.to_string(),
                    false => title?,
                },
                face: Some(Rc::new(|behind, _, size| {
                    gx_ai_face(titlebar_project_text_color(), behind, size)
                })),
                face_of: "gx-ai".to_string(),
                project: None,
                color: Some(GX_AI_COLOR),
            });
        }
        let Some(project) = project else {
            return Some(OpenFace {
                name: title?,
                face: None,
                face_of: String::new(),
                project: None,
                color: None,
            });
        };
        let project = Arc::new(project.clone());
        if let Some(bot) = project.bot.clone() {
            let color = GbotLook::of(&bot).color;
            return Some(OpenFace {
                name: match is_main {
                    true => project.title.clone(),
                    false => title?,
                },
                face_of: format!("{bot:?}"),
                project: None,
                color: Some(u32::from(gpui::Rgba::from(color)) >> 8),
                face: Some(Rc::new(move |_, _, size| {
                    gbot_face(&GbotLook::of(&bot), size)
                })),
            });
        }
        // The main coordinator stands for its project, so it goes by the project's name.
        if is_main {
            let big = self.gx_air.big_face;
            return Some(OpenFace {
                name: project.title.clone(),
                face_of: format!(
                    "{big:?}{:?}{:?}{:?}",
                    project.ghost_color, project.icon_tile, project.icon_data_url
                ),
                project: Some(project.group_id.clone()),
                color: Some(ghost_color(&project)),
                face: Some(Rc::new(move |behind, light, size| {
                    Face::of(&project).draw(big, light, behind, size)
                })),
            });
        }
        let row_id = row_id?;
        Some(OpenFace {
            name: title?,
            face_of: format!("{row_id}{:?}", project.ghost_color),
            project: None,
            color: Some(ghost_color(&project)),
            face: Some(Rc::new(move |_, _, size| {
                coordinator_face(&project, &row_id, size)
            })),
        })
    }

    /// Tells the chats which of the two shows them, and the open one whose it is.
    pub(crate) fn sync_gx_air_chats(&self, cx: &mut Context<Self>) {
        let on = self.gx_air_on();
        let open = on.then(|| self.session_details_target_session()).flatten();
        for (session, chat) in &self.native_chat_views {
            let head = (open == Some(*session)).then(|| {
                let open = self.gx_air_open_face();
                open.map(|open| AirHead {
                    name: open.name,
                    project: open.project,
                    face: open.face,
                    face_of: open.face_of,
                    color: open.color,
                })
            });
            let head = head.flatten();
            chat.update(cx, |chat, cx| {
                if chat.in_gx_air != on {
                    chat.set_in_gx_air(on, cx);
                }
                // A chat that is not the open one keeps what it had, for its panel's way out.
                if !on || head.is_some() {
                    chat.set_air_head(head, cx);
                }
            });
        }
    }
    /// The round button of an empty message box: a call about its chat, or the open call moved to
    /// it, in the panel Gx Max's Voice Call shows.
    pub(crate) fn gx_air_talk(
        &mut self,
        session: TerminalSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.workspace_terminal_session_key(session)
            && let Some(target) = self.voice_call_target_for(key)
        {
            self.voice_call_about(target, window, cx);
        }
    }
}
