//! The Edit Project window: a project's name and its icon.
//! SEE-ALSO: packages/gx-protocol/src/project_icon.rs (the decision and the stored format), apps/desktop/src/app/edit_project_modal_lifecycle.rs (opening and saving), apps/mobile/app/src/screens/ProjectEditorScreen.tsx (the phone's page).
use super::native_modal_kit::*;
use super::space_editor_modal::space_editor_logo_input::{PictureField, TakesPicture, other_ways};
use super::space_editor_modal::{SPACE_EDITOR_COLORS, SPACE_EDITOR_ICONS, color_strip};
use crate::app::native_sidebar::project_tile::{glass_tile, project_picture};
use ghostex_gx_core::ProjectKey;
use ghostex_gx_protocol::ProjectIconTile;
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, ExternalPaths, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::input::{Escape, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const EDIT_PROJECT_MODAL_WIDTH: f32 = 480.0;
/// First-frame height only; the window is then sized by its layout.
pub(crate) const EDIT_PROJECT_MODAL_INITIAL_HEIGHT: f32 = 280.0;

/// The dialog's drag group: a file held anywhere over it lights up the picture area.
const DROP_GROUP: &str = "edit-project-picture-drop";
const CHOOSE_PICTURE: &str = "Choose picture";
const REPLACE_PICTURE: &str = "Replace picture";
/// The size of the icon beside the name.
const PREVIEW: f32 = 32.0;
const ICON_CELL: f32 = 36.0;

/// Where a project's icon comes from, in the order of the control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IconKind {
    Automatic,
    Letter,
    Icon,
    Picture,
}

const KINDS: [(IconKind, &str); 4] = [
    (IconKind::Automatic, "Automatic"),
    (IconKind::Letter, "Letter"),
    (IconKind::Icon, "Icon"),
    (IconKind::Picture, "Picture"),
];

/// The logo gxserver finds in the project's folder.
#[derive(Clone, Debug, Default)]
pub(crate) enum FoundLogo {
    #[default]
    Looking,
    /// The file it is, from the project's folder.
    At(String),
    /// Ghostex's own icon for a home folder or a drive.
    BuiltIn,
    None,
    /// The project's computer has an older Ghostex, or did not answer.
    Unknown,
}

/// What Save asks for.
#[derive(Clone, Debug)]
pub(crate) struct ProjectEdit {
    pub(crate) name: String,
    /// The `icon` of `/api/setProjectIcon`; `None` when it was left as it is.
    pub(crate) icon: Option<Value>,
    /// What to do when it could not be saved.
    pub(crate) try_again: &'static str,
}

pub(crate) struct EditProjectModalConfig {
    pub(crate) project: ProjectKey,
    pub(crate) name: String,
    /// The project's stored `identityIcon`.
    pub(crate) identity_icon: Value,
    /// What the last Save could not save, to try again.
    pub(crate) refused: Option<ProjectEdit>,
    /// The logo the sidebar shows without a chosen icon.
    pub(crate) found_url: Option<String>,
    pub(crate) palette: ModalPalette,
}

/// What the window asks its host to do. It closes itself before `Save` and `Cancel`.
pub(crate) enum EditProjectModalCommand {
    Save(ProjectEdit),
    LookAgain,
    Cancel,
}

pub(crate) type EditProjectModalHost = Rc<dyn Fn(EditProjectModalCommand, &mut App)>;

pub(crate) struct GpuiEditProjectModalWindow {
    pub(crate) project: ProjectKey,
    host: EditProjectModalHost,
    palette: ModalPalette,
    name: gpui::Entity<InputState>,
    kind: IconKind,
    icon: &'static str,
    /// `None` is Gray, the sidebar's own letter colour.
    color: Option<String>,
    picture: PictureField,
    /// The icon the window opened on, as `request` says it.
    opened: Option<Value>,
    found: FoundLogo,
    found_image: Option<Arc<gpui::Image>>,
    fit: ModalFit,
    focus_handle: FocusHandle,
    _subscription: gpui::Subscription,
}

impl GpuiEditProjectModalWindow {
    pub(crate) fn new(
        config: EditProjectModalConfig,
        host: EditProjectModalHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shown_name = config
            .refused
            .as_ref()
            .map_or(config.name, |refused| refused.name.clone());
        let name = cx.new(|cx| InputState::new(window, cx).default_value(shown_name));
        let subscription = cx.subscribe_in(
            &name,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.save(window, cx),
                _ => {}
            },
        );
        name.update(cx, |input, cx| {
            input.focus(window, cx);
            let len = input.value().len();
            input.set_selected_range(0..len, cx);
        });
        let mut this = Self {
            project: config.project,
            host,
            palette: config.palette,
            name,
            kind: IconKind::Automatic,
            icon: SPACE_EDITOR_ICONS[0].id,
            color: None,
            picture: PictureField::default(),
            opened: None,
            found: FoundLogo::Looking,
            found_image: image_of(config.found_url.as_deref()),
            fit: ModalFit::new(),
            focus_handle: cx.focus_handle(),
            _subscription: subscription,
        };
        this.show_icon(&config.identity_icon);
        this.opened = this.request();
        // Gx Air can keep the icon and change its ghost only (`kind: "keep"`).
        let refused = config.refused.and_then(|refused| refused.icon);
        if let Some(icon) = refused.filter(|icon| icon["kind"] != "keep") {
            this.show_icon(&json!({ "icon": icon }));
        }
        this
    }

    /// Sets the controls to a stored `identityIcon`.
    fn show_icon(&mut self, identity_icon: &Value) {
        self.picture.remove();
        self.color = None;
        if let Some(tile) = ProjectIconTile::read(identity_icon) {
            self.color = tile.color;
            self.kind = IconKind::Letter;
            let icon = tile.icon.as_deref();
            if let Some(icon) = icon.and_then(ghostex_gx_protocol::project_icon_id) {
                self.kind = IconKind::Icon;
                self.icon = icon;
            }
            return;
        }
        let picture = identity_icon["icon"]["dataUrl"]
            .as_str()
            .or_else(|| identity_icon["iconDataUrl"].as_str());
        self.kind = match picture {
            Some(_) => IconKind::Picture,
            None => IconKind::Automatic,
        };
        self.picture = PictureField::new(picture.map(str::to_string));
    }

    /// The answer to the window's look for a logo.
    pub(crate) fn set_found(
        &mut self,
        found: FoundLogo,
        url: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(found, FoundLogo::Unknown) {
            self.found_image = image_of(url.as_deref());
        }
        self.found = found;
        cx.notify();
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        self.found = FoundLogo::Looking;
        (self.host)(EditProjectModalCommand::LookAgain, cx);
        cx.notify();
    }

    /// The chosen icon as gxserver takes it. `None` while Picture has none yet.
    fn request(&self) -> Option<Value> {
        let mut icon = match self.kind {
            IconKind::Automatic => return Some(json!({ "kind": "automatic" })),
            IconKind::Letter => json!({ "kind": "letter" }),
            IconKind::Icon => json!({ "kind": "tabler", "icon": self.icon }),
            IconKind::Picture => {
                return Some(json!({ "kind": "image", "dataUrl": self.picture.url.as_ref()? }));
            }
        };
        if let Some(color) = &self.color {
            icon["color"] = json!(color);
        }
        Some(icon)
    }

    fn trimmed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_string()
    }

    fn can_save(&self, cx: &App) -> bool {
        // Without `opened` the project has a picture this window cannot read, which it may keep.
        let has_icon = self.request().is_some() || self.opened.is_none();
        !self.trimmed_name(cx).is_empty() && !self.picture.pending() && has_icon
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let icon = self.request();
        let command = EditProjectModalCommand::Save(ProjectEdit {
            name: self.trimmed_name(cx),
            icon: icon.filter(|icon| Some(icon) != self.opened.as_ref()),
            try_again: "Choose Edit Project again to retry.",
        });
        window.remove_window();
        (self.host)(command, cx);
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        (self.host)(EditProjectModalCommand::Cancel, cx);
    }

    fn choose_kind(&mut self, kind: IconKind, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = kind;
        self.picture.settle();
        self.fit.refit();
        // Out of the name, so Ctrl+V gives a picture.
        if kind == IconKind::Picture {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
    }

    fn on_escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "enter" if !event.is_held => self.save(window, cx),
            _ if self.paste_picture_key(event, window, cx) => {}
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The icon as the sidebar will draw it.
    fn render_preview(&self, cx: &App) -> AnyElement {
        let tile = match self.kind {
            IconKind::Automatic => None,
            IconKind::Letter => Some(None),
            IconKind::Icon => Some(Some(self.icon.to_string())),
            IconKind::Picture => None,
        };
        let picture = match self.kind {
            IconKind::Automatic => self.found_image.clone(),
            IconKind::Picture => self.picture.image.clone(),
            _ => None,
        };
        match picture {
            Some(picture) => project_picture(picture, self.palette.light, PREVIEW),
            None => glass_tile(
                tile.map(|icon| ProjectIconTile {
                    icon,
                    color: self.color.clone(),
                    letter: None,
                })
                .as_ref(),
                &self.trimmed_name(cx),
                self.palette.light,
                PREVIEW,
            ),
        }
    }

    fn render_automatic(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let line = match &self.found {
            FoundLogo::Looking => tr("Looking for a logo in the project's folder…").to_string(),
            FoundLogo::At(file) => tr_args(
                "Found: {file}",
                &[(
                    "file",
                    &crate::app::screenshot_mode::masked_string(file.clone()),
                )],
            ),
            FoundLogo::BuiltIn => tr("This kind of folder has its own icon.").to_string(),
            FoundLogo::None => tr("No logo found, so it shows its first letter.").to_string(),
            FoundLogo::Unknown => {
                tr("Shows the logo in the project's folder, or else its first letter.").to_string()
            }
        };
        let can_look = !matches!(self.found, FoundLogo::Looking | FoundLogo::Unknown);
        h_flex()
            .w_full()
            .min_h(px(28.0))
            .gap(px(12.0))
            .items_center()
            .child(modal_hint(&p, line).flex_1().min_w_0())
            .when(can_look, |row| {
                row.child(
                    div()
                        .id("edit-project-look-again")
                        .role(gpui::Role::Button)
                        .flex_shrink_0()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .bg(hsla(p.raised))
                        .hover(move |this| this.bg(hsla(p.raised_hover)))
                        .cursor_pointer()
                        .child(tr("Look again"))
                        .on_press(cx, |this, _window, cx| this.look_again(cx)),
                )
            })
            .into_any_element()
    }

    fn render_icons(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        h_flex()
            .w_full()
            .flex_wrap()
            .children(SPACE_EDITOR_ICONS.iter().enumerate().map(|(index, icon)| {
                let id = icon.id;
                let chosen = id == self.icon;
                div()
                    .id(("edit-project-icon", index))
                    .role(gpui::Role::RadioButton)
                    .aria_label(tr(icon.label))
                    .aria_toggled(a11y_toggled(chosen))
                    .size(px(ICON_CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(MODAL_RADIUS_CONTROL))
                    .border_1()
                    .border_color(match chosen {
                        true => hsla(p.muted),
                        false => gpui::transparent_black(),
                    })
                    .when(chosen, |cell| cell.bg(hsla(p.raised_hover)))
                    .hover(move |cell| cell.bg(hsla(p.raised_hover)))
                    .cursor_pointer()
                    .child(modal_icon(icon.asset, 18.0, p.foreground))
                    .on_press(cx, move |this, _window, cx| {
                        this.icon = id;
                        cx.notify();
                    })
            }))
            .into_any_element()
    }

    fn render_colors(&self, cx: &mut Context<Self>) -> AnyElement {
        let gray = SPACE_EDITOR_COLORS[0].0;
        color_strip(
            &self.palette,
            self.color.as_deref().unwrap_or(gray),
            move |this: &mut Self, color, cx| {
                this.color = (color != gray).then(|| color.to_string());
                cx.notify();
            },
            cx,
        )
    }

    fn render_picture(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let line = match self.picture.error {
            Some(error) => modal_error(&p, tr(error)),
            None => {
                let ways = other_ways();
                modal_hint(
                    &p,
                    match self.picture.url.is_some() {
                        true => format!("To use another picture, {ways}."),
                        false => format!("Choose a picture, {ways}."),
                    },
                )
                .into_any_element()
            }
        };
        // GPUI draws the group's style only on an element with a hitbox, which the empty
        // `drag_over` gives it.
        v_flex()
            .m(px(-8.0))
            .p(px(8.0))
            .gap(px(8.0))
            .rounded(px(MODAL_RADIUS_CONTROL))
            .drag_over::<ExternalPaths>(|style, _, _, _| style)
            .group_drag_over::<ExternalPaths>(DROP_GROUP, move |style| {
                style.bg(hsla(p.raised_hover))
            })
            .child(h_flex().w_full().child(modal_action_button(
                &p,
                "edit-project-picture",
                match self.picture.url.is_some() {
                    true => REPLACE_PICTURE,
                    false => CHOOSE_PICTURE,
                },
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, _window, cx| this.pick_picture(CHOOSE_PICTURE, cx),
                cx,
            )))
            .child(line)
            .into_any_element()
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let selected = KINDS.iter().position(|(kind, _)| *kind == self.kind);
        let name = h_flex()
            .w_full()
            .gap(px(12.0))
            .items_center()
            .child(self.render_preview(cx))
            .child(div().flex_1().min_w_0().child(modal_text_input_with_paste(
                &p,
                &self.name,
                Self::picture_paste_handler(cx),
                window,
                cx,
            )));
        let kinds = modal_segmented_control(
            &p,
            "edit-project-icon-kind",
            &KINDS.map(|(_, label)| ModalSegmentedItem { icon: None, label }),
            selected.unwrap_or(0),
            |this: &mut Self, index, window, cx| this.choose_kind(KINDS[index].0, window, cx),
            cx,
        );
        let icon = v_flex()
            .w_full()
            .gap(px(12.0))
            .child(modal_section_title(&p, tr("Icon")))
            .child(kinds)
            .map(|icon| match self.kind {
                IconKind::Automatic => icon.child(self.render_automatic(cx)),
                IconKind::Letter => icon.child(self.render_colors(cx)),
                IconKind::Icon => icon
                    .child(self.render_icons(cx))
                    .child(self.render_colors(cx)),
                IconKind::Picture => icon.child(self.render_picture(cx)),
            });
        v_flex()
            .w_full()
            .gap(px(MODAL_SECTION_GAP))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(12.0))
                    .child(modal_section_title(&p, tr("Name")))
                    .child(name),
            )
            .child(icon)
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        modal_footer(vec![
            modal_action_button(
                &p,
                "edit-project-cancel",
                "Cancel",
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, window, cx| this.cancel(window, cx),
                cx,
            ),
            modal_action_button(
                &p,
                "edit-project-save",
                "Save",
                None,
                ModalButtonTone::Primary,
                !self.can_save(cx),
                |this: &mut Self, window, cx| this.save(window, cx),
                cx,
            ),
        ])
    }
}

fn image_of(url: Option<&str>) -> Option<Arc<gpui::Image>> {
    url.and_then(crate::app::native_sidebar::images::sidebar_image)
}

impl TakesPicture for GpuiEditProjectModalWindow {
    fn picture(&mut self) -> &mut PictureField {
        &mut self.picture
    }

    fn picture_chosen(&self) -> bool {
        self.kind == IconKind::Picture
    }

    fn typing(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.name.read(cx).focus_handle(cx).is_focused(window)
    }
}

impl Render for GpuiEditProjectModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let content = vec![
            modal_header(&p, "Edit Project", None::<&str>),
            self.render_body(window, cx),
        ];
        let footer = self.render_footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-edit-project-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            None,
            cx,
        )
        .capture_action(cx.listener(Self::on_escape))
        .when(self.picture_chosen(), |shell| {
            shell.group(DROP_GROUP).on_drop(cx.listener(
                |this, paths: &ExternalPaths, _window, cx| {
                    this.drop_picture(paths, cx);
                    cx.stop_propagation();
                },
            ))
        })
    }
}

impl ModalCornerClose for GpuiEditProjectModalWindow {
    fn close_from_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel(window, cx);
    }
}
