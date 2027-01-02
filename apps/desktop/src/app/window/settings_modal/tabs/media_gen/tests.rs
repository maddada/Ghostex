use super::super::super::fields::forget_answers;
use super::super::sync::tests::{Host, settings};
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::cell::RefCell;

const READ: &str = "/api/readMediaGen";

/// The page as it opens: its two reads are on their way.
fn open(store: &Entity<SettingsStore>, cx: &mut VisualTestContext) -> Entity<MediaGenTab> {
    cx.update(|window, cx| cx.new(|cx| MediaGenTab::new(store.clone(), window, cx)))
}

/// Answers the oldest open request for `path`.
fn answer(
    host: &Rc<RefCell<Host>>,
    path: &str,
    result: Result<Value, String>,
    cx: &mut VisualTestContext,
) {
    let at = (host.borrow().asked.iter()).position(|(asked, _)| asked == path);
    let (_, reply) = (host.borrow_mut().asked).remove(at.expect("the request was sent"));
    cx.update(|_, cx| reply(result, cx));
    cx.run_until_parked();
}

fn a_day(usd: f64) -> Result<Value, String> {
    Ok(json!({ "config": { "dailyCapUsd": usd } }))
}

fn limit(page: &Entity<MediaGenTab>, cx: &mut VisualTestContext) -> Option<f64> {
    page.read_with(cx, |page, _| {
        let media = page.media.as_ref();
        media.map(|media| media.config.daily_cap_usd)
    })
}

#[gpui::test]
fn an_answer_from_before_a_change_does_not_take_it_back(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let page = open(&store, cx);
    answer(&host, READ, a_day(5.0), cx);
    page.update(cx, |page, cx| {
        page.change_config(json!({ "dailyCapUsd": 9.0 }), cx);
    });
    // The one that also asks the plans is from before the change.
    answer(&host, READ, a_day(5.0), cx);
    assert_eq!(limit(&page, cx), Some(9.0));

    answer(&host, "/api/setMediaGenConfig", Ok(json!({})), cx);
    answer(&host, READ, a_day(9.0), cx);
    assert_eq!(limit(&page, cx), Some(9.0));
}

#[gpui::test]
fn what_an_earlier_visit_knew_is_not_this_ones_answer(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let _first = open(&store, cx);
    answer(&host, READ, a_day(5.0), cx);
    host.borrow_mut().asked.clear();

    let again = open(&store, cx);
    assert_eq!(limit(&again, cx), Some(5.0));
    answer(&host, READ, Err("no answer".to_string()), cx);
    assert!(again.read_with(cx, |page, _| page.read_error.is_some() && !page.fresh));
    again.update(cx, |page, cx| page.reload(cx));
    answer(&host, READ, Err("too late".to_string()), cx);
    answer(&host, READ, a_day(7.0), cx);
    assert!(again.read_with(cx, |page, _| page.read_error.is_none() && page.fresh));
    assert_eq!(limit(&again, cx), Some(7.0));
}

/// What the page draws before an answer: the start page?, the services with a key, the row of
/// another computer?
fn likely(page: &Entity<MediaGenTab>, cx: &mut VisualTestContext) -> (bool, usize, bool) {
    page.read_with(cx, |page, cx| {
        assert!(page.waiting());
        let likely = page.likely(cx);
        let computer = likely.computers().is_some();
        (likely.first_visit(), likely.keys(), computer)
    })
}

#[gpui::test]
fn the_page_begins_as_it_was_the_last_time(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let service = |id: &str, mode: &str, configured: bool| json!({ "id": id, "mode": mode, "configured": configured, "enabled": true });
    let two_keys = json!({
        "providers": [service("fal", "api", true), service("gemini", "api", true)],
        "mediaMain": { "thisComputer": false, "choices": [] },
    });
    let page = open(&store, cx);
    answer(&host, READ, Ok(two_keys.clone()), cx);
    host.borrow_mut().asked.clear();

    // The answer alone says the same, without the page.
    assert_eq!(
        rows_of(&two_keys),
        vec![(CARDS, USUAL_CARDS), (KEYS, 2), (COMPUTER_ROW, 1)]
    );
    assert_eq!(rows_of(&json!({ "paused": true })), vec![]);

    // The app was started again: only the numbers are left.
    forget_answers();
    let page_again = open(&store, cx);
    assert_eq!(likely(&page_again, cx), (false, 2, true));
    drop(page);

    // Everything was taken away again: the page to start with.
    let nothing = json!({ "providers": [service("codex", "worker", false)] });
    answer(&host, READ, Ok(nothing), cx);
    forget_answers();
    let page = open(&store, cx);
    assert_eq!(likely(&page, cx), (true, 0, false));
}
