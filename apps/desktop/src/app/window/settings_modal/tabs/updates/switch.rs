//! "Switch, no more passwords" on an agent card that the Linux package manager installed: a
//! confirmation that says what the switch does, then a terminal on the agent's computer that
//! installs its own copy and removes the package (server/src/agent_cli/switch_runs.rs, CDXC:Updates
//! 2026-12-12).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{ButtonSize, ButtonVariant, settings_button_sized};
use super::super::super::palette::SettingsPalette;
use super::UpdatesTab;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

/// The offer an agent card carries (`noPasswordSwitch` on its Updates item and in the agent's
/// state on Settings > Agents).
pub(crate) struct SwitchOffer {
    /// What Switch opens (`agentSwitchInstall:<agent>`, server/src/shown_commands/).
    pub(crate) command_id: String,
    /// The saved remote machine's id for another computer's card.
    pub(crate) machine_id: Option<String>,
    pub(crate) computer: Option<String>,
    pub(crate) name: String,
    pub(crate) manager: String,
    pub(crate) folder: String,
}

impl SwitchOffer {
    pub(super) fn of(item: &Value) -> Option<Self> {
        let offer = item["noPasswordSwitch"].as_object()?;
        let text = |key: &str| {
            offer
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let machine_id = item["computer"]
            .as_str()
            .filter(|computer| !computer.is_empty() && *computer != "local")
            .map(str::to_string);
        Some(Self {
            command_id: text("runInTerminal")?,
            computer: machine_id.as_ref().map(|_| {
                item["computerName"]
                    .as_str()
                    .unwrap_or(ghostex_i18n::tr("that computer"))
                    .to_string()
            }),
            machine_id,
            name: item["name"]
                .as_str()
                .unwrap_or(ghostex_i18n::tr("the agent"))
                .to_string(),
            manager: text("manager").unwrap_or_else(|| "system".to_string()),
            folder: text("folder")
                .unwrap_or_else(|| ghostex_i18n::tr("your home folder").to_string()),
        })
    }
}

impl UpdatesTab {
    /// The card's "Switch, no more passwords" button, which opens the confirmation.
    pub(super) fn switch_button(
        &self,
        p: &SettingsPalette,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = id.to_string();
        switch_button(
            p,
            format!("updates-switch-{id}"),
            move |tab: &mut Self, _window, cx| {
                tab.confirm_switch = Some(open.clone());
                cx.notify();
            },
            cx,
        )
    }

    /// What the switch does, before it runs: the card's body while it is open.
    pub(super) fn switch_confirmation(
        &self,
        p: &SettingsPalette,
        id: &str,
        offer: &SwitchOffer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (command_id, machine_id) = (offer.command_id.clone(), offer.machine_id.clone());
        switch_confirmation(
            p,
            &format!("updates-{id}"),
            offer,
            |tab: &mut Self, _window, cx| {
                tab.confirm_switch = None;
                cx.notify();
            },
            move |tab: &mut Self, _window, cx| {
                tab.confirm_switch = None;
                tab.post(
                    json!({
                        "type": "openShownCommandTerminal",
                        "commandId": command_id,
                        "machineId": machine_id,
                    }),
                    cx,
                );
                cx.notify();
            },
            cx,
        )
    }
}

/// "Switch, no more passwords".
pub(crate) fn switch_button<V: 'static>(
    p: &SettingsPalette,
    id: String,
    on_click: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_button_sized(
        p,
        SharedString::from(id),
        "Switch, no more passwords",
        None,
        ButtonVariant::Outline,
        ButtonSize::Xs,
        false,
        None,
        on_click,
        cx,
    )
}

/// What the switch does, then Cancel and Switch.
pub(crate) fn switch_confirmation<V: 'static>(
    p: &SettingsPalette,
    id: &str,
    offer: &SwitchOffer,
    on_cancel: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    on_switch: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let name = &offer.name;
    let title = match &offer.computer {
        Some(computer) => ghostex_i18n::tr_args(
            "Switch {name} on {computer} to its own installer?",
            &[("name", name), ("computer", computer)],
        ),
        None => ghostex_i18n::tr_args("Switch {name} to its own installer?", &[("name", name)]),
    };
    let points = [
        ghostex_i18n::tr_args(
            "Installs {name} in {folder} with its official installer. That needs no password.",
            &[("name", name), ("folder", &offer.folder)],
        ),
        ghostex_i18n::tr_args(
            "Then removes the {manager} copy, which needs your password one last time, in a terminal.",
            &[("manager", &offer.manager)],
        ),
        ghostex_i18n::tr_args(
            "The system update stops updating {name}, and Ghostex updates it with one click instead.",
            &[("name", name)],
        ),
    ];
    let cancel = settings_button_sized(
        p,
        SharedString::from(format!("{id}-switch-cancel")),
        "Cancel",
        None,
        ButtonVariant::Outline,
        ButtonSize::Xs,
        false,
        None,
        on_cancel,
        cx,
    );
    let switch = settings_button_sized(
        p,
        SharedString::from(format!("{id}-switch-confirm")),
        "Switch",
        None,
        ButtonVariant::Default,
        ButtonSize::Xs,
        false,
        None,
        on_switch,
        cx,
    );
    let line = |text: String| {
        h_flex()
            .items_start()
            .gap(px(7.0))
            .child(div().flex_shrink_0().child("•"))
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(px(6.0))
        .text_size(px(13.0))
        .line_height(px(17.0))
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(14.0))
                .text_color(hsla(p.foreground))
                .child(title),
        )
        .child(
            v_flex()
                .gap(px(3.0))
                .text_color(hsla(p.foreground_alpha(0.78)))
                .children(points.into_iter().map(line)),
        )
        .child(div().text_color(hsla(p.muted)).child(ghostex_i18n::tr(
            "Your sessions, settings and sign-in stay as they are.",
        )))
        .child(
            h_flex()
                .mt(px(4.0))
                .justify_end()
                .gap(px(6.0))
                .child(cancel)
                .child(switch),
        )
        .into_any_element()
}
