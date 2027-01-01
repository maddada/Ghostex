//! Gx Air's first start: the window over an empty Gx Air (window/onboarding/air.rs), and the project
//! made from what the user wants to do first.

use std::path::Path;

use ghostex_gx_core::MachineId;
use ghostex_gx_protocol::ProjectIconTile;
use gpui::{AnyElement, Context, Hsla};
use serde_json::json;

use super::faces::{BigFace, Face};
use super::name_and_face::NameAndFace;
use super::projects::in_home;
use crate::GhostexGpuiApp;
use crate::app::window::new_project_folder;
use crate::app::window::onboarding::{AirFace, FirstProject};

pub(crate) fn draw_first_start_face(
    face: AirFace,
    light: bool,
    behind: Hsla,
    size: f32,
) -> AnyElement {
    let Some(icon) = face.icon else {
        return super::faces::ghost(face.color, face.expression, size);
    };
    let tile = ProjectIconTile {
        icon: Some(icon.to_string()),
        color: None,
        letter: None,
    };
    Face {
        color: face.color,
        expression: face.expression,
        title: "",
        tile: Some(&tile),
        picture: None,
    }
    .draw(BigFace::Ghost, light, behind, size)
}

impl GhostexGpuiApp {
    /// Gx Air was just picked. With a project on any computer there is nothing to start with.
    pub(super) fn gx_air_first_start(&mut self, cx: &mut Context<Self>) {
        let read = self.gx_store.core.presentation();
        let empty = self.gx_air.sidebar.list.projects().next().is_none();
        if read.loaded(&MachineId::Local).is_some() && empty {
            self.open_gx_air_first_start(cx);
        }
    }

    pub(crate) fn gx_air_make_first_project(
        &mut self,
        first: FirstProject,
        cx: &mut Context<Self>,
    ) {
        let parent = self.gx_air_projects_parent();
        // A folder that is there may hold something else.
        let taken = |name: &str| {
            let folder = new_project_folder(&parent.folder, name);
            Path::new(&in_home(&folder)).exists()
        };
        let name = std::iter::once(first.name.clone())
            .chain((2..100).map(|number| format!("{} {number}", first.name)))
            .find(|name| !taken(name))
            .unwrap_or(first.name);
        let made = NameAndFace {
            name,
            icon: first.face.map(|(icon, color)| {
                json!({
                    "kind": "tabler",
                    "icon": icon,
                    "ghostColor": format!("#{color:06x}"),
                })
            }),
        };
        self.gx_air_add_project(
            &parent,
            made,
            Some(first.request),
            |app, result, cx| match result {
                Ok(()) => app.close_gpui_onboarding_window(cx),
                Err(error) => {
                    app.update_gpui_onboarding(cx, |view, cx| {
                        view.first_project_refused(error, cx)
                    });
                }
            },
            cx,
        );
    }
}
