//! The Remote screen keys pop-up: what this computer's modifier keys are on each kind of computer
//! viewed from it (key_map.rs). Settings > Devices > Remote screen and the viewer window both show
//! it over their own content.

use super::super::native_modal_kit::*;
use super::super::settings_modal::fields::settings_dialog_surface;
use super::super::settings_modal::palette::SettingsPalette;
use super::key_map::{KeyMap, MODIFIERS, Modifier, SYSTEMS, System};
use crate::hotkey_label::hotkey_chord_label;
use gpui::{
    AnyElement, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

const WIDTH: f32 = 420.0;

pub(crate) enum KeysDialogEvent {
    /// The whole `remoteScreenKeys` setting, to save. Each choice counts at once.
    Changed(Value),
    Closed,
}

pub(crate) struct KeysDialog {
    palette: ModalPalette,
    setting: Option<Value>,
    viewed: System,
    /// One for each of this computer's keys, in the order of [`MODIFIERS`].
    selects: [ModalSelect; 3],
    focus: FocusHandle,
}

impl EventEmitter<KeysDialogEvent> for KeysDialog {}

impl KeysDialog {
    /// `viewed`: the kind of computer to show first.
    pub(crate) fn new(
        palette: ModalPalette,
        setting: Option<Value>,
        viewed: Option<System>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // Without one, the kind whose keys differ from this computer's.
        let other = if System::HERE == System::Mac {
            System::Linux
        } else {
            System::Mac
        };
        Self {
            palette,
            setting,
            viewed: viewed.unwrap_or(other),
            selects: [ModalSelect::new(), ModalSelect::new(), ModalSelect::new()],
            focus,
        }
    }

    fn map(&self) -> KeyMap {
        KeyMap::saved(self.setting.as_ref(), self.viewed)
    }

    fn save(&mut self, map: KeyMap, cx: &mut Context<Self>) {
        let setting = map.save(self.setting.as_ref(), self.viewed);
        self.setting = Some(setting.clone());
        cx.emit(KeysDialogEvent::Changed(setting));
        cx.notify();
    }

    fn choose(&mut self, own: usize, sent: usize, cx: &mut Context<Self>) {
        self.selects[own].close();
        self.save(self.map().with(MODIFIERS[own], MODIFIERS[sent]), cx);
    }

    fn close_selects(&mut self) {
        for select in &mut self.selects {
            select.close();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        for own in 0..self.selects.len() {
            match self.selects[own].handle_key(key, MODIFIERS.len()) {
                ModalSelectKey::Ignored => continue,
                ModalSelectKey::Choose(sent) => self.choose(own, sent, cx),
                ModalSelectKey::Consumed => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(key, "escape" | "enter") {
            cx.stop_propagation();
            cx.emit(KeysDialogEvent::Closed);
        }
    }

    fn row(&self, own: usize, cx: &mut Context<Self>) -> AnyElement {
        const IDS: [&str; 3] = [
            "remote-screen-key-super",
            "remote-screen-key-control",
            "remote-screen-key-alt",
        ];
        let p = self.palette;
        let sent = self.map().sent(MODIFIERS[own]);
        let trigger = modal_select_trigger(
            &p,
            &self.selects[own],
            IDS[own],
            Some(key_name(sent, self.viewed)),
            "",
            false,
            move |this: &mut Self, _, cx| {
                let selected = MODIFIERS.iter().position(|key| *key == sent);
                for (index, select) in this.selects.iter_mut().enumerate() {
                    if index != own {
                        select.close();
                    }
                }
                this.selects[own].toggle(selected);
                cx.notify();
            },
            cx,
        );
        h_flex()
            .w_full()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .child(key_name(MODIFIERS[own], System::HERE)),
            )
            .child(
                div()
                    .w(px(190.0))
                    .flex()
                    .on_children_prepainted(capture_child_bounds(
                        self.selects[own].trigger_bounds.clone(),
                        0,
                    ))
                    .child(trigger),
            )
            .into_any_element()
    }

    /// The open list, drawn last so it lies over the rows below it.
    fn menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let own = self.selects.iter().position(|select| select.open)?;
        let items: Vec<String> = MODIFIERS
            .into_iter()
            .map(|key| key_name(key, self.viewed))
            .collect();
        let sent = self.map().sent(MODIFIERS[own]);
        modal_select_menu(
            &self.palette,
            &self.selects[own],
            "remote-screen-keys-menu",
            &items,
            MODIFIERS.iter().position(|key| *key == sent),
            move |this: &mut Self, sent, _, cx| this.choose(own, sent, cx),
            |this: &mut Self, _, cx| {
                this.close_selects();
                cx.notify();
            },
            window,
            cx,
        )
    }
}

/// A modifier as the keyboards of this kind of computer name it.
fn key_name(key: Modifier, system: System) -> String {
    let (icon, name) = match (system, key) {
        (System::Mac, Modifier::Super) => ("cmd", "Command"),
        (System::Mac, Modifier::Control) => ("ctrl", "Control"),
        (System::Mac, Modifier::Alt) => ("alt", "Option"),
        (System::Windows, Modifier::Super) => return ghostex_i18n::tr("Windows key").to_string(),
        (_, Modifier::Super) => return "Super".to_string(),
        (_, Modifier::Control) => return "Ctrl".to_string(),
        (_, Modifier::Alt) => return "Alt".to_string(),
    };
    format!("{} {name}", hotkey_chord_label(icon, true))
}

impl Render for KeysDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let systems = SYSTEMS.map(|system| ModalSegmentedItem {
            icon: None,
            label: match system {
                System::Linux => "Linux",
                System::Windows => "Windows",
                System::Mac => "Mac",
            },
        });
        let shown = SYSTEMS.iter().position(|system| *system == self.viewed);
        let picker = modal_segmented_control(
            &p,
            "remote-screen-keys-system",
            &systems,
            shown.unwrap_or(0),
            |this: &mut Self, index, _, cx| {
                this.close_selects();
                this.viewed = SYSTEMS[index];
                cx.notify();
            },
            cx,
        );
        let standard = self.map() == KeyMap::standard(self.viewed);
        let rows: Vec<AnyElement> = (0..MODIFIERS.len()).map(|own| self.row(own, cx)).collect();
        let menu = self.menu(window, cx);
        settings_dialog_surface(&SettingsPalette::resolve(&p), v_flex())
            .id("remote-screen-keys")
            .track_focus(&self.focus)
            .occlude()
            .w(px(WIDTH))
            .max_w(window.viewport_size().width - px(32.0))
            .p(px(20.0))
            .gap(px(16.0))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(Self::on_key_down))
            .child(modal_header(
                &p,
                "Remote screen keys",
                None::<gpui::SharedString>,
            ))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(modal_hint(&p, "When you control"))
                    .child(picker),
            )
            .child(v_flex().w_full().gap(px(8.0)).children(rows))
            .child(modal_footer(vec![
                modal_action_button(
                    &p,
                    "remote-screen-keys-reset",
                    "Reset",
                    None,
                    ModalButtonTone::Neutral,
                    standard,
                    |this: &mut Self, _, cx| {
                        this.close_selects();
                        this.save(KeyMap::standard(this.viewed), cx);
                    },
                    cx,
                ),
                modal_action_button(
                    &p,
                    "remote-screen-keys-done",
                    "Done",
                    None,
                    ModalButtonTone::Primary,
                    false,
                    |_: &mut Self, _, cx| cx.emit(KeysDialogEvent::Closed),
                    cx,
                ),
            ]))
            .children(menu)
    }
}
