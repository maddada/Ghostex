//! Settings › Dictation's Hex row, shown when the engine is Hex: where the user stands with
//! Hex 3 on the shown computer (`hex` in `/api/readDictateSettings`), as one status row: a short
//! status line (Hex isn't running, isn't installed, has no model ready, is running), one plain
//! line of help, and the buttons that fix it.
//!
//! - Hex 3 not found, or without a speech model: Install Hex or Finish setup, which open the
//!   dialog that does all of it (app/hex_setup.rs), and a link to Hex's website. While that runs
//!   the row shows how far it is and Show progress.
//! - Hex not running: Open Hex (this computer) which then checks again by itself, and Check
//!   again. Dictating opens it too.
//! - Hex running: "Hex is running" with a picker of the models it has ready.
//! - Remove Hex, for a Hex that Ghostex installed.
//!
//! CDXC:Dictate 2026-12-24 DECISION: Install Hex opens the setup dialog the user approved (Q2459, window/hex_setup_modal.rs) instead of a confirm dialog and the system's presence prompt (Q2460 "Install is enough"), and Remove Hex shows the space it frees. User, of the old "Hex isn't running on this computer. Open Hex." row: "omg this message is SO BAD. Please fix": the title never repeats the engine name, and each state is a status line, one help line and its buttons. User: "also put link to their website please so ppl can dl from there if they want: https://anoma.ly/hex/ - please make this section look nice!". Supersedes the 2026-11-08 row, whose three numbered steps were the user's to do in Hex.
//! SEE-ALSO: server/src/voice_agent/speech/hex.rs (CDXC:Dictate 2026-11-07), server/src/managed_tools/hex_setup/.

use super::super::super::fields::row::CONTROL_HEIGHT;
use super::super::super::fields::{
    SettingsDialogSpec, dialog_footer, settings_dialog, skeleton, tooltip_text, waiting_bar,
};
use super::super::super::store::store_host_message;
use super::*;
use gpui::{ClickEvent, FocusHandle};

/// The Hex model picker's width: room for the longest model names Hex lists ("SenseVoice Small").
const HEX_MODEL_PICKER_WIDTH: f32 = 240.0;

/// How often the row re-reads the job while Hex is removed.
const REMOVE_POLL: Duration = Duration::from_secs(1);

/// How often, and how many times, the row checks for Hex after Open Hex.
const OPEN_POLL: Duration = Duration::from_millis(1500);
const OPEN_POLLS: usize = 14;

const HEX_ENDPOINT: &str = "/api/managedTools";

/// What `DictateState::action_error` starts with when Hex couldn't be removed
/// (`dictate_action_card`).
pub(super) const REMOVE_FAILED: &str = "Hex wasn't removed: ";

/// Hex's website, where people can also download it themselves.
const HEX_SITE: &str = "https://anoma.ly/hex/";

/// What the Hex row says for one state.
struct HexStatus {
    title: String,
    help: Option<String>,
}

/// A size as Remove Hex names it: "1.2 GB", "480 MB".
fn freed(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        ghostex_i18n::tr_args(
            "{size} GB",
            &[("size", &format!("{:.1}", bytes as f64 / 1e9))],
        )
    } else {
        ghostex_i18n::tr_args(
            "{size} MB",
            &[("size", &(bytes / 1_000_000).max(1).to_string())],
        )
    }
}

impl VoiceAgentTab {
    /// Hex is offered where Hex 3 ships for the shown computer.
    pub(super) fn hex_offered(answer: &Value) -> bool {
        answer["hex"]["available"] == true
    }

    /// `hexSetupState` and `hexOpenFailed` from the app.
    pub(crate) fn receive_hex_payload(&mut self, kind: &str, cx: &mut Context<Self>) {
        let Some(message) = self.store.read(cx).host_payload(kind).cloned() else {
            return;
        };
        if kind == "hexOpenFailed" {
            self.dictate.hex_opening = None;
            self.dictate.action_error = message["message"].as_str().map(str::to_string);
        } else if message["machineId"].as_str() == self.dictate.machine.as_deref()
            && message["percent"].is_null()
        {
            // The setup ended, one way or the other.
            self.dictate.action_error = None;
            self.refresh_dictate_quietly(cx);
        }
        cx.notify();
    }

    /// How far the shown computer's setup is: the app's own word while it follows one, else what
    /// that computer's settings said.
    fn hex_setup_percent(&self, hex: &Value, cx: &gpui::App) -> Option<u64> {
        let followed = self
            .store
            .read(cx)
            .host_payload("hexSetupState")
            .filter(|state| state["machineId"].as_str() == self.dictate.machine.as_deref());
        match followed {
            Some(state) => state["percent"].as_u64(),
            None => hex["setupPercent"].as_u64(),
        }
    }

    /// The Settings preview opens Remove Hex's dialog without a click.
    pub(crate) fn apply_hex_preview_state(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).request().preview_state.as_deref() == Some("dictation-hex-remove") {
            self.dictate.hex_remove_confirm = true;
        }
    }

    /// The status line and help for the Hex row's state.
    fn hex_status(&self, hex: &Value, state: &str, setup: Option<u64>) -> HexStatus {
        let says = |title: &str, help: Option<String>| HexStatus {
            title: title.to_string(),
            help,
        };
        if let Some(percent) = setup {
            return says(
                "Setting up Hex",
                Some(ghostex_i18n::tr_args(
                    "{percent}% done. It carries on if you close Settings.",
                    &[("percent", &percent.to_string())],
                )),
            );
        }
        if self.dictate.hex_removing.is_some() {
            return says("Removing Hex…", None);
        }
        let problem = hex["problem"]["message"].as_str().map(str::to_string);
        match state {
            "notInstalled" => match hex["olderVersion"].as_str() {
                Some(version) => says(
                    "Hex 3 isn't installed",
                    Some(if self.dictate.machine.is_none() { ghostex_i18n::tr_args("{computer} has Hex {version}, which Ghostex can't dictate with. Hex 3 is a free app that turns your speech into text on your computer.", &[("computer", &crate::host_name::local_computer_name()), ("version", version)]) } else { ghostex_i18n::tr_args("That computer has Hex {version}, which Ghostex can't dictate with. Hex 3 is a free app that turns your speech into text on your computer.", &[("version", version)]) }),
                ),
                None => says(
                    "Hex isn't installed",
                    Some("Dictation runs on Hex, a free app that turns your speech into text on your computer.".to_string()),
                ),
            },
            "notRunning" => says(
                "Hex isn't running",
                Some(if self.dictate.machine.is_none() {
                    "Ghostex opens Hex by itself when you dictate.".to_string()
                } else {
                    "Dictation needs Hex open on that computer. Turn on Open at login in Hex there so it starts with that computer.".to_string()
                }),
            ),
            "ready" => {
                let no_models = hex["models"].as_array().is_none_or(Vec::is_empty);
                match (no_models, problem) {
                    (true, _) => says(
                        "Hex has no speech model yet",
                        Some(
                            "Ghostex downloads one for you. Models you download in Hex show up here too."
                                .to_string(),
                        ),
                    ),
                    (false, problem) => says("Hex is running", problem),
                }
            }
            _ => says("Hex needs attention", problem),
        }
    }

    /// The Hex row while it is still to come: beside each other in one line, or its help and
    /// buttons under its name.
    pub(super) fn hex_row_coming(
        &self,
        p: &SettingsPalette,
        lines: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = skeleton(p, self.check_again(p, cx));
        let (spec, body) = if lines < 2 {
            let model = div().w(px(HEX_MODEL_PICKER_WIDTH)).h(px(CONTROL_HEIGHT));
            let controls = h_flex()
                .gap(px(8.0))
                .child(skeleton(p, model))
                .child(button);
            (RowSpec::coming_name(1), controls)
        } else {
            let help = waiting_bar(p, 300.0, 18.5);
            let lines = v_flex().w_full().gap(px(10.0));
            let lines = lines.child(help).child(h_flex().child(button));
            (RowSpec::coming_name(1).wide(), lines)
        };
        setting_row(p, "dictateHex", spec, None, body.into_any_element(), cx)
    }

    /// Remove Hex's row while it isn't known yet whether there is one, as the last time.
    pub(super) fn hex_remove_row_coming(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = self.remove_button(p, cx);
        let spec = RowSpec::coming_row(3);
        setting_row(p, "dictateHexRemove", spec, None, button, cx)
    }

    fn check_again(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        settings_button(
            p,
            "dictate-hex-check",
            "Check again",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| page.refresh_dictate_quietly(cx),
            cx,
        )
    }

    fn remove_button(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        settings_button(
            p,
            "dictate-hex-remove",
            "Remove…",
            None,
            ButtonVariant::Outline,
            (self.dictate.wait).off(self.dictate.hex_checked, false, cx),
            None,
            |page: &mut Self, window, cx| {
                page.dictate.hex_remove_confirm = true;
                page.dictate.hex_remove_focus.focus(window, cx);
                cx.notify();
            },
            cx,
        )
    }

    /// The Hex row, and how many lines it takes.
    pub(super) fn hex_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, usize)> {
        let answer = self.dictate.answer.clone()?;
        if answer["settings"]["engine"] != "hex" || !Self::hex_offered(&answer) {
            return None;
        }
        let hex = &answer["hex"];
        let state = hex["state"].as_str().unwrap_or("notRunning");
        let local = self.dictate.machine.is_none();
        let setup = self.hex_setup_percent(hex, cx);
        let removing = self.dictate.hex_removing.is_some();
        let status = self.hex_status(hex, state, setup);
        let check_again = self.check_again(p, cx);
        let hex_link = self.hex_link(p, HEX_SITE, "anoma.ly/hex", "dictate-hex-site", cx);
        let open_hex = {
            let opening = self.dictate.hex_opening.is_some();
            settings_button(
                p,
                "dictate-hex-open",
                if opening { "Opening…" } else { "Open Hex" },
                None,
                ButtonVariant::Default,
                opening,
                None,
                |page: &mut Self, _window, cx| page.open_hex(cx),
                cx,
            )
        };
        // Open Hex starts the app on this computer, which a web page can't.
        let can_open = local
            && cfg!(any(
                target_os = "macos",
                target_os = "windows",
                target_os = "linux"
            ));
        let mut compact = false;
        let controls: Vec<AnyElement> = match state {
            _ if setup.is_some() => vec![self.hex_setup_button(p, "Show progress", cx)],
            _ if removing => Vec::new(),
            "notInstalled" => {
                let label = if hex["olderVersion"].is_string() {
                    "Install Hex 3"
                } else {
                    "Install Hex"
                };
                vec![self.hex_setup_button(p, label, cx), hex_link]
            }
            "ready" => {
                let options: Vec<SettingOption> = hex["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|model| {
                        Some(SettingOption {
                            label: model["name"].as_str()?.to_string(),
                            value: model["id"].as_str()?.to_string(),
                        })
                    })
                    .collect();
                if options.is_empty() {
                    vec![self.hex_setup_button(p, "Finish setup", cx), check_again]
                } else {
                    let value = hex["model"]
                        .as_str()
                        .or(answer["settings"]["hexModel"].as_str())
                        .unwrap_or_default()
                        .to_string();
                    compact = status.help.is_none();
                    vec![
                        settings_select(
                            self,
                            p,
                            "dictate-hex-model",
                            &options,
                            &value,
                            Some(HEX_MODEL_PICKER_WIDTH),
                            false,
                            None,
                            |page: &mut Self, value, _window, cx| {
                                page.set_dictate(json!({ "hexModel": value }), cx)
                            },
                            window,
                            cx,
                        ),
                        check_again,
                    ]
                }
            }
            "notRunning" => {
                let mut buttons = Vec::new();
                if can_open {
                    buttons.push(open_hex);
                }
                buttons.push(check_again);
                buttons
            }
            _ => vec![check_again],
        };
        let version = hex["version"].as_str().unwrap_or_default();
        let tooltip = (state == "ready" && setup.is_none() && !removing).then(|| {
            let place = if local {
                crate::host_name::local_computer_name()
            } else {
                ghostex_i18n::tr("that computer").to_string()
            };
            ghostex_i18n::tr_args(
                "Hex {version}. Recordings stay on {place}.",
                &[("version", version), ("place", &place)],
            )
        });
        let body = hex_body(p, &status, controls, compact);
        let mut spec = RowSpec::new(status.title.clone());
        if let Some(tooltip) = tooltip {
            spec = spec.description(tooltip);
        }
        if !compact {
            spec = spec.wide();
        }
        let row = setting_row(p, "dictateHex", spec, None, body, cx);
        Some((row, if compact { 1 } else { 2 }))
    }

    /// A link-styled control that opens `url` in the browser.
    fn hex_link(
        &self,
        p: &SettingsPalette,
        url: &'static str,
        label: &str,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(hsla(p.primary))
            .hover(|this| this.underline())
            .tooltip(tooltip_text(url))
            .on_click(cx.listener(move |page, _: &ClickEvent, _window, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "openExternalUrl", "url": url }),
                    cx,
                );
            }))
            .child(format!("{label} ↗"))
            .into_any_element()
    }

    /// Opens the dialog that sets Hex up on the shown computer, where its setup is now.
    fn hex_setup_button(
        &self,
        p: &SettingsPalette,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_button(
            p,
            "dictate-hex-setup",
            label,
            None,
            ButtonVariant::Default,
            false,
            None,
            |page: &mut Self, _window, cx| {
                let mut open = json!({ "type": "open", "modal": "hexSetup" });
                if let Some(machine) = &page.dictate.machine {
                    open["machineId"] = json!(machine);
                }
                store_host_message(&page.store, open, cx);
            },
            cx,
        )
    }

    /// Remove Hex, for a Hex that Ghostex installed: what it frees, and its button.
    pub(super) fn hex_remove_row(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let bytes = self.dictate.hex_removable?;
        let answer = self.dictate.answer.as_ref()?;
        if self.dictate.hex_removing.is_some()
            || self.hex_setup_percent(&answer["hex"], cx).is_some()
        {
            return None;
        }
        let button = self.remove_button(p, cx);
        Some(setting_row(
            p,
            "dictateHexRemove",
            RowSpec::new("Remove Hex").description(ghostex_i18n::tr_args(
                "Deletes the Hex that Ghostex installed and its speech models. Frees {size}.",
                &[("size", &freed(bytes))],
            )),
            None,
            button,
            cx,
        ))
    }

    /// Asks the shown computer whether its Hex is Ghostex's to remove, and what that frees.
    pub(super) fn read_hex_removable(&mut self, installed: bool, cx: &mut Context<Self>) {
        if !installed {
            self.take_hex_removable(None);
            return;
        }
        let machine = self.dictate.machine.clone();
        let page = cx.entity().downgrade();
        store_machine_gxserver_rpc(
            &self.store,
            machine.clone().as_deref(),
            HEX_ENDPOINT,
            json!({ "action": "setupState", "tool": "hex", "includeRemovable": true }),
            READ_TIMEOUT,
            move |result, cx| {
                let _ = page.update(cx, |page, cx| {
                    if page.dictate.machine != machine {
                        return;
                    }
                    // Older Ghostex versions there have no Remove Hex.
                    let bytes = result.ok().and_then(|view| view["removableBytes"].as_u64());
                    page.take_hex_removable(bytes);
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Open Hex, then check again by itself until it runs (or about 20 seconds pass).
    fn open_hex(&mut self, cx: &mut Context<Self>) {
        if self.dictate.hex_opening.is_some() {
            return;
        }
        self.dictate.action_error = None;
        post_store_message(&self.store, json!({ "type": "hexOpen" }), cx);
        self.dictate.hex_opening = Some(cx.spawn(async move |page, cx| {
            for _ in 0..OPEN_POLLS {
                cx.background_executor().timer(OPEN_POLL).await;
                let Ok(running) = page.update(cx, |page, cx| {
                    let running = page
                        .dictate
                        .answer
                        .as_ref()
                        .is_some_and(|answer| answer["hex"]["state"] != "notRunning");
                    if !running {
                        page.refresh_dictate_quietly(cx);
                    }
                    running
                }) else {
                    return;
                };
                if running {
                    break;
                }
            }
            let _ = page.update(cx, |page, cx| {
                page.dictate.hex_opening = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The Remove Hex confirm.
    pub(crate) fn render_hex_remove_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.dictate.hex_remove_confirm {
            return None;
        }
        let bytes = self.dictate.hex_removable?;
        let p = &p.nested_dialog();
        let cancel = settings_button(
            p,
            "dictate-hex-remove-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.dictate.hex_remove_confirm = false;
                cx.notify();
            },
            cx,
        );
        let confirm = settings_button(
            p,
            "dictate-hex-remove-confirm",
            "Remove Hex",
            None,
            ButtonVariant::DestructiveDialog,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.dictate.hex_remove_confirm = false;
                page.remove_hex(cx);
            },
            cx,
        );
        let focus: FocusHandle = self.dictate.hex_remove_focus.clone();
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new(
                "dictate-hex-remove-dialog",
                super::super::machine_picker::question_naming(
                    "Remove Hex?",
                    "from",
                    super::super::machine_picker::changed_computer(self.store.read(cx)).as_deref(),
                ),
            )
                .width(440.0)
                .spacing(20.0, 14.0)
                .description(ghostex_i18n::tr_args("This frees {size}. Dictating with Hex stops working until you install it again; Past recordings stay.", &[("size", &freed(bytes))])),
            Vec::new(),
            Some(dialog_footer(vec![cancel, confirm])),
            Some(&focus),
            |page: &mut Self, _window, cx| {
                page.dictate.hex_remove_confirm = false;
                cx.notify();
            },
            window,
            cx,
        ))
    }

    /// Removes the shown computer's Hex and follows it until it ends.
    fn remove_hex(&mut self, cx: &mut Context<Self>) {
        if self.dictate.hex_removing.is_some() {
            return;
        }
        self.dictate.action_error = None;
        let machine = self.dictate.machine.clone();
        self.dictate.hex_removing = Some(cx.spawn(async move |page, cx| {
            let mut params = json!({ "action": "start", "tool": "hex", "operation": "uninstall" });
            let mut started = false;
            let failure = loop {
                let asked = page.update(cx, |page, cx| {
                    let (sender, receiver) = futures::channel::oneshot::channel();
                    store_machine_gxserver_rpc(
                        &page.store,
                        machine.as_deref(),
                        HEX_ENDPOINT,
                        params.clone(),
                        READ_TIMEOUT,
                        move |result, _| {
                            let _ = sender.send(result);
                        },
                        cx,
                    );
                    receiver
                });
                let Ok(receiver) = asked else {
                    return;
                };
                match receiver.await {
                    Ok(Ok(tool)) => match tool["job"]["status"].as_str() {
                        Some("queued" | "running") => {}
                        Some("failed") => {
                            break Some(
                                tool["job"]["error"]
                                    .as_str()
                                    .unwrap_or("It didn't finish.")
                                    .to_string(),
                            );
                        }
                        _ => break None,
                    },
                    Ok(Err(error)) if !started => break Some(error),
                    // A dropped answer is asked again on the next tick.
                    _ => {}
                }
                started = true;
                params = json!({ "action": "read", "tool": "hex" });
                cx.background_executor().timer(REMOVE_POLL).await;
            };
            let _ = page.update(cx, |page, cx| {
                page.dictate.hex_removing = None;
                if let Some(error) = failure {
                    page.dictate.action_error = Some(format!("{REMOVE_FAILED}{error}"));
                }
                page.refresh_dictate_quietly(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// The row's body: the help line, then the buttons. A `compact` row (Hex
/// running with nothing to say) is just its buttons, on the right of the status line.
fn hex_body(
    p: &SettingsPalette,
    status: &HexStatus,
    controls: Vec<AnyElement>,
    compact: bool,
) -> AnyElement {
    let controls_row = h_flex()
        .gap(px(8.0))
        .items_center()
        .flex_wrap()
        .children(controls)
        .into_any_element();
    if compact {
        return controls_row;
    }
    let muted_text = |text: String| {
        div()
            .text_size(px(13.0))
            .line_height(px(18.5))
            .text_color(hsla(p.muted))
            .child(text)
    };
    v_flex()
        .w_full()
        .gap(px(10.0))
        .children(status.help.clone().map(muted_text))
        .child(controls_row)
        .into_any_element()
}
