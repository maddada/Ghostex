//! Settings > Coordinators' Copy from <main computer>, beside the computer picker's heading: reads
//! what the main computer has (`/api/copyCoordinatorSettings` `source`), asks the edited computer
//! what would change (`preview`), lists it in the card with Cancel first, then copies (`apply`)
//! and offers Undo. The edited computer's gxserver works out and saves the changes.
//!
//! See CDXC:Coordinators 2026-12-19 DECISION in server/src/coordinators/copy_from.rs.

use super::super::super::fields::primary_line::main_computer;
use super::super::super::fields::{
    ButtonVariant, ComputerDropdownLook, RowSpec, computer_dropdown, setting_row, settings_button,
    static_note,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::saves::{Call, Notice, send};
use super::super::machine_picker::{MachineChoice, THIS_COMPUTER, store_choices};
use super::CoordinatorsTab;
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

const ENDPOINT: &str = "/api/copyCoordinatorSettings";
const TIMEOUT: Duration = Duration::from_secs(15);
const PICK_FROM_ID: &str = "coordinator-copy-from";

/// Where a copy stands on the page.
#[derive(Default)]
pub(super) struct CopyState {
    /// The computer copied from (`None` is this computer) and its name.
    from: Option<(Option<String>, String)>,
    source: Option<Value>,
    preview: Option<Value>,
    busy: bool,
    done: Option<String>,
    can_undo: bool,
    error: Option<String>,
    /// Which copy this is: an answer to an ended one doesn't count.
    number: u64,
}

/// An older Ghostex answers 404 for the request: the copy needs a newer one on both computers.
fn worded(error: String) -> String {
    if error.contains("older Ghostex") {
        error
    } else {
        ghostex_i18n::tr_args("Couldn't copy: {error}", &[("error", &error)])
    }
}

impl CoordinatorsTab {
    pub(super) fn reset_copy(&mut self) {
        self.copy = CopyState {
            number: self.copy.number + 1,
            ..CopyState::default()
        };
    }

    /// The page is left: a copy still being read ends. One being applied goes on.
    pub(super) fn leave_copy(&mut self) {
        let reading = self.copy.preview.is_none() && self.copy.done.is_none();
        if self.copy.busy && reading {
            self.reset_copy();
        }
    }

    fn copy_call(
        &mut self,
        machine: Option<String>,
        params: Value,
        then: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.copy.busy = true;
        self.copy.error = None;
        let edited = self.machine.clone();
        let number = self.copy.number;
        let changes = matches!(params["op"].as_str(), Some("apply" | "undo"));
        let same = move |page: &Self| page.machine == edited && page.copy.number == number;
        let answered =
            move |page: &mut Self, result: Result<Value, String>, cx: &mut Context<Self>| {
                page.copy.busy = false;
                match result {
                    Ok(answer) => then(page, answer, cx),
                    Err(error) => page.copy.error = Some(worded(error)),
                }
            };
        let call = Call {
            store: &self.store,
            machine: machine.as_deref(),
            path: ENDPOINT,
            params,
            timeout: TIMEOUT,
            notice: changes.then(|| Notice::new(&self.store, machine.as_deref(), cx)),
        };
        send(cx.weak_entity(), call, same, answered, cx);
    }

    /// Reads what `from` has, then asks the edited computer what that would change.
    fn start_copy(&mut self, from: Option<String>, name: String, cx: &mut Context<Self>) {
        self.reset_copy();
        self.copy.from = Some((from.clone(), name));
        self.copy_call(
            from,
            json!({ "op": "source" }),
            |page, source, cx| {
                page.copy.source = Some(source.clone());
                let machine = page.machine.clone();
                page.copy_call(
                    machine,
                    json!({ "op": "preview", "source": source }),
                    |page, preview, _| page.copy.preview = Some(preview),
                    cx,
                );
            },
            cx,
        );
    }

    fn apply_copy(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.copy.source.clone() else {
            return;
        };
        let machine = self.machine.clone();
        self.copy_call(
            machine,
            json!({ "op": "apply", "source": source }),
            |page, answer, cx| {
                let count = answer["changes"].as_array().map_or(0, Vec::len);
                let name = page
                    .copy
                    .from
                    .as_ref()
                    .map(|(_, name)| name.clone())
                    .unwrap_or_default();
                page.copy.preview = None;
                page.copy.can_undo = answer["canUndo"] == true;
                page.copy.done = Some(if count == 1 {
                    ghostex_i18n::tr_args("Copied 1 setting from {name}.", &[("name", &name)])
                } else {
                    ghostex_i18n::tr_args(
                        "Copied {count} settings from {name}.",
                        &[("count", &count.to_string()), ("name", &name)],
                    )
                });
                page.reload(cx);
            },
            cx,
        );
    }

    fn undo_copy(&mut self, cx: &mut Context<Self>) {
        let machine = self.machine.clone();
        self.copy_call(
            machine,
            json!({ "op": "undo" }),
            |page, _, cx| {
                page.copy.can_undo = false;
                page.copy.done = Some("Put back the settings this computer had.".to_string());
                page.reload(cx);
            },
            cx,
        );
    }

    /// The control beside the card's heading: Copy from <main>, "<main> is offline", or, with no
    /// main computer picked, a Copy from… list of the other connected computers.
    pub(super) fn copy_action(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.copy.preview.is_some() {
            return None;
        }
        let (choices, known) = {
            let store = self.store.read(cx);
            (
                store_choices(store),
                store.host_payload("remoteMachineConnectStates").is_some(),
            )
        };
        let connected: Vec<MachineChoice> = choices
            .into_iter()
            .filter(|choice| choice.machine_id.is_none() || (known && choice.unavailable.is_none()))
            .collect();
        let busy = self.copy.busy;
        match main_computer(cx) {
            Some(main) => {
                let main_id = if main.this_computer {
                    Some(None)
                } else {
                    connected
                        .iter()
                        .find(|choice| {
                            choice.machine_id.is_some() && choice.name == main.name.as_ref()
                        })
                        .map(|choice| choice.machine_id.clone())
                };
                if main_id.as_ref() == Some(&self.machine) {
                    return None;
                }
                let name = main.name.to_string();
                let Some(main_id) = main_id else {
                    return Some(settings_button(
                        p,
                        "coordinator-copy-main",
                        ghostex_i18n::tr_args("{name} is offline", &[("name", &name)]),
                        None,
                        ButtonVariant::Outline,
                        true,
                        Some(
                            ghostex_i18n::tr_args(
                                "Connect to {name} in Settings > Devices to copy from it.",
                                &[("name", &name)],
                            )
                            .into(),
                        ),
                        |_: &mut Self, _, _| {},
                        cx,
                    ));
                };
                Some(settings_button(
                    p,
                    "coordinator-copy-main",
                    ghostex_i18n::tr_args("Copy from {name}", &[("name", &name)]),
                    None,
                    ButtonVariant::Outline,
                    busy,
                    None,
                    move |page: &mut Self, _, cx| {
                        page.start_copy(main_id.clone(), name.clone(), cx)
                    },
                    cx,
                ))
            }
            None => {
                let others: Vec<MachineChoice> = connected
                    .into_iter()
                    .filter(|choice| choice.machine_id != self.machine)
                    .collect();
                if others.is_empty() {
                    return None;
                }
                let options = others.iter().map(MachineChoice::option).collect();
                Some(computer_dropdown(
                    p,
                    PICK_FROM_ID,
                    options,
                    "",
                    ComputerDropdownLook {
                        placeholder: Some("Copy from…".into()),
                        disabled: busy.into(),
                        ..ComputerDropdownLook::fixed(200.0)
                    },
                    move |page: &mut Self, value, _window, cx| {
                        let Some(choice) = others.iter().find(|choice| {
                            choice.machine_id.as_deref().unwrap_or(THIS_COMPUTER) == value
                        }) else {
                            return;
                        };
                        page.start_copy(choice.machine_id.clone(), choice.name.clone(), cx);
                    },
                    window,
                    cx,
                ))
            }
        }
    }

    /// The rows under the picker: the preview with Cancel and Copy, the result with Undo, or why it
    /// failed.
    pub(super) fn copy_rows(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let name = self
            .copy
            .from
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        if let Some(error) = self.copy.error.clone() {
            rows.push(
                div()
                    .px(px(16.0))
                    .py(px(10.0))
                    .child(static_note(p, error, true))
                    .into_any_element(),
            );
        }
        if self.copy.busy && self.copy.preview.is_none() && self.copy.done.is_none() {
            rows.push(
                div()
                    .px(px(16.0))
                    .py(px(10.0))
                    .child(static_note(
                        p,
                        ghostex_i18n::tr_args("Reading {name}'s settings…", &[("name", &name)]),
                        false,
                    ))
                    .into_any_element(),
            );
        }
        if let Some(preview) = self.copy.preview.clone() {
            let changes = preview["changes"].as_array().cloned().unwrap_or_default();
            let left: Vec<String> = preview["left"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let heading = if changes.is_empty() {
                ghostex_i18n::tr_args(
                    "This computer already has {name}'s settings.",
                    &[("name", &name)],
                )
            } else {
                ghostex_i18n::tr_args(
                    "Copying from {name} changes {count}:",
                    &[("name", &name), ("count", &changes.len().to_string())],
                )
            };
            rows.push(
                div()
                    .px(px(16.0))
                    .py(px(10.0))
                    .child(static_note(p, heading, false))
                    .into_any_element(),
            );
            for (index, change) in changes.iter().enumerate() {
                let text = |key: &str| change[key].as_str().unwrap_or_default().to_string();
                rows.push(setting_row(
                    p,
                    format!("coordinator-copy-change-{index}"),
                    RowSpec::new(text("title")).description(format!(
                        "{}: {} → {}",
                        text("section"),
                        text("from"),
                        text("to")
                    )),
                    None,
                    div().into_any_element(),
                    cx,
                ));
            }
            for line in left {
                rows.push(
                    div()
                        .px(px(16.0))
                        .py(px(6.0))
                        .child(static_note(p, line, false))
                        .into_any_element(),
                );
            }
            let cancel = settings_button(
                p,
                "coordinator-copy-cancel",
                "Cancel",
                None,
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _, cx| {
                    page.reset_copy();
                    cx.notify();
                },
                cx,
            );
            let mut buttons = h_flex()
                .gap(px(8.0))
                .justify_end()
                .px(px(16.0))
                .py(px(10.0))
                .child(cancel);
            if !changes.is_empty() {
                buttons = buttons.child(settings_button(
                    p,
                    "coordinator-copy-apply",
                    match changes.len() {
                        1 => ghostex_i18n::tr("Copy 1 setting").to_string(),
                        count => ghostex_i18n::tr_args(
                            "Copy {count} settings",
                            &[("count", &count.to_string())],
                        ),
                    },
                    None,
                    ButtonVariant::Primary,
                    self.copy.busy,
                    None,
                    |page: &mut Self, _, cx| page.apply_copy(cx),
                    cx,
                ));
            }
            rows.push(buttons.into_any_element());
        }
        if let Some(done) = self.copy.done.clone() {
            let mut line = h_flex()
                .gap(px(12.0))
                .items_center()
                .px(px(16.0))
                .py(px(10.0))
                .child(div().flex_1().min_w_0().child(static_note(p, done, false)));
            if self.copy.can_undo {
                line = line.child(settings_button(
                    p,
                    "coordinator-copy-undo",
                    "Undo",
                    None,
                    ButtonVariant::Outline,
                    self.copy.busy,
                    None,
                    |page: &mut Self, _, cx| page.undo_copy(cx),
                    cx,
                ));
            }
            rows.push(line.into_any_element());
        }
        rows
    }
}
