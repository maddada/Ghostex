//! The letters on a computer's icon, under the computer you're on and in a saved computer's
//! dialog: a preview of the icon and a field for up to two characters, as an account's Session
//! badge row has (accounts/editor.rs). Saved on that computer through the app
//! (gx_store/computer_icons.rs) when the field is left or Enter is pressed.
//!
//! CDXC:RemoteMachines 2026-12-24 SEE-ALSO: gx-core computer_letters.rs (the user's decision, which
//! letters fit and what is suggested). While another computer wears the same icon and this one has
//! no letters, the field shows the suggested ones greyed with a button that sets them.
use super::super::super::super::native_modal_kit::*;
use super::RemoteTab;
use super::style::*;
use ghostex_gx_core::computer_letters::clean_computer_letters;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Every computer's letters as the app last sent them (`computerIcons`), by machine id (`local`
/// for this one).
#[derive(Default)]
pub(super) struct ComputerLetters {
    set: HashMap<String, String>,
    suggested: HashMap<String, String>,
    fields: HashMap<String, LettersField>,
}

struct LettersField {
    input: Entity<InputState>,
    placeholder: String,
    _changes: Subscription,
}

impl ComputerLetters {
    pub(super) fn receive(&mut self, message: &Value) {
        let read = |key: &str| -> HashMap<String, String> {
            message
                .get(key)
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(id, letters)| Some((id.clone(), letters.as_str()?.to_string())))
                .collect()
        };
        self.set = read("letters");
        self.suggested = read("suggestedLetters");
    }
}

impl RemoteTab {
    /// The letters set on that computer's icon: the app's last word, else the ones last read there.
    fn computer_letters_set(&self, machine_id: &str, cx: &gpui::App) -> String {
        if let Some(letters) = self.computer_icons.letters.set.get(machine_id) {
            return letters.clone();
        }
        self.remote_machines(cx)
            .iter()
            .find(|machine| machine.get("id").and_then(Value::as_str) == Some(machine_id))
            .and_then(|machine| machine.get("computerLetters"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// That computer's icon with its letters, as every other place draws it.
    pub(super) fn computer_glyph(&self, machine_id: &str, cx: &gpui::App) -> ComputerGlyph {
        ComputerGlyph::new(
            super::computer_icon::computer_icon_asset(self, machine_id, cx),
            Some(&self.computer_letters_set(machine_id, cx)),
        )
    }

    fn save_computer_letters(&mut self, machine_id: &str, typed: &str, cx: &mut Context<Self>) {
        let letters = clean_computer_letters(typed);
        if letters == self.computer_letters_set(machine_id, cx) {
            return;
        }
        self.computer_icons
            .letters
            .set
            .insert(machine_id.to_string(), letters.clone());
        self.post(
            json!({
                "type": "computerIcon",
                "op": "setLetters",
                "machineId": machine_id,
                "letters": letters,
            }),
            cx,
        );
        cx.notify();
    }
}

fn letters_input(
    tab: &mut RemoteTab,
    machine_id: &str,
    set: &str,
    placeholder: &str,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> Entity<InputState> {
    if let Some(field) = tab.computer_icons.letters.fields.get_mut(machine_id) {
        let input = field.input.clone();
        let new_placeholder = field.placeholder != placeholder;
        field.placeholder = placeholder.to_string();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        input.update(cx, |input, cx| {
            if !focused && input.value().as_ref() != set {
                input.set_value(set.to_string(), window, cx);
            }
            if new_placeholder {
                input.set_placeholder(placeholder.to_string(), window, cx);
            }
        });
        return input;
    }
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder.to_string())
            .default_value(set.to_string())
    });
    let machine = machine_id.to_string();
    let changes = cx.subscribe_in(
        &input,
        window,
        move |tab: &mut RemoteTab, input, event: &InputEvent, window, cx| match event {
            // The preview follows what is typed.
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                let typed = input.read(cx).value().to_string();
                let letters = clean_computer_letters(&typed);
                if letters != typed {
                    input.update(cx, |input, cx| input.set_value(letters.clone(), window, cx));
                }
                tab.save_computer_letters(&machine, &letters, cx);
            }
            _ => {}
        },
    );
    tab.computer_icons.letters.fields.insert(
        machine_id.to_string(),
        LettersField {
            input: input.clone(),
            placeholder: placeholder.to_string(),
            _changes: changes,
        },
    );
    input
}

/// The letters field for `machine_id` (`local` for the computer you're on).
pub(super) fn computer_letters_field(
    tab: &mut RemoteTab,
    t: &RemoteTokens,
    machine_id: &str,
    window: &mut Window,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    let enabled = tab.computer_icons.can_change(machine_id);
    let set = tab.computer_letters_set(machine_id, cx);
    let suggested = tab
        .computer_icons
        .letters
        .suggested
        .get(machine_id)
        .filter(|_| set.is_empty())
        .cloned();
    let input = letters_input(
        tab,
        machine_id,
        &set,
        suggested.as_deref().unwrap_or_default(),
        window,
        cx,
    );
    let typed = input.read(cx).value().to_string();
    let preview = ComputerGlyph::new(
        super::computer_icon::computer_icon_asset(tab, machine_id, cx),
        Some(&typed),
    );
    let offer = suggested.filter(|_| enabled && typed.is_empty());
    let machine = machine_id.to_string();
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .size(px(32.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(MODAL_RADIUS_CONTROL))
                        .border_1()
                        .border_color(hsla(t.p.hairline))
                        .child(preview.element(16.0, 1.0, hsla(t.foreground))),
                )
                .child(div().flex_1().min_w_0().child(remote_input(
                    &t.p, &input, 32.0, 10.0, None, false, !enabled, window, cx,
                )))
                .when_some(offer, |row, letters| {
                    row.child(compact_button(
                        &t.p,
                        SharedString::from(format!("computer-letters-use-{machine_id}")),
                        ghostex_i18n::tr_args("Use {letters}", &[("letters", &letters)]),
                        None,
                        Look::Filled,
                        32.0,
                        13.0,
                        None,
                        false,
                        None,
                        move |tab: &mut RemoteTab, _window, cx| {
                            tab.save_computer_letters(&machine, &letters, cx);
                        },
                        cx,
                    ))
                }),
        )
        .when(!enabled, |field| {
            field.child(detail(
                t,
                "Connect to this computer to change its letters.",
                true,
            ))
        })
        .into_any_element()
}
