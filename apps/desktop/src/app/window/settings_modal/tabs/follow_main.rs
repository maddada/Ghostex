//! The "Use <main>'s settings" row under the computer picker of Settings > Coordinators, Agents,
//! Accounts and Background model: the page's Settings > Sync "What follows <main>" switch, shown
//! while this computer follows a main computer (gx-core settings_sync/primary.rs).
//!
//! CDXC:SettingsSync 2026-12-18 DECISION:
//! User (issue #1814, Live page Q1935 "follow=page"): a page with a Sync category gets a row under the picker, "Use <main>'s settings", which is that category's existing Sync switch (Coordinators: Coordinator, Agents: Agents, Accounts: Accounts, Background model: Agent defaults). Permissions never gets one. It shows only while this computer's own settings are on the page and a main computer other than this one is set.
//!
//! CDXC:SettingsSync 2026-12-29 FIX:
//! Turning the row on saved the switch at once and replaced those settings on every computer whose own differed, while the same switch on Settings > Sync shows first what changes (2026-12-28 DECISION in tabs/sync/turn_on.rs). It asks the same question now, here for every page that has the row.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/sync.rs, apps/desktop/src/app/window/settings_modal/fields/primary_line.rs, apps/mobile/app/src/screens/settings/FollowMainRow.tsx.
use super::super::fields::primary_line::{
    followed_primary_name, main_computer, no_main_with_others, remember_followed_settings,
};
use super::super::fields::{
    ButtonVariant, RowSpec, SettingsPage, setting_row, settings_button, settings_section,
    toggle_field_with,
};
use super::super::model::SettingsTabId;
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::sync::turn_on::{Ask, AsksFirst, TurnOnState};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, WeakEntity, Window, div,
};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

const SAVE_TIMEOUT: Duration = Duration::from_secs(10);
/// The same words as gxserver's (server/src/settings_sync/not_seen.rs).
const NOT_SEEN: &str = "Settings on your computers would change. Settings > Sync shows what changes before anything does.";

/// The question a pressed "Use <main>'s settings" row asks, drawn over the window by its row. The
/// store keeps it, so it stays while the page draws itself again.
pub(crate) struct FollowQuestion {
    store: WeakEntity<SettingsStore>,
    key: &'static str,
    turn_on: TurnOnState,
    /// What would change is being read; the row shows on until the question comes.
    reading: bool,
    /// The switch is being saved as on; the row shows on already.
    saving: bool,
}

impl FollowQuestion {
    /// Turns Sync switch `key` on: at once when nothing changes anywhere, else after a yes.
    fn ask(store: &Entity<SettingsStore>, key: &'static str, cx: &mut App) {
        let question = cx.new(|cx| Self {
            store: store.downgrade(),
            key,
            turn_on: TurnOnState::new(cx.focus_handle()),
            reading: false,
            saving: false,
        });
        store.update(cx, |store, cx| {
            store.follow_question = Some(question.clone());
            cx.notify();
        });
        question.update(cx, |question, cx| {
            question.ask_first(Ask::Switches(vec![key]), cx)
        });
    }
}

impl AsksFirst for FollowQuestion {
    fn store(&self) -> Option<Entity<SettingsStore>> {
        self.store.upgrade()
    }

    fn question(&mut self) -> &mut TurnOnState {
        &mut self.turn_on
    }

    fn reading(&mut self, reading: bool) {
        self.reading = reading;
    }

    fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(store) = self.store() {
            say_not_saved(&store, &error, cx);
        }
    }

    fn save(&mut self, path: &'static str, params: Value, cx: &mut Context<Self>) {
        let Some(store) = self.store() else {
            return;
        };
        // Kept until the answer: Settings can be closed by then.
        let kept = store.clone();
        self.saving = true;
        cx.notify();
        let question = cx.weak_entity();
        store_gxserver_rpc(
            &store,
            path,
            params,
            SAVE_TIMEOUT,
            move |result, cx| {
                let store = kept;
                let failed = not_saved(&result);
                let asks_again = question.update(cx, |question, cx| {
                    question.saving = false;
                    cx.notify();
                    let answer = result.as_ref().ok();
                    answer.is_some_and(|answer| question.look_again(answer, cx))
                });
                if asks_again.unwrap_or(false) {
                    return;
                }
                if let Some(why) = failed {
                    say_not_saved(&store, &why, cx);
                } else if let Ok(status) = result {
                    remember_followed_settings(&status, cx);
                    store.update(cx, |_, cx| cx.notify());
                }
            },
            cx,
        );
    }
}

impl Render for FollowQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.store().map(|store| store.read(cx).palette());
        div().children(p.and_then(|p| self.render_turn_on_dialog(&p, window, cx)))
    }
}

/// Why a call that turns something on or picks a main computer changed nothing.
pub(super) fn not_saved(result: &Result<Value, String>) -> Option<String> {
    match result {
        Ok(answer) if answer.get("lookAgain").is_some() => Some(NOT_SEEN.to_string()),
        Ok(_) => None,
        Err(error) => Some(error.clone()),
    }
}

pub(super) fn say_not_saved(store: &Entity<SettingsStore>, why: &str, cx: &mut App) {
    store.update(cx, |store, cx| {
        store.toast(
            "error",
            ghostex_i18n::tr("Couldn't save the setting"),
            why,
            cx,
        )
    });
}

/// A press on the row of Sync switch `key`. An off while the switch is being saved as on would be
/// lost: the file still says off, so nothing would change in it, and then the save turns the switch
/// on. So the row stays as it is until the save has its answer.
fn press_row(store: &Entity<SettingsStore>, key: &'static str, on: bool, cx: &mut App) {
    if on {
        return FollowQuestion::ask(store, key, cx);
    }
    store.update(cx, |store, cx| {
        let saving = store.follow_question.as_ref().is_some_and(|question| {
            let question = question.read(cx);
            question.key == key && question.saving
        });
        if saving {
            return;
        }
        // Pressed again before the question came: it doesn't come any more.
        store.follow_question = None;
        store.update_setting(key, json!(false), cx);
    });
}

/// The row for Sync switch `key` (`syncCoordinator` and the like), or `None` while this computer
/// follows no main computer. `what` names what follows ("Thread models and usage rules").
pub(crate) fn follow_main_row<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    key: &'static str,
    what: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let name = followed_primary_name(cx)?;
    let store = page.settings_store().read(cx);
    let question = store
        .follow_question
        .clone()
        .filter(|question| question.read(cx).key == key);
    let waiting = question.as_ref().is_some_and(|question| {
        let question = question.read(cx);
        question.reading || question.saving
    });
    let on = waiting || store.values().bool(key);
    let row = toggle_field_with(
        p,
        key,
        RowSpec::new(ghostex_i18n::tr_args("Use {name}'s settings", &[("name", &name)])).description(ghostex_i18n::tr_args("{what}: this computer follows {name}, the main computer in Settings > Sync. Off, it keeps its own.", &[("what", ghostex_i18n::tr(what)), ("name", &name)])),
        on,
        // Every one of these switches is off by default, so a reset is a press to off.
        Some(Rc::new(move |page: &mut V, _window, cx| {
            press_row(&page.settings_store().clone(), key, false, cx)
        })),
        move |page: &mut V, next, _window, cx| {
            press_row(&page.settings_store().clone(), key, next, cx)
        },
        cx,
    );
    Some(
        div()
            .w_full()
            .child(row)
            .children(question)
            .into_any_element(),
    )
}

/// [`follow_main_row`] in a card of its own, for a page whose computer picker isn't showing.
pub(crate) fn follow_main_section<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    key: &'static str,
    what: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let Some(row) = follow_main_row(page, p, key, what, cx) else {
        return pick_main_section(page, p, what, cx);
    };
    settings_section(p, "Main computer", None, None, vec![row])
        .map(|section| section.into_any_element())
}

/// With no main computer picked while this computer syncs with others: a line saying to pick
/// one, with a button to Settings > Sync (CDXC:SettingsSync 2026-12-19 in fields/primary_line.rs).
fn pick_main_section<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    what: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    if !no_main_with_others(cx) {
        return None;
    }
    let store = page.settings_store().clone();
    let open = settings_button(
        p,
        "follow-main-pick",
        "Open Sync",
        None,
        ButtonVariant::Outline,
        false,
        None,
        move |_page: &mut V, _window, cx| {
            store.update(cx, |store, cx| {
                store.set_active_tab(SettingsTabId::Sync, cx)
            })
        },
        cx,
    );
    let row = setting_row(
        p,
        "followMainPick",
        RowSpec::new("No main computer").hint(ghostex_i18n::tr(
            "Pick one in Settings > Sync to set this once for all your computers.",
        )),
        None,
        open,
        cx,
    );
    settings_section(p, "Main computer", None, None, vec![row])
        .map(|section| section.into_any_element())
}

/// On the main computer, with another computer picked whose page follows this one: what the page
/// shows instead of that computer's settings, or `None` when it doesn't follow (another
/// computer's own settings show as before).
///
/// CDXC:SettingsSync 2026-12-19 DECISION:
/// User (Live page Q1964): on the main computer, a page picked to another computer that follows it shows the main computer's settings read-only instead of that computer's own. Here it says the picked computer uses this computer's settings and switches the picker back to this computer to change them, so nothing is set on the other computer apart.
pub(crate) fn picked_follows_this_section<V: SettingsPage>(
    page: &V,
    p: &SettingsPalette,
    key: &'static str,
    what: &str,
    picked_name: &str,
    cx: &mut Context<V>,
) -> Option<AnyElement> {
    let main = main_computer(cx)?;
    if !main.this_computer || !page.settings_store().read(cx).values().bool(key) {
        return None;
    }
    let store = page.settings_store().clone();
    let show = settings_button(
        p,
        "follow-main-show-here",
        "Change them here",
        None,
        ButtonVariant::Outline,
        false,
        None,
        move |_page: &mut V, _window, cx| {
            store.update(cx, |store, cx| store.set_picked_machine(None, cx))
        },
        cx,
    );
    let row = setting_row(
        p,
        "followMainPicked",
        RowSpec::new(ghostex_i18n::tr_args("{name} uses this computer's settings", &[("name", picked_name)])).hint(ghostex_i18n::tr_args("{what}: {computer} follows {name}, the main computer. Change them here and {computer} gets them.", &[("what", ghostex_i18n::tr(what)), ("computer", picked_name), ("name", &main.name)])),
        None,
        show,
        cx,
    );
    settings_section(p, "Main computer", None, None, vec![row])
        .map(|section| section.into_any_element())
}

/// A page's own save (one that doesn't go through the settings file) of settings that follow the
/// main computer, while it is offline: refused like a Settings row's (the page's banner says why)
/// (CDXC:SettingsSync 2026-12-19 in fields/primary_line.rs).
pub(crate) fn refuses_while_main_offline(
    store: &gpui::Entity<super::super::store::SettingsStore>,
    rows: &[&str],
    cx: &mut gpui::App,
) -> bool {
    let Some(why) = super::super::fields::primary_line::followed_while_main_offline(rows, cx)
    else {
        return false;
    };
    store.update(cx, |store, cx| {
        store.toast("info", "Main computer offline", &why, cx)
    });
    true
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::super::model::SettingsTabId;
    use super::super::sync::tests::{Host, settings};
    use super::*;
    use gpui::TestAppContext;
    use std::cell::RefCell;

    /// The row pressed, and gxserver's answer to what that changes on "Laptop".
    fn press(
        preview: Result<Value, String>,
        cx: &mut TestAppContext,
    ) -> (Entity<SettingsStore>, Rc<RefCell<Host>>) {
        let (store, host) = settings(cx);
        cx.update(|cx| FollowQuestion::ask(&store, "syncAgents", cx));
        cx.run_until_parked();
        let (path, reply) = host.borrow_mut().asked.remove(0);
        assert_eq!(path, "/api/previewSettingsSync");
        cx.update(|cx| reply(preview, cx));
        cx.run_until_parked();
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        (store, host)
    }

    fn preview(changes: Value) -> Value {
        json!({
            "main": { "serverId": "a", "name": "Atlas", "known": true },
            "mark": "atlas",
            "categories": [{
                "settingKey": "syncAgents",
                "mark": changes.to_string(),
                "label": "Agents",
                "merged": false,
                "computers": [{
                    "serverId": "b", "name": "Laptop", "known": true, "changes": changes,
                }],
            }],
        })
    }

    fn asked(host: &Rc<RefCell<Host>>) -> Vec<String> {
        host.borrow()
            .asked
            .iter()
            .map(|ask| ask.0.clone())
            .collect()
    }

    #[gpui::test]
    fn it_asks_when_settings_would_change(cx: &mut TestAppContext) {
        let changes = json!([{ "title": "Codex", "from": "off", "to": "on" }]);
        let (store, host) = press(Ok(preview(changes)), cx);
        assert_eq!(asked(&host), Vec::<String>::new());

        let question = store.read_with(cx, |store, _| store.follow_question.clone());
        let question = question.expect("the question");
        question.update(cx, |question, cx| question.do_what_was_asked(cx));
        cx.run_until_parked();
        assert_eq!(asked(&host), ["/api/turnOnSettingsSync"]);
    }

    #[gpui::test]
    fn the_row_shows_on_while_it_waits(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        cx.update(|cx| FollowQuestion::ask(&store, "syncAgents", cx));
        cx.run_until_parked();
        let question = store.read_with(cx, |store, _| store.follow_question.clone());
        let question = question.expect("the question");
        let waits = |cx: &mut TestAppContext| {
            question.read_with(cx, |question, _| (question.reading, question.saving))
        };
        assert_eq!(
            waits(cx),
            (true, false),
            "while gxserver looks what changes"
        );

        let (_, reply) = host.borrow_mut().asked.remove(0);
        let changes = json!([{ "title": "Codex", "from": "off", "to": "on" }]);
        cx.update(|cx| reply(Ok(preview(changes)), cx));
        cx.run_until_parked();
        assert_eq!(waits(cx), (false, false), "the question is there");

        question.update(cx, |question, cx| question.do_what_was_asked(cx));
        cx.run_until_parked();
        assert_eq!(waits(cx), (false, true), "while it is saved");
        let (_, reply) = host.borrow_mut().asked.remove(0);
        cx.update(|cx| reply(Err("no answer".to_string()), cx));
        cx.run_until_parked();
        assert_eq!(waits(cx), (false, false), "off again when it isn't saved");
    }

    #[gpui::test]
    fn a_press_to_off_while_it_is_saved_waits_for_the_answer(cx: &mut TestAppContext) {
        let changes = json!([{ "title": "Codex", "from": "off", "to": "on" }]);
        let (store, host) = press(Ok(preview(changes)), cx);
        let question = store.read_with(cx, |store, _| store.follow_question.clone());
        let question = question.expect("the question");
        question.update(cx, |question, cx| question.do_what_was_asked(cx));
        cx.run_until_parked();

        cx.update(|cx| press_row(&store, "syncAgents", false, cx));
        cx.run_until_parked();
        assert_eq!(host.borrow().saved, Vec::<Value>::new());
        assert!(question.read_with(cx, |question, _| question.saving));
        assert!(
            store.read_with(cx, |store, _| store.follow_question.is_some()),
            "still on"
        );

        let (path, reply) = host.borrow_mut().asked.remove(0);
        assert_eq!(path, "/api/turnOnSettingsSync");
        let sent = host.borrow().sent.last().unwrap().clone();
        assert_eq!(sent["seen"][0], json!("atlas"));
        assert!(sent["seen"][1].as_str().unwrap().contains("Codex"));
        cx.update(|cx| reply(Ok(json!({})), cx));
        cx.run_until_parked();
        cx.update(|cx| press_row(&store, "syncAgents", false, cx));
        cx.run_until_parked();
        assert_eq!(host.borrow().saved, [json!({ "syncAgents": false })]);
    }

    #[gpui::test]
    fn a_press_to_off_before_the_question_takes_it_back(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        cx.update(|cx| press_row(&store, "syncAgents", true, cx));
        cx.run_until_parked();
        cx.update(|cx| press_row(&store, "syncAgents", false, cx));
        cx.run_until_parked();
        let (_, reply) = host.borrow_mut().asked.remove(0);
        cx.update(|cx| reply(Ok(preview(json!([]))), cx));
        cx.run_until_parked();
        assert_eq!(asked(&host), Vec::<String>::new());
        assert!(store.read_with(cx, |store, _| store.follow_question.is_none()));
    }

    #[gpui::test]
    fn leaving_the_page_takes_the_question_away(cx: &mut TestAppContext) {
        let changes = json!([{ "title": "Codex", "from": "off", "to": "on" }]);
        let (store, host) = press(Ok(preview(changes)), cx);
        store.update(cx, |store, cx| {
            store.set_active_tab(SettingsTabId::Agents, cx);
            store.set_active_tab(SettingsTabId::About, cx);
        });
        assert!(store.read_with(cx, |store, _| store.follow_question.is_none()));
        assert_eq!(asked(&host), Vec::<String>::new());
    }

    #[gpui::test]
    fn it_turns_on_at_once_when_nothing_would_change(cx: &mut TestAppContext) {
        let (_store, host) = press(Ok(preview(json!([]))), cx);
        assert_eq!(asked(&host), ["/api/turnOnSettingsSync"]);
        let sent = host.borrow().sent.last().unwrap().clone();
        assert_eq!(sent["seen"], json!(["atlas", "[]"]));
    }

    #[gpui::test]
    fn it_asks_again_when_something_changed_meanwhile(cx: &mut TestAppContext) {
        let change = |title: &str| json!({ "title": title, "from": "off", "to": "on" });
        let (store, host) = press(Ok(preview(json!([change("Codex")]))), cx);
        let question = store.read_with(cx, |store, _| store.follow_question.clone());
        let question = question.expect("the question");
        let say_yes = |cx: &mut TestAppContext| {
            question.update(cx, |question, cx| question.do_what_was_asked(cx));
            cx.run_until_parked();
        };
        say_yes(cx);
        let (_, reply) = host.borrow_mut().asked.remove(0);
        let now = preview(json!([change("Codex"), change("Gemini")]));
        cx.update(|cx| reply(Ok(json!({ "lookAgain": now })), cx));
        cx.run_until_parked();
        assert!(!question.read_with(cx, |question, _| question.saving));
        assert_eq!(asked(&host), Vec::<String>::new());

        say_yes(cx);
        assert_eq!(asked(&host), ["/api/turnOnSettingsSync"]);
        let sent = host.borrow().sent.last().unwrap().clone();
        assert_eq!(sent["switches"], json!(["syncAgents"]));
        assert!(sent["seen"][1].as_str().unwrap().contains("Gemini"));
    }

    #[gpui::test]
    fn it_stays_off_when_the_changes_cant_be_read(cx: &mut TestAppContext) {
        let (_store, host) = press(Err("no answer".to_string()), cx);
        assert_eq!(asked(&host), Vec::<String>::new());
        assert_eq!(host.borrow().told, ["no answer"]);
    }
}
