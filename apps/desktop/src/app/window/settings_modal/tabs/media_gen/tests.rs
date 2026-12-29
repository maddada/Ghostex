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
