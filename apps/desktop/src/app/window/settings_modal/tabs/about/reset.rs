//! About > Reset all settings while other computers share settings with this one (Settings > Sync):
//! its question names what happens on them, and nothing is reset before gxserver has turned every
//! Sync switch off, so the defaults stay on this computer.
//! SEE-ALSO: server/src/settings_sync/follow_main.rs (`stop_sharing`, and why it comes first).

use super::super::super::fields::short_id;
use super::super::super::store::{SettingsStore, store_gxserver_rpc};
use super::{AboutTab, reset_all};
use crate::app::screenshot_mode::masked_string;
use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, App, Context, Entity, IntoElement as _, ParentElement as _, Styled as _, px,
};
use gpui_component::v_flex;
use serde_json::{Value, json};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);

/// The Reset all settings? confirmation.
pub(super) struct ResetQuestion {
    /// The other computers that share settings with this one, also those that are off now.
    others: Vec<String>,
    has_main: bool,
    /// Not drawn yet: it opens after an answer, with the keys still on the page behind it.
    opening: bool,
}

impl ResetQuestion {
    /// `status`: what `/api/readSettingsSync` answered.
    pub(super) fn new(status: &Value) -> Self {
        let is = |computer: &Value, key: &str| computer[key] == json!(true);
        let others = status["computers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|computer| {
                !["thisComputer", "phone", "removed"]
                    .iter()
                    .any(|key| is(computer, key))
            })
            .map(|computer| short_id(computer["name"].as_str().unwrap_or_default()))
            .collect();
        Self {
            others,
            has_main: status["primary"].is_object(),
            opening: true,
        }
    }

    /// Whether this is its first frame.
    pub(super) fn opening(&mut self) -> bool {
        std::mem::take(&mut self.opening)
    }

    /// What happens on the other computers, while there are any.
    fn on_the_others(&self) -> Option<String> {
        if self.others.is_empty() {
            return None;
        }
        let computers = self.others.join(", ");
        let args = [("computers", computers.as_str())];
        Some(if self.has_main {
            tr_args("The settings on {computers} stay as they are, and Sync is turned off on all your computers. A few things always sync and go back to their defaults there too, such as Broadcast mode and how messages are sent.", &args).to_string()
        } else {
            tr_args("The settings on {computers} stay as they are, and Sync is turned off on this computer. A few things always sync and go back to their defaults there too, such as Broadcast mode and how messages are sent.", &args).to_string()
        })
    }

    pub(super) fn description(&self) -> AnyElement {
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(tr("Every setting and the app icon go back to their defaults. Your saved remote machines, your analytics choice, what Ghostex may read (your agents' sign-ins and chats from outside Ghostex), your answer about Unsend and Ghostex Flow are kept. This can't be undone.").to_string())
            .children(self.on_the_others().map(masked_string))
            .into_any_element()
    }
}

impl AboutTab {
    /// Opens the question once it is known which computers share settings with this one.
    pub(super) fn ask_reset(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        call(
            &self.store.clone(),
            "/api/readSettingsSync",
            move |status, _, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.reset_question = Some(ResetQuestion::new(&status));
                    cx.notify();
                });
            },
            cx,
        );
    }
}

/// Resets this computer's settings once no Sync switch would send them on.
pub(super) fn reset(store: &Entity<SettingsStore>, cx: &mut App) {
    call(
        store,
        "/api/stopSettingsSync",
        |answer, store, cx| reset_all(store, answer["stopped"] != json!(false), cx),
        cx,
    );
}

/// Asks gxserver; without an answer nothing is reset, and a notice says why.
fn call(
    store: &Entity<SettingsStore>,
    path: &str,
    then: impl FnOnce(Value, &Entity<SettingsStore>, &mut App) + 'static,
    cx: &mut App,
) {
    if !store.read(cx).request().gxserver_rpc_available {
        say_not_reset(
            store,
            tr("Ghostex's background service is not reachable."),
            cx,
        );
        return;
    }
    let asked = store.clone();
    store_gxserver_rpc(
        store,
        path,
        json!({}),
        TIMEOUT,
        move |result, cx| match result {
            Ok(answer) => then(answer, &asked, cx),
            Err(error) => say_not_reset(&asked, &error, cx),
        },
        cx,
    );
}

fn say_not_reset(store: &Entity<SettingsStore>, why: &str, cx: &mut App) {
    store.update(cx, |store, cx| {
        store.toast("error", tr("Couldn't reset the settings"), why, cx)
    });
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod page_tests {
    use super::super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn answer(
        host: &Rc<RefCell<Host>>,
        path: &str,
        result: Result<Value, String>,
        cx: &mut TestAppContext,
    ) {
        let (asked, reply) = host.borrow_mut().asked.remove(0);
        assert_eq!(asked, path);
        cx.update(|cx| reply(result, cx));
        cx.run_until_parked();
    }

    fn saved_switches(host: &Rc<RefCell<Host>>) -> Vec<bool> {
        let saved = host.borrow().saved.clone();
        assert_eq!(saved.len(), 1, "one save");
        ghostex_gx_core::settings_sync::SYNC_CATEGORIES
            .iter()
            .map(|category| saved[0][category.setting_key] == json!(true))
            .collect()
    }

    #[gpui::test]
    fn nothing_is_reset_before_every_sync_switch_is_off(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        cx.update(|cx| reset(&store, cx));
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        answer(
            &host,
            "/api/stopSettingsSync",
            Ok(json!({ "stopped": true })),
            cx,
        );
        assert!(saved_switches(&host).iter().all(|on| !on));
    }

    #[gpui::test]
    fn a_computer_alone_keeps_the_default_switches(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        cx.update(|cx| reset(&store, cx));
        answer(
            &host,
            "/api/stopSettingsSync",
            Ok(json!({ "stopped": false })),
            cx,
        );
        assert!(saved_switches(&host).iter().any(|on| *on));
    }

    #[gpui::test]
    fn what_the_question_says_is_kept_stays(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        let kept = [
            ("analyticsEnabled", json!(false)),
            ("readChatsOutsideGhostex", json!(false)),
            ("agentSignIns", json!({ "claude": false })),
            ("chatUnsendAsked", json!(true)),
        ];
        store.update(cx, |store, cx| {
            for (key, value) in &kept {
                store.update_setting(key, value.clone(), cx);
            }
        });
        host.borrow_mut().saved.clear();
        cx.update(|cx| reset(&store, cx));
        answer(
            &host,
            "/api/stopSettingsSync",
            Ok(json!({ "stopped": false })),
            cx,
        );
        for (key, value) in &kept {
            assert_eq!(&host.borrow().saved[0][*key], value, "{key}");
        }
    }

    #[gpui::test]
    fn without_an_answer_nothing_is_reset(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        cx.update(|cx| reset(&store, cx));
        answer(
            &host,
            "/api/stopSettingsSync",
            Err("no answer".to_string()),
            cx,
        );
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        assert_eq!(host.borrow().told, ["no answer"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_the_computers_that_share_settings() {
        let status = |primary: Value| {
            json!({
                "primary": primary,
                "computers": [
                    { "name": "Studio", "thisComputer": true },
                    { "name": "Laptop", "connected": true },
                    { "name": "Desk", "connected": false },
                    { "name": "Old one", "removed": true },
                    { "name": "Phone", "phone": true },
                ],
            })
        };
        let words = |status: &Value| ResetQuestion::new(status).on_the_others();
        let main = words(&status(json!({ "serverId": "a", "name": "Desk" }))).expect("words");
        assert!(main.contains("Laptop, Desk stay"), "{main}");
        assert!(main.contains("on all your computers"), "{main}");
        let shared = words(&status(Value::Null)).expect("words");
        assert!(shared.contains("on this computer"), "{shared}");
        assert_eq!(
            words(&json!({ "computers": [{ "thisComputer": true }] })),
            None
        );
    }
}
