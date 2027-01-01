//! The window with a project's name and face: a new project, and Name and face of one that is there.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: "no it's not per the single project that we pick the ghost or icon is big, this is in settings". So the window has the drawn colours and icons and no choice of which of the two is big.

use std::rc::Rc;

use ghostex_gx_air_core::AirProject;
use ghostex_gx_protocol::ProjectIconTile;
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BoxShadow, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, px, rgb,
};
use gpui_component::input::{Escape, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

use super::faces::{BigFace, COLORS, COLORS_BY_ITSELF, Face, ghost_color};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    MODAL_RADIUS_CONTROL, MODAL_SECTION_GAP, ModalButtonTone, ModalCornerClose, ModalFit,
    ModalPalette, PressExt as _, a11y_toggled, hsla, modal_action_button, modal_error,
    modal_footer, modal_header, modal_hint, modal_icon, modal_section_title, modal_shell,
    modal_text_input,
};
use crate::app::window::space_editor_modal::project_icon;
use crate::app::window::{new_project_folder, new_project_name_problem};

/// The icons as they were drawn, in two rows of six.
const ICONS: [&str; 12] = [
    "buildingStore",
    "leaf",
    "map",
    "book",
    "receipt",
    "camera",
    "shoppingCart",
    "music",
    "home",
    "star",
    "bolt",
    "messageCircle",
];
const PREVIEW: f32 = 72.0;

/// What the window is for.
pub(super) enum Subject {
    /// A new project: the folder it is made in, and how many projects there are.
    New {
        parent: String,
        projects: usize,
    },
    Known(AirProject),
}

/// What Create or Save asks for.
#[derive(Clone, Debug)]
pub(super) struct NameAndFace {
    pub(super) name: String,
    /// The `icon` of `/api/setProjectIcon`; `None` when the face was left as it is.
    pub(super) icon: Option<Value>,
}

/// What the window asks its host to do. It has closed itself, except after Create.
pub(super) enum NameAndFaceCommand {
    /// Create, after which the window stays until the project is made, or Save.
    Done(NameAndFace),
    /// Gx Max's Add Project, for a folder that is there or a project from the web.
    AddFolder,
    Cancel,
}

pub(super) type NameAndFaceHost = Rc<dyn Fn(NameAndFaceCommand, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    /// The one the project has, when it is none of [`ICONS`]: a picture, a letter or another icon.
    Own,
    Listed(&'static str),
}

pub(crate) struct GpuiNameAndFaceWindow {
    subject: Subject,
    host: NameAndFaceHost,
    palette: ModalPalette,
    big: BigFace,
    name: Entity<InputState>,
    color: u32,
    icon: Icon,
    /// The colour and icon the window opened on.
    opened: (u32, Icon),
    busy: bool,
    error: Option<String>,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _subscription: gpui::Subscription,
}

impl GpuiNameAndFaceWindow {
    pub(super) fn new(
        subject: Subject,
        big: BigFace,
        palette: ModalPalette,
        host: NameAndFaceHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (name, color, icon) = match &subject {
            // The next colour and icon, so that new projects do not all look alike.
            Subject::New { projects, .. } => (
                String::new(),
                COLORS[projects % COLORS_BY_ITSELF].0,
                Icon::Listed(ICONS[projects % ICONS.len()]),
            ),
            Subject::Known(project) => {
                let tile = project.icon_tile.as_ref();
                let listed = tile
                    .and_then(|tile| tile.icon.as_deref())
                    .and_then(|id| ICONS.into_iter().find(|listed| *listed == id));
                (
                    project.title.clone(),
                    ghost_color(project),
                    listed.map_or(Icon::Own, Icon::Listed),
                )
            }
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("Name"))
                .default_value(name)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.error = None;
                    this.fit.refit();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.done(window, cx),
                _ => {}
            },
        );
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            let len = input.value().len();
            input.set_selected_range(0..len, cx);
        });
        Self {
            subject,
            host,
            palette,
            big,
            name: input,
            color,
            icon,
            opened: (color, icon),
            busy: false,
            error: None,
            fit: ModalFit::new(),
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        }
    }

    /// The project could not be made.
    pub(super) fn refused(&mut self, error: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error);
        self.fit.refit();
        cx.notify();
    }

    fn typed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_string()
    }

    /// The face as gxserver takes it. The colour is the ghost's: the icon keeps the plain one, as it
    /// was drawn.
    fn request(&self) -> Option<Value> {
        let new = matches!(self.subject, Subject::New { .. });
        if !new && self.opened == (self.color, self.icon) {
            return None;
        }
        let mut icon = match self.icon {
            Icon::Listed(id) if new || self.icon != self.opened.1 => {
                json!({ "kind": "tabler", "icon": id })
            }
            _ => json!({ "kind": "keep" }),
        };
        icon["ghostColor"] = json!(format!("#{:06x}", self.color));
        Some(icon)
    }

    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.typed_name(cx).is_empty() {
            return;
        }
        let name = self.typed_name(cx);
        match self.subject {
            Subject::New { .. } => {
                if let Some(problem) = new_project_name_problem(&name) {
                    return self.refused(tr(problem).to_string(), cx);
                }
                self.busy = true;
            }
            Subject::Known(_) => window.remove_window(),
        }
        let icon = self.request();
        cx.notify();
        (self.host)(NameAndFaceCommand::Done(NameAndFace { name, icon }), cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(NameAndFaceCommand::Cancel, cx);
    }

    fn on_escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "enter" if !event.is_held => self.done(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_preview(&self, cx: &App) -> AnyElement {
        let name = self.typed_name(cx);
        let tile = match self.icon {
            Icon::Listed(id) => Some(ProjectIconTile {
                icon: Some(id.to_string()),
                color: None,
                letter: None,
            }),
            Icon::Own => None,
        };
        let face = match &self.subject {
            Subject::New { .. } => Face {
                color: self.color,
                expression: "happy",
                title: &name,
                tile: tile.as_ref(),
                picture: None,
            },
            Subject::Known(project) => Face {
                color: self.color,
                title: &name,
                tile: tile.as_ref().or(project.icon_tile.as_ref()),
                ..Face::of(project)
            },
        };
        let p = &self.palette;
        h_flex()
            .w_full()
            .h(px(PREVIEW + 14.0))
            .justify_center()
            .child(face.draw(self.big, p.light, hsla(p.solid_surface), PREVIEW))
            .into_any_element()
    }

    fn render_colors(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let ring = |color, spread: f32| BoxShadow {
            color,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(spread),
            inset: false,
        };
        h_flex()
            .id("gx-air-face-colors")
            .role(gpui::Role::RadioGroup)
            .aria_label(tr("Color"))
            .w_full()
            .px(px(4.0))
            .py(px(3.0))
            .gap(px(14.0))
            .children(COLORS.into_iter().map(|(color, name)| {
                let chosen = color == self.color;
                div()
                    .id(("gx-air-face-color", color as usize))
                    .role(gpui::Role::RadioButton)
                    .aria_label(tr(name))
                    .aria_toggled(a11y_toggled(chosen))
                    .size(px(26.0))
                    .rounded_full()
                    .bg(rgb(color))
                    .hover(|dot| dot.opacity(0.85))
                    .cursor_pointer()
                    .when(chosen, |dot| {
                        dot.shadow(vec![
                            ring(hsla(p.foreground), 4.0),
                            ring(hsla(p.solid_surface), 2.5),
                        ])
                    })
                    .on_press(cx, move |this, _, cx| {
                        this.color = color;
                        cx.notify();
                    })
            }))
            .into_any_element()
    }

    fn icon_cell(&self, icon: Icon, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let chosen = icon == self.icon;
        let (id, name, drawing) = match (icon, &self.subject) {
            (Icon::Listed(id), _) => {
                let icon = project_icon(id);
                (
                    id,
                    icon.map_or("Icon", |icon| icon.label),
                    icon.map(|icon| modal_icon(icon.asset, 18.0, p.foreground).into_any_element()),
                )
            }
            (Icon::Own, Subject::Known(project)) => (
                "own",
                "The icon it has",
                Some(Face::of(project).icon(p.light, 22.0)),
            ),
            (Icon::Own, Subject::New { .. }) => ("own", "Icon", None),
        };
        div()
            .id(format!("gx-air-face-icon-{id}"))
            .role(gpui::Role::RadioButton)
            .aria_label(tr(name))
            .aria_toggled(a11y_toggled(chosen))
            .flex_1()
            .h(px(38.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(MODAL_RADIUS_CONTROL))
            .border_1()
            .border_color(match chosen {
                true => hsla(p.foreground),
                false => gpui::transparent_black(),
            })
            .bg(hsla(p.raised))
            .hover(move |cell| cell.bg(hsla(p.raised_hover)))
            .cursor_pointer()
            .children(drawing)
            .on_press(cx, move |this, _, cx| {
                this.icon = icon;
                cx.notify();
            })
            .into_any_element()
    }

    fn render_icons(&self, cx: &mut Context<Self>) -> AnyElement {
        let own = (self.opened.1 == Icon::Own).then_some(Icon::Own);
        let cells: Vec<Icon> = own
            .into_iter()
            .chain(ICONS.into_iter().map(Icon::Listed))
            .take(ICONS.len())
            .collect();
        v_flex()
            .id("gx-air-face-icons")
            .role(gpui::Role::RadioGroup)
            .aria_label(tr("Icon"))
            .w_full()
            .gap(px(7.0))
            .children(cells.chunks(6).map(|row| {
                h_flex()
                    .w_full()
                    .gap(px(7.0))
                    .children(row.iter().map(|icon| self.icon_cell(*icon, cx)))
            }))
            .into_any_element()
    }

    /// Where a new project's folder goes, and the way to one that is there already.
    fn render_folder(&self, parent: &str, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let name = self.typed_name(cx);
        let line = match name.is_empty() {
            true => tr_args("Its folder goes in {folder}", &[("folder", parent)]),
            false => tr_args(
                "Its folder: {folder}",
                &[("folder", &new_project_folder(parent, &name))],
            ),
        };
        h_flex()
            .w_full()
            .gap(px(12.0))
            .child(
                modal_hint(&p, masked_string(line))
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                div()
                    .id("gx-air-face-add-folder")
                    .role(gpui::Role::Button)
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .line_height(px(17.4))
                    .text_color(hsla(p.muted))
                    .hover(move |link| link.text_color(hsla(p.foreground)))
                    .cursor_pointer()
                    .child(tr("Use a folder you have"))
                    .on_press(cx, |this, window, cx| {
                        window.remove_window();
                        (this.host)(NameAndFaceCommand::AddFolder, cx);
                    }),
            )
            .into_any_element()
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let part = |title: &'static str, content: AnyElement| {
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(modal_section_title(&p, tr(title)))
                .child(content)
        };
        let folder = match &self.subject {
            Subject::New { parent, .. } => Some(self.render_folder(parent, cx)),
            Subject::Known(_) => None,
        };
        v_flex()
            .w_full()
            .gap(px(MODAL_SECTION_GAP))
            .child(self.render_preview(cx))
            .child(modal_text_input(&p, &self.name, self.busy, window, cx))
            .child(part("Color", self.render_colors(cx)))
            .child(part("Icon", self.render_icons(cx)))
            .children(folder)
            .children(self.error.clone().map(|error| modal_error(&p, error)))
            .into_any_element()
    }
}

impl Render for GpuiNameAndFaceWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let (title, done) = match self.subject {
            Subject::New { .. } => ("New project", "Create"),
            Subject::Known(_) => ("Name and face", "Save"),
        };
        let content = vec![
            modal_header(&p, title, None::<&str>),
            self.render_body(window, cx),
        ];
        let footer = modal_footer(vec![
            modal_action_button(
                &p,
                "gx-air-face-cancel",
                "Cancel",
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, window, cx| this.cancel(window, cx),
                cx,
            ),
            modal_action_button(
                &p,
                "gx-air-face-done",
                done,
                None,
                ModalButtonTone::Primary,
                self.busy || self.typed_name(cx).is_empty(),
                |this: &mut Self, window, cx| this.done(window, cx),
                cx,
            ),
        ]);
        modal_shell(
            &p,
            "ghostex-gpui-name-and-face-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            None,
            cx,
        )
        .capture_action(cx.listener(Self::on_escape))
    }
}

impl ModalCornerClose for GpuiNameAndFaceWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }
}
