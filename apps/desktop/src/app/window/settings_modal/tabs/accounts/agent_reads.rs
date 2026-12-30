//! Settings › Accounts › What Ghostex reads: Allow or Don't allow for the
//! Claude and Codex sign-ins, and the Read chats from outside Ghostex switch
//! (CDXC:AgentDataAccess 2026-11-29 DECISION in server/src/agent_data_access.rs). Both settings sync
//! to every computer even with Settings › Sync off
//! (packages/gx-core/src/settings_sync/settings_keys.rs), so the section looks the same on every
//! computer and on the phone (apps/mobile/app/src/accounts/AgentReadsSection.tsx).
use super::super::super::super::native_modal_kit::hsla;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_list_item_wrapped,
    settings_list_item_wrapped_with_icon, settings_section, settings_sized_button, switch_control,
    toggle_from_row,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsStore;
use super::AccountsTab;
use super::widgets::account_logo;
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, App, Context, IntoElement, ParentElement as _, Styled as _, div, px};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

pub(super) const SECTION: &str = "agentReads";
const SIGN_INS: &str = "agentSignIns";
const OUTSIDE_CHATS: &str = "readChatsOutsideGhostex";

const SIGN_INS_TITLE: &str = "Claude and Codex sign-ins";
const ASK_LINE: &str = "Ghostex reads them to show your usage and limits, switch accounts when one hits its limit, claim free limit resets, open Claude cloud sessions and use ChatGPT for voice.";
const DETAILS_LINE: &str = "It reads the sign-in files Claude Code and Codex keep, the copies Claude Swap and Codex Swap save and, on a Mac, their Keychain items. They go to Anthropic or OpenAI, and your Codex sign-in also to your cloud boxes.";
const ALLOWED_LINE: &str = "Allowed for usage, switching, resets, cloud chats and ChatGPT voice.";
const DENIED_LINE: &str = "Not allowed. Usage and limits, account switching and badges, limit resets, Claude cloud sessions and ChatGPT voice are off, and Allow turns them back on. Cloud boxes already running keep their copy of your Codex sign-in.";
const OUTSIDE_CHATS_LINE: &str = "Include these chats in search, import and usage history.";

/// The choice saved in the synced `agentSignIns`: `None` until someone picks Allow or Don't allow.
fn choice(value: &Value) -> Option<bool> {
    match value.get("choice").and_then(Value::as_str) {
        Some("allow") => Some(true),
        Some("deny") => Some(false),
        _ => None,
    }
}

/// Whether Don't allow is chosen.
pub(crate) fn sign_ins_denied(store: &SettingsStore) -> bool {
    choice(&store.value(SIGN_INS)) == Some(false)
}

impl AccountsTab {
    /// Whether Don't allow is chosen: the page then leaves out the accounts it can't read.
    pub(super) fn sign_ins_denied(&self, cx: &App) -> bool {
        sign_ins_denied(self.store.read(cx))
    }

    /// The choice in a word or two, for the row that opens it.
    pub(super) fn sign_ins_choice_words(&self, cx: &App) -> &'static str {
        match choice(&self.store.read(cx).value(SIGN_INS)) {
            Some(true) => "Allowed",
            Some(false) => "Not allowed",
            None => "Not chosen yet",
        }
    }

    /// Claude, Codex and Grok Build once it has several accounts, which the accounts list offers unless Don't allow is
    /// chosen (Cursor, Copilot and Antigravity read no Claude or Codex sign-in, so they stay).
    pub(crate) fn sign_in_providers(&self, cx: &App) -> &'static [&'static str] {
        if self.sign_ins_denied(cx) {
            &[]
        } else if let Some(data) = &self.client.read(cx).data {
            data.chat_providers()
        } else if self.last_rows(super::to_come::GROK_SAVED, 0, cx) > 0 {
            &super::data::CHAT_PROVIDERS
        } else {
            self.sidebar_accounts(cx).chat_providers()
        }
    }

    /// The What Ghostex reads section, `None` while a search hides both of its rows.
    pub(super) fn render_agent_reads_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (picked, outside_chats) = {
            let store = self.store.read(cx);
            (choice(&store.value(SIGN_INS)), store.bool(OUTSIDE_CHATS))
        };
        let rows = vec![
            self.sign_ins_row(p, picked, cx),
            self.outside_chats_row(p, outside_chats, cx),
        ];
        // The page's title says what these are.
        settings_section(p, "", None, None, rows).map(IntoElement::into_any_element)
    }

    /// Allow / Don't allow. Before a choice: one sentence, Details and both buttons; after it: one
    /// line and the button that changes it.
    fn sign_ins_row(
        &mut self,
        p: &SettingsPalette,
        picked: Option<bool>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = h_flex()
            .gap(px(4.0))
            .child(account_logo(p, "claude", 16.0))
            .child(account_logo(p, "codex", 16.0))
            .into_any_element();
        let choose = |allow: bool, variant: SizedButtonVariant, cx: &mut Context<Self>| {
            settings_sized_button(
                p,
                if allow {
                    "agent-sign-ins-allow"
                } else {
                    "agent-sign-ins-deny"
                },
                if allow { "Allow" } else { "Don't allow" },
                None,
                None,
                variant,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    let value = json!({
                        "choice": if allow { "allow" } else { "deny" },
                        "computer": crate::host_name::local_computer_name(),
                        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                    });
                    page.sign_ins_details = false;
                    page.change_access = false;
                    let store = page.store.clone();
                    store.update(cx, |store, cx| store.update_setting(SIGN_INS, value, cx));
                },
                cx,
            )
        };
        let changing = self.change_access;
        let change = |cx: &mut Context<Self>| {
            settings_sized_button(
                p,
                "change-sign-in-access",
                if changing { "Cancel" } else { "Change access" },
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _, cx| {
                    page.change_access = !page.change_access;
                    page.sign_ins_details = false;
                    cx.notify();
                },
                cx,
            )
        };
        match picked {
            Some(true) if !changing => settings_list_item_wrapped_with_icon(
                p,
                icon,
                ghostex_i18n::tr(SIGN_INS_TITLE),
                div()
                    .child(ghostex_i18n::tr(ALLOWED_LINE))
                    .into_any_element(),
                Some(change(cx)),
            ),
            Some(false) if !changing => settings_list_item_wrapped_with_icon(
                p,
                icon,
                ghostex_i18n::tr(SIGN_INS_TITLE),
                div()
                    .child(ghostex_i18n::tr(DENIED_LINE))
                    .into_any_element(),
                Some(change(cx)),
            ),
            _ => {
                let open = self.sign_ins_details;
                let details = settings_sized_button(
                    p,
                    "agent-sign-ins-details",
                    "Details",
                    None,
                    Some(if open {
                        "modals/settings/chevron-up.svg"
                    } else {
                        "modals/settings/chevron-down.svg"
                    }),
                    SizedButtonVariant::Ghost,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    |page: &mut Self, _window, cx| {
                        page.sign_ins_details = !page.sign_ins_details;
                        cx.notify();
                    },
                    cx,
                );
                let buttons = h_flex()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .child(choose(true, SizedButtonVariant::Primary, cx))
                    .child(choose(false, SizedButtonVariant::Outline, cx))
                    .child(details)
                    .when(changing, |row| row.child(change(cx)));
                let detail = v_flex()
                    .gap(px(8.0))
                    .child(div().child(ghostex_i18n::tr(ASK_LINE)))
                    .when(changing, |body| body.child(div().child(ghostex_i18n::tr("Don’t allow turns off these features. Saved logins stay on disk and running cloud boxes keep their copy."))))
                    .when(open, |this| {
                        this.child(div().text_color(hsla(p.muted)).child(ghostex_i18n::tr(DETAILS_LINE)))
                    })
                    .child(buttons.mt(px(2.0)))
                    .into_any_element();
                settings_list_item_wrapped_with_icon(
                    p,
                    icon,
                    ghostex_i18n::tr(SIGN_INS_TITLE),
                    detail,
                    None,
                )
            }
        }
    }

    /// Read chats from outside Ghostex: the whole row toggles it.
    fn outside_chats_row(
        &mut self,
        p: &SettingsPalette,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = "Read chats from outside Ghostex";
        let switch = switch_control(
            p,
            "readChatsOutsideGhostex-switch",
            title,
            on,
            false,
            None,
            |page: &mut Self, next, _window, cx| {
                let store = page.store.clone();
                store.update(cx, |store, cx| {
                    store.update_setting(OUTSIDE_CHATS, json!(next), cx)
                });
            },
            cx,
        );
        let (switch, press) = switch.into_row_parts();
        toggle_from_row(
            p,
            "readChatsOutsideGhostex-row",
            settings_list_item_wrapped(
                p,
                title,
                div()
                    .child(ghostex_i18n::tr(OUTSIDE_CHATS_LINE))
                    .into_any_element(),
                Some(switch.into_any_element()),
            ),
            press,
        )
    }
}
