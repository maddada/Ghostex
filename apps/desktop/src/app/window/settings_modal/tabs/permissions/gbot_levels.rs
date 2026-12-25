//! Settings > Agent Permissions > GBots: the level each GBot on this computer starts its chats at,
//! changed here or in GBot Settings, and a button that makes one follow the computer.
//!
//! SEE-ALSO: CDXC:GBots 2026-12-25 in server/src/gbots/level.rs (the user's decision, and why GBots
//! from before it keep the level they have until the user presses the button).
use super::super::super::super::gbot_settings_modal::{
    GBOT_APPROVALS, GBOT_FOLLOW, GBOT_FOLLOW_LABEL, gbot_approval_of,
};
use super::super::super::fields::{
    ButtonSize, setting_row, settings_button_sized, settings_select,
};
use super::*;

/// Wide enough for "Follow this computer (Ask for risky things)".
const LEVEL_SELECT_WIDTH: f32 = 330.0;

impl PermissionsTab {
    pub(super) fn read_gbots(&mut self, cx: &mut Context<Self>) {
        self.gbots_call(json!({ "op": "list" }), cx);
    }

    /// One `/api/gbots` call on this computer; a change reads the list again after it.
    fn gbots_call(&mut self, params: Value, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            return;
        }
        let read = params["op"] == "list";
        let this = cx.weak_entity();
        store_machine_gxserver_rpc(
            &self.store.clone(),
            None,
            "/api/gbots",
            params,
            CALL_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result {
                        Ok(answer) if read => {
                            page.gbots = answer["bots"].as_array().cloned().unwrap_or_default();
                        }
                        Ok(_) => {
                            page.error = None;
                            page.read_gbots(cx);
                        }
                        // GBots are off here: there is nothing to list.
                        Err(_) if read => page.gbots.clear(),
                        Err(error) => {
                            page.error = Some(error);
                            page.read_gbots(cx);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn set_gbot_level(&mut self, bot_id: &str, approval: &str, cx: &mut Context<Self>) {
        self.gbots_call(
            json!({ "op": "edit", "bot": bot_id, "approval": approval }),
            cx,
        );
    }

    pub(super) fn gbots_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let mut rows = Vec::new();
        for bot in self.gbots.clone() {
            // A gxserver that can't follow the computer answers no level to follow.
            let (Some(bot_id), Some(followed)) = (
                bot["botId"].as_str().map(str::to_string),
                bot["followedLevelLabel"].as_str(),
            ) else {
                continue;
            };
            let elsewhere = bot["computer"]
                .as_str()
                .is_some_and(|computer| computer != "this");
            let follow = if elsewhere {
                "Follow the computer it runs on".to_string()
            } else {
                format!("{GBOT_FOLLOW_LABEL} ({followed})")
            };
            let mut options = vec![option(&follow, GBOT_FOLLOW)];
            options.extend(
                GBOT_APPROVALS
                    .iter()
                    .map(|(id, label, _)| option(label, id)),
            );
            let current = gbot_approval_of(&bot);
            let id = row_id(format!("permissions-gbot-{bot_id}"));
            let picked = bot_id.clone();
            let select = settings_select(
                self,
                p,
                id,
                &options,
                &current,
                Some(LEVEL_SELECT_WIDTH),
                false,
                None,
                move |page: &mut Self, value, _window, cx| page.set_gbot_level(&picked, &value, cx),
                window,
                cx,
            );
            let button = (current != GBOT_FOLLOW).then(|| {
                settings_button_sized(
                    p,
                    row_id(format!("permissions-gbot-follow-{bot_id}")),
                    if elsewhere {
                        "Follow its computer"
                    } else {
                        GBOT_FOLLOW_LABEL
                    },
                    None,
                    ButtonVariant::Outline,
                    ButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.set_gbot_level(&bot_id, GBOT_FOLLOW, cx)
                    },
                    cx,
                )
            });
            let control = h_flex()
                .gap(px(8.0))
                .items_center()
                .children(button)
                .child(select)
                .into_any_element();
            let name = bot["name"].as_str().unwrap_or("GBot").to_string();
            rows.push(setting_row(p, id, RowSpec::new(name), None, control, cx));
        }
        if rows.is_empty() {
            return None;
        }
        rows.push(note_line(
            p,
            "New chats start at this level. A chat that is already open keeps its own, which its Mode menu changes. Messages from apps (the Bot API) always ask.",
        ));
        settings_section(
            p,
            "GBots",
            Some(
                "How much each GBot may do without asking. A new GBot follows this computer."
                    .into(),
            ),
            None,
            rows,
        )
    }
}
