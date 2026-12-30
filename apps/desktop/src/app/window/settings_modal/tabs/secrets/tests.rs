//! The first visit after a start draws the page as the last one left it (fields/steady.rs).

use super::super::super::fields::forget_answers;
use super::super::sync::tests::{Host, settings};
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::cell::RefCell;
use std::rc::Rc;

fn open(store: &Entity<SettingsStore>, cx: &mut VisualTestContext) -> Entity<SecretsTab> {
    forget_answers();
    cx.update(|window, cx| cx.new(|cx| SecretsTab::new(store.clone(), window, cx)))
}

fn answer(host: &Rc<RefCell<Host>>, result: Result<Value, String>, cx: &mut VisualTestContext) {
    let (path, reply) = host.borrow_mut().asked.remove(0);
    assert_eq!(path, "/api/readSecretProviders");
    cx.update(|_, cx| reply(result, cx));
    cx.run_until_parked();
}

/// While nothing is known: how many accounts are to come, and the notice under them.
fn to_come(page: &Entity<SecretsTab>, cx: &mut VisualTestContext) -> (usize, usize) {
    page.read_with(cx, |page, cx| {
        assert!(page.providers.is_none());
        page.likely(cx)
    })
}

#[gpui::test]
fn the_page_begins_as_it_was_the_last_time(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let page = open(&store, cx);
    assert_eq!(to_come(&page, cx), (1, NO_NOTICE));
    // A read that fails changes nothing but the line under the title.
    answer(&host, Err("no answer".into()), cx);
    assert_eq!(to_come(&page, cx), (1, NO_NOTICE));
    assert!(page.read_with(cx, |page, _| page.read_error.is_some() && !page.reading));

    page.update(cx, |page, cx| page.read_shown(cx));
    answer(&host, Ok(json!({ "providers": [] })), cx);
    assert!(page.read_with(cx, |page, _| page.read_error.is_none() && page.own_answer));

    let page = open(&store, cx);
    assert_eq!(to_come(&page, cx), (0, NO_ACCOUNT));
    assert!(page.read_with(cx, |page, cx| page.no_account_notice_shown(cx)));
    let no_cli = json!({ "providers": [], "onePasswordCliInstalled": false });
    answer(&host, Ok(no_cli), cx);
    let page = open(&store, cx);
    assert_eq!(to_come(&page, cx), (0, NO_CLI));
}

#[gpui::test]
fn the_shape_alone_gives_the_rows_of_the_first_visit(cx: &mut TestAppContext) {
    let (store, _host) = settings(cx);
    let cx = cx.add_empty_window();
    assert_eq!(shape(&Value::Null), None);
    for (accounts, installed, notice) in [
        (2, true, NO_NOTICE),
        (0, true, NO_ACCOUNT),
        (0, false, NO_CLI),
        (1, false, NO_CLI),
    ] {
        let answer = json!({ "accounts": accounts, "onePasswordCliInstalled": installed });
        cx.update(|_, cx| {
            store.update(cx, |store, cx| {
                for (list, rows) in shape(&answer).expect("both are known") {
                    store.remember_rows(list, rows, cx);
                }
            })
        });
        let page = open(&store, cx);
        assert_eq!(to_come(&page, cx), (accounts, notice));
    }
}
