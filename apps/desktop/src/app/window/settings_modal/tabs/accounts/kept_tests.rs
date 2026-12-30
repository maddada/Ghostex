//! What an earlier visit read is only drawn: a click, a form and a sign-in asked for elsewhere wait
//! until this visit has read it (`fields/steady.rs` `keep_answer`).

use super::super::super::fields::{forget_answers, keep_answer};
use super::super::sync::tests::{Host, settings};
use super::client::{LIST, PAGE};
use super::*;
use gpui::TestAppContext;
use std::cell::RefCell;
use std::rc::Rc;

type Answers = Rc<RefCell<Host>>;

fn accounts(status: &str) -> Value {
    json!({ "accounts": [{
        "id": "a", "provider": "claude", "selector": "1", "name": "Work", "indicator": "w",
        "color": "blue", "eligible": true, "registered": true, "status": status,
    }] })
}

/// The page on an account, opened again after a visit that read `kept`.
fn open(kept: &str, cx: &mut TestAppContext) -> (Entity<AccountsTab>, Answers) {
    let (store, host) = settings(cx);
    keep_answer(PAGE, None, LIST, accounts(kept));
    (open_on(store, cx), host)
}

fn open_on(store: Entity<SettingsStore>, cx: &mut TestAppContext) -> Entity<AccountsTab> {
    let window = cx.add_empty_window();
    let page = window.update(|window, cx| cx.new(|cx| AccountsTab::new(store, window, cx)));
    page.update(cx, |page, cx| {
        page.pane = Some(Pane::Account("a".into()));
        page.client
            .update(cx, |client, cx| client.set_active(true, cx));
    });
    cx.run_until_parked();
    page
}

fn answer(host: &Answers, result: Result<Value, String>, cx: &mut TestAppContext) {
    let (path, reply) = host.borrow_mut().asked.remove(0);
    assert_eq!(path, "/api/agentAccounts");
    cx.update(|cx| reply(result, cx));
    cx.run_until_parked();
}

/// Draws as far as the Reconnect asked for outside the page, and says whether its sign-in started.
fn reconnects(page: &Entity<AccountsTab>, cx: &mut TestAppContext) -> bool {
    page.update(cx, |page, cx| {
        page.start_pending_reconnect(cx);
        page.flows.contains_key("reconnect:a")
    })
}

#[gpui::test]
fn a_reconnect_waits_for_this_visits_accounts(cx: &mut TestAppContext) {
    let (page, host) = open("ready", cx);
    page.update(cx, |page, _| page.pending_reconnect = Some("a".into()));
    assert!(!reconnects(&page, cx));
    // Neither of the two reads the page opens with worked.
    answer(&host, Err("no answer".into()), cx);
    answer(&host, Err("no answer".into()), cx);
    assert!(!reconnects(&page, cx));

    page.update(cx, |page, cx| {
        page.account_request(json!({ "operation": "list" }), None, cx)
    });
    answer(&host, Ok(accounts("unavailable")), cx);
    assert!(reconnects(&page, cx));
}

#[gpui::test]
fn a_reconnect_nobody_needs_any_more_starts_nothing(cx: &mut TestAppContext) {
    let (page, host) = open("unavailable", cx);
    page.update(cx, |page, _| page.pending_reconnect = Some("a".into()));
    assert!(!reconnects(&page, cx));
    answer(&host, Ok(accounts("ready")), cx);
    assert!(!reconnects(&page, cx));
    assert!(page.read_with(cx, |page, _| page.pending_reconnect.is_none()));
}

#[gpui::test]
fn a_reconnect_waits_while_its_account_is_still_read(cx: &mut TestAppContext) {
    let (page, host) = open("ready", cx);
    page.update(cx, |page, _| page.pending_reconnect = Some("a".into()));
    answer(&host, Ok(accounts("loading")), cx);
    assert!(!reconnects(&page, cx));
    answer(&host, Ok(accounts("unavailable")), cx);
    assert!(reconnects(&page, cx));
}

#[gpui::test]
fn kept_accounts_stay_held_until_a_read_works(cx: &mut TestAppContext) {
    let (page, host) = open("ready", cx);
    let held = |page: &AccountsTab, cx: &App| page.client.read(cx).busy;
    assert!(page.read_with(cx, held));
    answer(&host, Err("no answer".into()), cx);
    answer(&host, Err("no answer".into()), cx);
    assert!(page.read_with(cx, held));
    assert!(page.read_with(cx, |page, cx| !page.client.read(cx).error.is_empty()));

    // A badge typed meanwhile saves nothing.
    page.update(cx, |page, cx| {
        let account = page
            .client
            .read(cx)
            .data
            .as_ref()
            .unwrap()
            .accounts()
            .remove(0);
        page.editor_draft(&account);
        page.update_editor("a", cx, |draft| draft.indicator = "x".into());
        page.commit_editor("a", cx);
    });
    cx.run_until_parked();
    assert_eq!(host.borrow().asked.len(), 0);

    page.update(cx, |page, cx| {
        page.account_request(json!({ "operation": "list" }), None, cx)
    });
    answer(&host, Ok(accounts("ready")), cx);
    assert!(!page.read_with(cx, held));
    page.update(cx, |page, cx| page.commit_editor("a", cx));
    cx.run_until_parked();
    assert_eq!(host.borrow().asked.len(), 1);
}

#[gpui::test]
fn the_kept_one_year_answer_is_held_until_this_visit_read_it(cx: &mut TestAppContext) {
    let (page, host) = open("ready", cx);
    answer(&host, Ok(accounts("ready")), cx);
    answer(&host, Ok(accounts("ready")), cx);
    page.update(cx, |page, cx| page.read_year(cx));
    assert!(page.read_with(cx, |page, cx| page.year.held(cx).locked()));
    answer(&host, Err("no answer".into()), cx);
    page.read_with(cx, |page, cx| {
        assert!(page.year.held(cx).locked());
        assert_eq!(page.year.unread_reason().as_deref(), Some("no answer"));
    });

    page.update(cx, |page, cx| {
        page.ask_year(json!({ "operation": "longTokenWizard" }), cx)
    });
    answer(&host, Ok(json!({ "accounts": [], "computers": [] })), cx);
    page.read_with(cx, |page, cx| {
        assert!(!page.year.held(cx).locked());
        assert_eq!(page.year.unread_reason(), None);
    });
}

#[gpui::test]
fn the_first_visit_begins_with_the_sidebars_accounts(cx: &mut TestAppContext) {
    forget_answers();
    let (store, host) = settings(cx);
    let mut shown = accounts("ready")["accounts"][0].clone();
    shown["titlebarMachine"] = json!("local");
    shown["providerAccountCount"] = json!(2);
    store.update(cx, |store, _| {
        store.request_mut().sidebar_accounts = vec![shown];
    });
    let page = open_on(store, cx);
    let to_come = |page: &AccountsTab, cx: &App| {
        assert!(page.never_read(cx));
        let known = page.sidebar_accounts(cx);
        assert_eq!(known.accounts()[0].id(), "a");
        // In Needs you or in its own list, by what another test on this thread remembered.
        page.rows_to_come(&known, cx).all()
    };
    assert_eq!(page.read_with(cx, to_come), 1);
    // A failed read leaves it as it is.
    answer(&host, Err("no answer".into()), cx);
    answer(&host, Err("no answer".into()), cx);
    assert_eq!(page.read_with(cx, to_come), 1);

    page.update(cx, |page, cx| {
        let drawn = page.sidebar_accounts(cx).accounts();
        page.settled.drew(&drawn);
        page.account_request(json!({ "operation": "list" }), None, cx)
    });
    // It comes with the hidden account in front, and the shown one asks for a sign-in by now.
    let mut both = accounts("loginRequired");
    let mut hidden = accounts("ready")["accounts"][0].clone();
    hidden["id"] = json!("hidden");
    hidden["selector"] = json!("0");
    let list = both["accounts"].as_array_mut().unwrap();
    list.insert(0, hidden);
    answer(&host, Ok(both), cx);
    page.update(cx, |page, cx| {
        assert!(!page.never_read(cx));
        page.settle_page(cx);
        let data = page.client.read(cx).data.clone().unwrap();
        let listed = page.settled.in_order(data.registered("claude"));
        assert!(!page.settled.in_needs_you(&listed[0]));
        let ids: Vec<String> = listed.iter().map(|account| account.id()).collect();
        assert_eq!(ids, ["a", "hidden"]);
    });
}
