//! Settings > Agents' part of the switch to an agent's own installer (server/src/agent_cli/
//! switch_runs.rs, CDXC:Updates 2026-12-12): "Switch, no more passwords" on an agent the Linux
//! package manager installed, with the same confirmation as its Updates card, and Remove while the
//! package manager's copy is still installed after a switch that stopped before removing it.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{ButtonSize, ButtonVariant, settings_button_sized};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::super::updates::switch::{SwitchOffer, switch_button, switch_confirmation};
use super::AgentsTab;
use super::cli::CliState;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

impl AgentsTab {
    /// The switch's offer, its confirmation, or Remove for the copy a stopped switch left.
    pub(super) fn render_cli_switch(
        &mut self,
        p: &SettingsPalette,
        agent_id: &str,
        state: &CliState,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let command_id = format!("agentSwitchInstall:{agent_id}");
        let machine_id = self.shown_machine.clone();
        let computer = machine_id.as_ref().map(|_| self.cli_machine_label());
        let open_terminal = {
            let store = self.store.clone();
            let message = json!({
                "type": "openShownCommandTerminal",
                "commandId": command_id,
                "machineId": machine_id,
            });
            move |cx: &mut Context<Self>| post_store_message(&store, message.clone(), cx)
        };
        let line = |text: String| {
            div()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(13.0))
                .line_height(px(16.0))
                .text_color(hsla(p.muted))
                .child(text)
        };
        if let Some(left) = &state.system_copy_left {
            let remove = settings_button_sized(
                p,
                SharedString::from(format!("agent-cli-remove-system-copy-{agent_id}")),
                "Remove",
                None,
                ButtonVariant::Default,
                ButtonSize::Xs,
                false,
                None,
                move |_page: &mut Self, _window, cx| open_terminal(cx),
                cx,
            );
            return Some(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(line(ghostex_i18n::tr_args("The {manager} copy of {name} is still installed beside its own copy. Remove opens a terminal that asks for your password once.", &[("manager", &left.manager), ("name", &left.name)])))
                    .child(h_flex().child(remove))
                    .into_any_element(),
            );
        }
        let fields = state.no_password_switch.as_ref()?;
        if self.cli_confirm_switch.as_deref() == Some(agent_id) {
            let offer = SwitchOffer {
                command_id: String::new(),
                machine_id: None,
                computer,
                name: fields.name.clone(),
                manager: fields.manager.clone(),
                folder: fields.folder.clone(),
            };
            return Some(
                div()
                    .w_full()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .child(switch_confirmation(
                        p,
                        &format!("agent-cli-{agent_id}"),
                        &offer,
                        |page: &mut Self, _window, cx| {
                            page.cli_confirm_switch = None;
                            cx.notify();
                        },
                        move |page: &mut Self, _window, cx| {
                            page.cli_confirm_switch = None;
                            open_terminal(cx);
                            cx.notify();
                        },
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        let open = agent_id.to_string();
        Some(
            v_flex()
                .w_full()
                .gap(px(8.0))
                .child(line(match &computer { Some(computer) => ghostex_i18n::tr_args("{manager} installed {name} on {computer}, so every update needs your password. Switch to its own installer in {folder}, and later updates run with one click.", &[("manager", &fields.manager), ("name", &fields.name), ("computer", computer), ("folder", &fields.folder)]), None => ghostex_i18n::tr_args("{manager} installed {name} here, so every update needs your password. Switch to its own installer in {folder}, and later updates run with one click.", &[("manager", &fields.manager), ("name", &fields.name), ("folder", &fields.folder)]) }))
                .child(h_flex().child(switch_button(
                    p,
                    format!("agent-cli-switch-{agent_id}"),
                    move |page: &mut Self, _window, cx| {
                        page.cli_confirm_switch = Some(open.clone());
                        cx.notify();
                    },
                    cx,
                )))
                .into_any_element(),
        )
    }
}
