//! When connectors start: the switch Start connectors only when used and, while it is on, each
//! connector this computer runs with its own choice (CDXC:Connectors 2026-12-28 in
//! server/src/connectors/agent/when_used.rs). The names come with `/api/readConnectorsMap`.
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    RowSpec, setting_row, settings_note_row, settings_section, settings_segmented, toggle_field,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{list, text};
use gpui::{AnyElement, Context, Div, SharedString};
use serde_json::{Value, json};

const SWITCH: &str = "connectorsStartWhenUsed";
const EVERY_CHAT: &str = "connectorsStartWithEveryChat";
const WHEN_USED: &str = "whenUsed";
const WITH_EVERY_CHAT: &str = "withEveryChat";

impl ConnectorsTab {
    pub(super) fn starts_when_used(&self, cx: &Context<Self>) -> bool {
        self.store.read(cx).values().bool(SWITCH)
    }

    pub(super) fn when_used_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let store = self.store.clone();
        let values = store.read(cx).values().clone();
        let on = self.starts_when_used(cx);
        if on && !self.programs_asked {
            // Turned on since the page was opened, here or on the phone.
            self.read_map(cx);
        }
        let mut rows = vec![toggle_field(
            self,
            p,
            SWITCH,
            RowSpec::new("Start connectors only when used")
                .description("Many connectors are programs that start with every chat and stay in memory until it closes. With this on, each one starts the first time an agent uses it and stops after 10 minutes without use, so many open chats take much less memory. Agents see all their tools from the start.\n\nFor Claude and Codex chats on this computer, from the next time each one starts. Connectors on the web don't take memory here and stay as they are.")
                .keyed(&values, SWITCH),
            on,
            cx,
        )];
        if on {
            let every_chat = names(&store.read(cx).value(EVERY_CHAT));
            let programs = self
                .map
                .as_ref()
                .map(|map| list(map, "programs"))
                .unwrap_or_default();
            for program in &programs {
                rows.push(self.program_row(p, program, &every_chat, cx));
            }
            if programs.is_empty() && self.programs_known {
                rows.push(settings_note_row(
                    p,
                    "There is nothing to start later: Claude and Codex have no connectors of their own that run on this computer, or an administrator manages them.",
                ));
            }
        }
        settings_section(p, "When connectors start", None, None, rows)
    }

    fn program_row(
        &mut self,
        p: &SettingsPalette,
        program: &Value,
        every_chat: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = text(program, "name");
        let agents = list(program, "agents")
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        let agents = crate::app::window::settings_modal::fields::and_list(&agents);
        let id = SharedString::from(format!("connectors-start-{name}"));
        let options = [
            (WHEN_USED, "When used"),
            (WITH_EVERY_CHAT, "With every chat"),
        ]
        .map(|(value, label)| SettingOption {
            label: label.to_string(),
            value: value.to_string(),
        });
        let chosen = if every_chat.contains(&name) {
            WITH_EVERY_CHAT
        } else {
            WHEN_USED
        };
        let changed = name.clone();
        let control = settings_segmented(
            p,
            &id,
            &options,
            Some(chosen),
            move |page: &mut Self, choice, _window, cx| {
                let store = page.store.clone();
                let mut kept = names(&store.read(cx).value(EVERY_CHAT));
                kept.retain(|name| *name != changed);
                if choice == WITH_EVERY_CHAT {
                    kept.push(changed.clone());
                    kept.sort();
                }
                store.update(cx, |store, cx| {
                    store.update_setting(EVERY_CHAT, json!(kept), cx)
                });
            },
            cx,
        );
        setting_row(
            p,
            id,
            RowSpec::new(crate::app::screenshot_mode::masked_string(name))
                .dependent()
                .description("With every chat suits a connector that has to be ready before it is used, or that should keep something open while nobody uses it, like a browser window.")
                .readout(agents),
            None,
            control,
            cx,
        )
    }
}

fn names(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}
