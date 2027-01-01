//! Ask an agent, a side panel beside Clone a repo: the user says which project they want, and an
//! agent on the picked computer gets it (server/src/project_chat/, which holds the decision).
use super::super::native_modal_kit::*;
use super::render::action;
use super::skin::*;
use super::window::*;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    Styled as _, Window, px,
};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::v_flex;

const PLACEHOLDER: &str = "Get the pricing site";

pub(super) fn ask_input(
    window: &mut Window,
    cx: &mut Context<GpuiAddProjectModalWindow>,
    muted: gpui::Hsla,
) -> Entity<TextareaState> {
    let input = cx.new(|cx| {
        let mut input = TextareaState::new(window, cx)
            .auto_grow(4, 12)
            .placeholder(PLACEHOLDER);
        input.set_placeholder_color(Some(muted));
        input
    });
    cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            this.error = None;
            this.ask_request = None;
            cx.notify();
        }
    })
    .detach();
    input
}

impl GpuiAddProjectModalWindow {
    /// Beside Clone a repo.
    pub(super) fn ask_button(
        &self,
        skin: &AddProjectSkin,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.sheet == Some(Sheet::AskAgent);
        self.command_button(
            skin,
            "add-project-ask",
            ICON_ASK,
            "Ask an agent",
            open,
            disabled,
            action(move |this, window, cx| match open {
                true => this.close_sheet(window, cx),
                false => this.open_ask_sheet(window, cx),
            }),
            cx,
        )
    }

    pub(super) fn open_ask_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.sheet = Some(Sheet::AskAgent);
        self.new_folder_name = None;
        self.error = None;
        self.ask_input
            .update(cx, |input, cx| input.focus(window, cx));
        self.settle(window, cx);
    }

    fn asked(&self, cx: &App) -> String {
        self.ask_input.read(cx).value().trim().to_string()
    }

    pub(super) fn submit_ask(&mut self, cx: &mut Context<Self>) {
        let (Some(machine_id), text) = (self.machine_id.clone(), self.asked(cx)) else {
            return;
        };
        if text.is_empty() || self.busy.is_some() {
            return;
        }
        self.error = None;
        self.set_busy(Some(Busy::Ask), cx);
        cx.notify();
        let request_id = self
            .ask_request
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone();
        let ask = AddProjectModalCommand::AskAgent {
            machine_id,
            text,
            request_id,
        };
        (self.host)(ask, cx);
    }

    /// The host could not start the chat; when it could, it closes the dialog.
    pub(crate) fn ask_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.set_busy(None, cx);
        self.error = Some(error);
        cx.notify();
    }

    pub(super) fn ask_sheet(
        &mut self,
        skin: &AddProjectSkin,
        d: &Derived,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Option<Vec<AnyElement>>) {
        let busy = self.busy.is_some();
        let computer = d.machine.as_ref().map(|machine| machine.label.as_str());
        let field = ModalFieldSkin {
            background: skin.bar_background,
            border: skin.bar_border,
            focus_border: skin.bar_focus_border,
            text_size: 13.0,
            radius: crate::app::window::native_modal_kit::MODAL_RADIUS_CONTROL,
        };
        let body = vec![
            v_flex()
                .gap(px(6.0))
                .child(self.sheet_label(skin, "Which project do you want?"))
                .child(modal_text_area_skinned(
                    &skin.p,
                    &self.ask_input,
                    field,
                    96.0,
                    12.0,
                    busy,
                    None,
                    window,
                    cx,
                ))
                .into_any_element(),
            self.sheet_hint(
                skin,
                "The agent looks on your computers first and clones the project from GitHub if it isn't there. It asks when it isn't sure, and never overwrites a folder.",
                false,
            ),
            v_flex()
                .gap(px(6.0))
                .child(self.sheet_label(skin, "Goes on"))
                .child(self.destination_box(skin, computer.unwrap_or_default().to_string(), false))
                .into_any_element(),
        ];
        let footer = vec![
            self.filled_button(
                skin,
                "add-project-ask-cancel",
                "Cancel",
                None,
                false,
                busy,
                action(|this, window, cx| this.close_sheet(window, cx)),
                cx,
            ),
            self.filled_button(
                skin,
                "add-project-ask-start",
                if busy { "Starting" } else { "Ask" },
                Some(ICON_ASK),
                false,
                busy || d.machine_id.is_none() || self.asked(cx).is_empty(),
                action(|this, _, cx| this.submit_ask(cx)),
                cx,
            ),
        ];
        (body, Some(footer))
    }
}
