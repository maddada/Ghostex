//! The workspace an account belongs to, and, outside Personal, whether it keeps its chats apart.
//! The menu changes the same lists as Settings > Workspaces (server/src/accounts/membership.rs);
//! the rules of keeping apart are the DECISION in server/src/accounts/apart.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{
    ListItemStatus, Off, Options, RowSpec, SizedButtonSize, SizedButtonVariant, setting_row,
    settings_list_item, settings_select, settings_sized_button, switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::super::workspaces::shown_workspace_name;
use super::AccountsTab;
use super::data::Account;
use super::editor::DETAIL_CONTROL_WIDTH;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};

const PERSONAL: &str = "personal";
/// Work while no workspace for work exists: choosing it makes one.
const NEW_WORK: &str = "new-work";
/// An account several workspaces picked. Choosing it changes nothing.
const SEVERAL: &str = "several";

/// The menu's options and the one that is chosen.
fn choices(workspaces: &[Value], held: &[String]) -> (Vec<SettingOption>, String) {
    let option = |label: &str, value: &str| SettingOption {
        label: label.into(),
        value: value.into(),
    };
    let text = |workspace: &Value, key: &str| workspace[key].as_str().unwrap_or("").to_string();
    let mut options: Vec<SettingOption> = workspaces
        .iter()
        .map(|w| option(&text(w, "name"), &text(w, "id")))
        .collect();
    if !options.iter().any(|o| o.value == PERSONAL) {
        options.insert(0, option("Personal", PERSONAL));
    }
    if !workspaces.iter().any(|w| w["kind"] == "work") {
        options.push(option("Work", NEW_WORK));
    }
    let value = match held {
        [] => PERSONAL.to_string(),
        [one] => one.clone(),
        several => {
            let names: Vec<String> = workspaces
                .iter()
                .filter(|w| several.contains(&text(w, "id")))
                .map(|w| text(w, "name"))
                .collect();
            options.insert(0, option(&names.join(", "), SEVERAL));
            SEVERAL.to_string()
        }
    };
    (options, value)
}

impl AccountsTab {
    /// Nothing for a computer whose Ghostex is from before accounts had a workspace.
    pub(super) fn workspace_rows(
        &mut self,
        p: &SettingsPalette,
        account: &Account,
        busy: Off,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = account.id();
        let unread = self.never_read(cx);
        let workspaces = {
            let data = self.client.read(cx).data.as_ref();
            data.and_then(|data| data.raw["workspaces"].as_array().cloned())
        };
        let workspaces = match workspaces {
            Some(workspaces) => workspaces,
            None if unread => Vec::new(),
            None => return Vec::new(),
        };
        let held = account.workspace_ids();
        let (mut options, value) = choices(&workspaces, &held);
        for option in &mut options {
            option.label = match option.value.as_str() {
                NEW_WORK => ghostex_i18n::tr(&option.label).to_string(),
                id => shown_workspace_name(id, &option.label),
            };
        }
        let outside = !held.is_empty() && !held.iter().any(|workspace| workspace == PERSONAL);
        // Grok Build accounts always share their chats (`GROK_SHARES` in gxserver's apart.rs).
        let can_keep_apart = account.provider() != "grok";
        let about = if can_keep_apart {
            "Accounts in Personal share their chats, so you can go on with any of them. An account in Work or another workspace of yours is the one its projects use, and it can keep its chats apart."
        } else {
            "An account in Work or another workspace of yours is the one its projects use. Grok Build accounts on a computer always share their chats."
        };
        let row = RowSpec::new("Workspace").description(about);
        let row = match unread {
            true => row.coming(true),
            false => row,
        };
        let select = settings_select(
            self,
            p,
            SharedString::from(format!("account-editor-{id}-workspace")),
            Options::said(&options),
            &value,
            Some(DETAIL_CONTROL_WIDTH),
            busy,
            Some("Accounts are being updated.".into()),
            {
                let (id, value) = (id.clone(), value.clone());
                move |page: &mut Self, next, _window, cx| {
                    if page.client.read(cx).busy || next == value.as_str() || next == SEVERAL {
                        return;
                    }
                    let request = if next == NEW_WORK {
                        let name = ghostex_i18n::tr("Work");
                        json!({ "operation": "setWorkspace", "id": id, "newWorkspace": name })
                    } else {
                        json!({ "operation": "setWorkspace", "id": id, "workspaceId": next })
                    };
                    page.account_request(request, None, cx);
                }
            },
            window,
            cx,
        );
        let mut rows = vec![setting_row(
            p,
            SharedString::from(format!("account-editor-{id}-workspace-row")),
            row,
            None,
            select,
            cx,
        )];
        // Known only from an answer: a switch that came first would move the rows below it.
        if !unread && can_keep_apart && (outside || account.keep_apart()) {
            rows.push(self.apart_row(p, account, busy, cx));
            rows.extend(self.apart_question(p, account, busy, cx));
        }
        rows
    }

    fn apart_row(
        &self,
        p: &SettingsPalette,
        account: &Account,
        busy: Off,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = account.id();
        let about = if account.keep_apart() {
            "Its chats, and what the agent remembers about your projects, stay on this account on this computer. Its earlier chats also stay where your other accounts find them."
        } else {
            "Turn this on so that its chats, and what the agent remembers about your projects, are only on this account. Its chats then can't move to another account."
        };
        setting_row(
            p,
            SharedString::from(format!("account-editor-{id}-apart")),
            RowSpec::new("Keep its chats apart")
                .description(about)
                .dependent(),
            None,
            switch_control(
                p,
                SharedString::from(format!("account-editor-{id}-apart-switch")),
                "Keep its chats apart",
                account.keep_apart(),
                busy,
                Some("Accounts are being updated.".into()),
                move |page: &mut Self, next, _window, cx| page.set_keep_apart(&id, next, false, cx),
                cx,
            ),
            cx,
        )
    }

    fn set_keep_apart(&mut self, id: &str, apart: bool, sleep: bool, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let answered = id.to_string();
        self.update_editor(id, cx, |draft| draft.apart_waits = None);
        self.account_request(
            json!({ "operation": "setKeepApart", "id": id, "keepApart": apart, "sleepChats": sleep }),
            Some(Box::new(move |ok, cx| {
                if !ok {
                    return;
                }
                let _ = this.update(cx, |page, cx| {
                    let answer = {
                        let data = page.client.read(cx).data.as_ref();
                        data.map(|data| data.raw["apart"].clone()).unwrap_or_default()
                    };
                    if answer["id"] != answered.as_str() {
                        return;
                    }
                    let waits = answer["waitsForChats"].as_u64();
                    page.update_editor(&answered, cx, |draft| {
                        draft.apart_waits = waits.map(|count| (apart, count));
                    });
                    if answer["different"].as_u64().is_some_and(|count| count > 0) {
                        page.flow_toast(
                            "Some notes were different",
                            &ghostex_i18n::tr_args(
                                "Your other accounts' notes about a project stay. This account's own are kept in {folder}.",
                                &[("folder", answer["copy"].as_str().unwrap_or_default())],
                            ),
                            cx,
                        );
                    }
                });
            })),
            cx,
        );
    }

    /// Chats run on the account: they have to sleep while its history changes place.
    fn apart_question(
        &self,
        p: &SettingsPalette,
        account: &Account,
        busy: Off,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = account.id();
        let (apart, count) = self.editors.get(&id)?.apart_waits?;
        let cancel_id = id.clone();
        let cancel = settings_sized_button(
            p,
            SharedString::from(format!("account-editor-{id}-apart-cancel")),
            "Cancel",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            busy,
            None,
            move |page: &mut Self, _window, cx| {
                page.update_editor(&cancel_id, cx, |draft| draft.apart_waits = None)
            },
            cx,
        );
        let go_id = id.clone();
        let go = settings_sized_button(
            p,
            SharedString::from(format!("account-editor-{id}-apart-go")),
            "Sleep and continue",
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Sm,
            busy,
            None,
            move |page: &mut Self, _window, cx| page.set_keep_apart(&go_id, apart, true, cx),
            cx,
        );
        let title = match count {
            1 => ghostex_i18n::tr("1 chat is open on this account").to_string(),
            _ => ghostex_i18n::tr_args(
                "{count} chats are open on this account",
                &[("count", &count.to_string())],
            ),
        };
        Some(
            settings_list_item(
                p,
                Some(ListItemStatus::Warning),
                None,
                title,
                Some(
                    div()
                        .whitespace_normal()
                        .child(ghostex_i18n::tr("They have to sleep first, and one that is working stops. Open a chat to go on with it."))
                        .into_any_element(),
                ),
                Some(
                    h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(cancel)
                        .child(go)
                        .into_any_element(),
                ),
            )
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(workspaces: &[Value], held: &[&str]) -> (Vec<String>, String) {
        let held: Vec<String> = held.iter().map(|id| id.to_string()).collect();
        let (options, value) = choices(workspaces, &held);
        (options.into_iter().map(|o| o.label).collect(), value)
    }

    #[test]
    fn personal_and_work_are_always_offered_once() {
        let personal = json!({"id": "personal", "name": "Personal", "kind": "personal"});
        let job = json!({"id": "ws-1", "name": "Acme", "kind": "work"});
        let only = [personal.clone()];
        assert_eq!(
            labels(&only, &[]),
            (vec!["Personal".into(), "Work".into()], "personal".into())
        );
        let both = [personal, job];
        assert_eq!(
            labels(&both, &["ws-1"]),
            (vec!["Personal".into(), "Acme".into()], "ws-1".into())
        );
        let (names, value) = labels(&both, &["personal", "ws-1"]);
        assert_eq!(
            (names[0].as_str(), value.as_str()),
            ("Personal, Acme", SEVERAL)
        );
    }
}
