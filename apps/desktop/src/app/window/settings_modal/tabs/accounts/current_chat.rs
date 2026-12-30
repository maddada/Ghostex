//! Only the native chat that opened Settings can be changed here. Use its existing Accounts
//! action so the busy check, queued card, cancellation and errors all belong to gx-chat-core.
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, settings_icon, settings_list_item, settings_sized_button,
    waiting_bar,
};
use super::super::super::model::SettingsOpenRequest;
use super::super::super::palette::SettingsPalette;
use super::data::Account;
use super::{AccountsTab, widgets::account_text};
use crate::app::native_chat::state::NativeChatView;
use gpui::{AnyElement, App, Context, Entity, IntoElement, ParentElement as _, div};
use serde_json::json;

#[derive(Clone, Debug)]
pub(crate) struct CurrentChat {
    view: gpui::WeakEntity<NativeChatView>,
    agent: String,
    title: String,
    id: String,
    account: Option<String>,
}

impl SettingsOpenRequest {
    pub(crate) fn bind_account_chat(
        &mut self,
        view: &Entity<NativeChatView>,
        row: &ghostex_gx_core::protocol::PresentationSession,
    ) {
        let Some(agent @ ("claude" | "codex" | "grok")) = row.agent_id.as_deref() else {
            return;
        };
        if row.agentbox.is_some() {
            return;
        }
        self.account_chat = Some(CurrentChat {
            view: view.downgrade(),
            id: row.session_id.clone(),
            title: row
                .display_title
                .clone()
                .unwrap_or_else(|| row.title.clone()),
            agent: agent.into(),
            account: row.account_id.clone(),
        });
    }
}

impl AccountsTab {
    fn current_chat(&self, cx: &App) -> Option<CurrentChat> {
        if self.sign_ins_denied(cx) {
            return None;
        }
        let mut chat = self.store.read(cx).request().account_chat.clone()?;
        let view = chat.view.upgrade()?;
        let view = view.read(cx);
        let machine = self
            .client
            .read(cx)
            .machine()
            .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
        if view.config.machine_id != machine || view.config.session_id != chat.id {
            return None;
        }
        let session = &view.snapshot["accountPanel"]["session"];
        if session["usesOwnLogin"] == true {
            return None;
        }
        if let Some(id) = session["accountId"].as_str() {
            chat.account = Some(id.into());
        }
        Some(chat)
    }

    pub(super) fn chat_caption(&self, account: &Account, cx: &App) -> Option<String> {
        let chat = self.current_chat(cx)?;
        (chat.account.as_deref() == Some(account.id().as_str())).then(|| {
            ghostex_i18n::tr_args(
                "{account} · Current chat",
                &[("account", &account_text(&chat.title, self.hide_emails(cx)))],
            )
        })
    }

    pub(super) fn chat_row(
        &self,
        p: &SettingsPalette,
        target: Option<&Account>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let chat = self.current_chat(cx)?;
        let title = account_text(&chat.title, self.hide_emails(cx));
        let (note, label, id) = if let Some(account) = target {
            if account.provider() != chat.agent
                || account.user_disabled()
                || account.status() != "ready"
            {
                return None;
            }
            if chat.account.as_deref() == Some(account.id().as_str()) {
                ("Using this account".to_string(), "Open chat", None)
            } else {
                (
                    "Switching reopens its history and keeps new chat defaults.".into(),
                    "Use in this chat",
                    Some(account.id()),
                )
            }
        } else {
            let used = chat.account.as_deref()?;
            let list = match &self.client.read(cx).data {
                Some(data) => data.accounts(),
                None => self.sidebar_accounts(cx).accounts(),
            };
            let note = match list.iter().find(|account| account.id() == used) {
                Some(account) => ghostex_i18n::tr_args(
                    "{account} · Current chat",
                    &[(
                        "account",
                        &account_text(&account.shown_name(), self.hide_emails(cx)),
                    )],
                ),
                // Its account's name is still to come.
                None if self.never_read(cx) => String::new(),
                None => return None,
            };
            (note, "Open chat", None)
        };
        let note = match note.is_empty() {
            true => waiting_bar(p, 150.0, 18.2),
            false => div().child(note),
        };
        let button = settings_sized_button(
            p,
            "accounts-open-current-chat",
            label,
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, window, cx| {
                let Some(active) = page.current_chat(cx).filter(|active| active.id == chat.id)
                else {
                    return;
                };
                if let Some(view) = active.view.upgrade() {
                    if let Some(id) = &id {
                        view.update(cx,|view,cx|view.invoke(json!({"type":"accounts","request":{"operation":"select","accountId":id}}),cx));
                    }
                    page.return_to_work(window, cx);
                }
            },
            cx,
        );
        Some(settings_list_item(
            p,
            None,
            Some(
                settings_icon("modals/settings/message-circle.svg", 17., p.muted)
                    .into_any_element(),
            ),
            title,
            Some(note.into_any_element()),
            Some(button),
        ))
    }
}
