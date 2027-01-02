//! The Grok Bot page's logins in Settings › Accounts: one row each with Open and Manage, and a
//! login's own page (its name, Remove). `grokWebLogins` holds them; the page itself and the bar
//! that switches between them are app/claude_web/grok.rs.
//!
//! CDXC:Settings 2026-12-30 DECISION:
//! User picked on the page of drawings (Q3687): "The Grok accounts your chats use" and "The logins of the Grok Bot page", both in Settings > Accounts. This is the second: the rows moved here from Settings > Grok Bot Embed, which keeps the start page. Names only, because grok.com's page is not read: no email, usage or signed-in state. Shown while the Grok Bot page can open (its extension on, the built-in browser installed) and the page shows this computer, whose app keeps the browser profiles. An empty setting is one login named Grok (id `default`); editing it saves it. The last login stays. Removing one drops it from the list; the Grok page clears its browser profile the next time it opens, as this window can't reach the browser engine.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    FieldStates, RowSpec, SettingsPage as _, SizedButtonSize, SizedButtonVariant, explained,
    setting_row, settings_list_item, settings_section, settings_sized_button, settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::rows::{actions, identity, mark_box, row_frame};
use super::widgets::account_logo;
use super::{AccountsTab, Pane};
use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

const EXTENSION: &str = "grokWeb";
const KEY: &str = "grokWebLogins";
const DEFAULT_ID: &str = "default";
const DEFAULT_NAME: &str = "Grok";
const NAME_WIDTH: f32 = 260.0;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Login {
    id: String,
    name: String,
}

/// The logins as the Grok page reads them: unique ids, and the one default login when the setting
/// lists none.
fn read_logins(value: &Value) -> Vec<Login> {
    let mut logins: Vec<Login> = Vec::new();
    for entry in value.as_array().into_iter().flatten() {
        let id = entry["id"].as_str().unwrap_or("").trim();
        if id.is_empty() || logins.iter().any(|login| login.id == id) {
            continue;
        }
        logins.push(Login {
            id: id.to_string(),
            name: entry["name"].as_str().unwrap_or("").to_string(),
        });
    }
    if logins.is_empty() {
        logins.push(Login {
            id: DEFAULT_ID.into(),
            name: DEFAULT_NAME.into(),
        });
    }
    logins
}

fn setting_value(logins: &[Login]) -> Value {
    logins
        .iter()
        .map(|login| json!({ "id": login.id, "name": login.name }))
        .collect()
}

fn numbered_name(number: usize) -> String {
    match number {
        0 | 1 => DEFAULT_NAME.to_string(),
        number => format!("{DEFAULT_NAME} {number}"),
    }
}

/// `logins` with one more, named after the first `Grok N` no login uses.
fn with_another(mut logins: Vec<Login>, id: String) -> Vec<Login> {
    let name = (logins.len() + 1..)
        .map(numbered_name)
        .find(|name| logins.iter().all(|login| login.name.trim() != name))
        .unwrap_or_default();
    logins.push(Login { id, name });
    logins
}

/// `logins` without `id`, or as they are when it is the last one.
fn without(logins: Vec<Login>, id: &str) -> Vec<Login> {
    if logins.iter().all(|login| login.id == id) {
        return logins;
    }
    logins.into_iter().filter(|login| login.id != id).collect()
}

/// A login's name as the rows draw it, from its place in the list. In Broadcast mode "Login 2",
/// as the bar above the Grok page says.
fn shown_name(login: &Login, index: usize) -> String {
    if crate::app::screenshot_mode::screenshot_mode_on() {
        return ghostex_i18n::tr_args("Login {count}", &[("count", &(index + 1).to_string())]);
    }
    match login.name.trim() {
        "" => numbered_name(index + 1),
        name => name.to_string(),
    }
}

impl AccountsTab {
    /// Whether the group stands on the page now.
    fn grok_logins_shown(&self, cx: &App) -> bool {
        !cfg!(ghostex_web)
            && self.client.read(cx).machine().is_none()
            && self.store.read(cx).built_in_extension_on(EXTENSION)
            && !super::super::general::web_runtime::built_in_browser_removed()
    }

    fn grok_logins(&self, cx: &App) -> Vec<Login> {
        read_logins(&self.store.read(cx).value(KEY))
    }

    pub(super) fn grok_login_exists(&self, id: &str, cx: &App) -> bool {
        self.grok_logins_shown(cx) && self.grok_logins(cx).iter().any(|login| login.id == id)
    }

    fn save_grok_logins(&self, logins: &[Login], cx: &mut Context<Self>) {
        let value = setting_value(logins);
        self.store.update(cx, |store, cx| {
            if store.value(KEY) != value {
                store.update_setting(KEY, value, cx);
            }
        });
    }

    /// The Grok Bot page's logins, under the agents' accounts.
    pub(super) fn render_grok_logins(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.grok_logins_shown(cx) {
            return None;
        }
        let logins = self.grok_logins(cx);
        let rows: Vec<AnyElement> = logins
            .iter()
            .enumerate()
            .map(|(index, login)| {
                let open = self.open_grok_login_button(p, &login.id, cx);
                let pane = Pane::GrokLogin(login.id.clone());
                let manage = settings_sized_button(
                    p,
                    SharedString::from(format!("grok-login-{}-manage", login.id)),
                    "Manage",
                    None,
                    Some("modals/settings/chevron-right.svg"),
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| page.select_pane(pane.clone(), cx),
                    cx,
                );
                row_frame(format!("grok-login-{}", login.id))
                    .child(mark_box(account_logo(p, "grok", 22.0)))
                    .child(identity(p, shown_name(login, index), None, None))
                    .child(actions(vec![open, manage]))
                    .into_any_element()
            })
            .collect();
        let add = settings_sized_button(
            p,
            "grok-login-add",
            "Add login",
            Some("modals/settings/plus.svg"),
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| {
                let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
                let logins = with_another(page.grok_logins(cx), id);
                page.save_grok_logins(&logins, cx);
            },
            cx,
        );
        let heading = h_flex()
            .w_full()
            .min_h(px(21.0))
            .px(px(2.0))
            .gap(px(8.0))
            .items_center()
            .child(account_logo(p, "grok", 18.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(16.0))
                    .line_height(px(20.8))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(tr("Grok Bot page")),
            )
            .child(add);
        Some(
            v_flex()
                .w_full()
                .gap(px(12.0))
                .child(heading)
                .children(settings_section(p, "", None, None, rows))
                .into_any_element(),
        )
    }

    /// Open: the Grok Bot page on this login, with Settings out of the way.
    fn open_grok_login_button(
        &self,
        p: &SettingsPalette,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let login = id.to_string();
        settings_sized_button(
            p,
            SharedString::from(format!("grok-login-{id}-open")),
            "Open",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, window, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "openGrokWebLogin", "loginId": login }),
                    cx,
                );
                page.return_to_work(window, cx);
            },
            cx,
        )
    }

    /// A login's own page.
    pub(super) fn render_grok_login_pane(
        &mut self,
        p: &SettingsPalette,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let logins = self.grok_logins(cx);
        let Some((index, login)) = logins.iter().enumerate().find(|(_, login)| login.id == id)
        else {
            return div().into_any_element();
        };
        let name = shown_name(login, index);
        let header = settings_list_item(
            p,
            None,
            Some(account_logo(p, "grok", 18.0)),
            name.clone(),
            Some(div().child(tr("Grok Bot page")).into_any_element()),
            Some(self.open_grok_login_button(p, id, cx)),
        );
        let mut rows = vec![header];
        // The name can be the user's own, so its box is away in Broadcast mode.
        if !crate::app::screenshot_mode::screenshot_mode_on() {
            let input = FieldStates::text_state(
                self,
                &SharedString::from(format!("{KEY}-name-{id}")),
                &login.name,
                Some("Login name"),
                {
                    let id = id.to_string();
                    move |page: &mut Self, text, _window, cx| {
                        let mut logins = page.grok_logins(cx);
                        if let Some(login) = logins.iter_mut().find(|login| login.id == id) {
                            login.name = text;
                            page.save_grok_logins(&logins, cx);
                        }
                    }
                },
                window,
                cx,
            );
            let input = settings_text_input(p, &input, Some(NAME_WIDTH), false, window, cx);
            rows.push(setting_row(
                p,
                SharedString::from(format!("grok-login-{id}-name")),
                RowSpec::new("Name"),
                None,
                input,
                cx,
            ));
        }
        let only_one = logins.len() == 1;
        let (title, detail, controls) = if self.grok_login_remove && !only_one {
            (
                tr_args("Remove {name}?", &[("name", &name)]).into_any_element(),
                Some(
                    "Its sign-in on this computer is cleared when the Grok Bot page opens next. You can add a login again at any time.",
                ),
                actions(vec![
                    self.confirm_grok_remove_button(p, id, cx),
                    self.ask_grok_remove_button(p, "Cancel", false, false, cx),
                ])
                .into_any_element(),
            )
        } else {
            (
                explained(
                    p,
                    format!("grok-login-{id}-remove"),
                    "Remove from Ghostex",
                    "Its sign-in on this computer is cleared when the Grok Bot page opens next.",
                ),
                None,
                self.ask_grok_remove_button(p, "Remove…", true, only_one, cx),
            )
        };
        rows.push(settings_list_item(
            p,
            None,
            None,
            title,
            detail.map(|detail| div().child(tr(detail)).into_any_element()),
            Some(controls),
        ));
        settings_section(p, "", None, None, rows)
            .map(|section| section.into_any_element())
            .unwrap_or_else(|| div().into_any_element())
    }

    /// Remove… (`ask`) or its Cancel.
    fn ask_grok_remove_button(
        &self,
        p: &SettingsPalette,
        label: &'static str,
        ask: bool,
        only_one: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_sized_button(
            p,
            if ask {
                "grok-login-ask-remove"
            } else {
                "grok-login-remove-cancel"
            },
            label,
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            only_one,
            Some("The last login cannot be removed.".into()),
            move |page: &mut Self, _window, cx| {
                page.grok_login_remove = ask;
                cx.notify();
            },
            cx,
        )
    }

    fn confirm_grok_remove_button(
        &self,
        p: &SettingsPalette,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = id.to_string();
        settings_sized_button(
            p,
            "grok-login-remove-confirm",
            "Remove",
            None,
            None,
            SizedButtonVariant::Destructive,
            SizedButtonSize::Sm,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                let logins = without(page.grok_logins(cx), &id);
                page.save_grok_logins(&logins, cx);
                page.leave_focused(cx);
            },
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(id: &str, name: &str) -> Login {
        Login {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn an_empty_setting_is_the_one_default_login() {
        let one = vec![login("default", "Grok")];
        assert_eq!(read_logins(&Value::Null), one);
        assert_eq!(read_logins(&json!([{ "id": " " }, { "name": "x" }])), one);
    }

    #[test]
    fn logins_survive_a_save_and_a_read_with_unique_ids() {
        let logins = read_logins(&json!([
            { "id": "a", "name": "Work" }, { "id": "a", "name": "Twice" }, { "id": "b" }
        ]));
        assert_eq!(logins, vec![login("a", "Work"), login("b", "")]);
        assert_eq!(read_logins(&setting_value(&logins)), logins);
    }

    #[test]
    fn another_login_takes_the_first_free_number() {
        let logins = with_another(vec![login("a", "Grok"), login("b", "Grok 3")], "c".into());
        assert_eq!(logins[2], login("c", "Grok 4"));
        assert_eq!(
            with_another(vec![login("a", "Grok")], "b".into())[1].name,
            "Grok 2"
        );
    }

    #[test]
    fn the_last_login_stays() {
        let two = vec![login("a", "Grok"), login("b", "Grok 2")];
        let one = without(two, "a");
        assert_eq!(one, vec![login("b", "Grok 2")]);
        assert_eq!(without(one.clone(), "b"), one);
    }
}
