//! What an earlier visit knew is only drawn (`fields/steady.rs` `keep_answer`), and a change made
//! here isn't taken back by a read from before it.
use super::super::super::fields::{LATE_AFTER, Off};
use super::super::super::model::GxserverRpcReply;
use super::super::sync::tests::{Host, settings};
use super::cloud_limit::LimitBox;
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use std::cell::RefCell;
use std::rc::Rc;

/// The requests that have no answer yet, oldest first, by route and action.
struct Requests {
    host: Rc<RefCell<Host>>,
    open: Vec<(String, GxserverRpcReply)>,
}

impl Requests {
    fn of(host: Rc<RefCell<Host>>) -> Self {
        Self {
            host,
            open: Vec::new(),
        }
    }

    fn collect(&mut self) {
        let mut host = self.host.borrow_mut();
        let sent = std::mem::take(&mut host.sent);
        let asked = std::mem::take(&mut host.asked);
        assert_eq!(sent.len(), asked.len());
        for (params, (path, reply)) in sent.into_iter().zip(asked) {
            let action = params["action"].as_str().unwrap_or_default();
            let route = path.trim_start_matches("/api/");
            self.open.push((format!("{route} {action}"), reply));
        }
    }

    fn count(&mut self, name: &str) -> usize {
        self.collect();
        self.open.iter().filter(|(open, _)| open == name).count()
    }

    /// Answers the oldest request of that name.
    fn answer(&mut self, name: &str, result: Result<Value, String>, cx: &mut VisualTestContext) {
        self.collect();
        let at = self.open.iter().position(|(open, _)| open == name);
        let (_, reply) = self.open.remove(at.expect("the request was sent"));
        cx.update(|_, cx| reply(result, cx));
        cx.run_until_parked();
    }
}

/// The page as it opens: its reads are on their way.
fn open(store: &Entity<SettingsStore>, cx: &mut VisualTestContext) -> Entity<CloudBoxesTab> {
    let page = cx.update(|window, cx| cx.new(|cx| CloudBoxesTab::new(store.clone(), window, cx)));
    cx.run_until_parked();
    page
}

#[gpui::test]
fn the_page_of_a_sign_in_ends_with_the_visit(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let first = open(&store, cx);
    let logins = json!({ "logins": [{
        "accountId": "main",
        "agent": "claude",
        "state": "waiting",
        "authUrl": "https://claude.example/approve",
    }] });
    requests.answer("cloudBoxes agentLogins", Ok(logins), cx);
    let boxes = json!({ "boxes": [{ "name": "shop", "webUrl": "https://shop.example/?key=1" }] });
    requests.answer("agentbox list", Ok(boxes), cx);
    let addresses = |page: &CloudBoxesTab| {
        let login = page.cloud.logins.as_ref().expect("known")[0].clone();
        let row = page.boxes.as_ref().expect("known")[0].clone();
        (login.auth_url.is_some(), row.web_url.is_some())
    };
    assert_eq!(first.read_with(cx, |page, _| addresses(page)), (true, true));

    let again = open(&store, cx);
    assert_eq!(
        again.read_with(cx, |page, _| addresses(page)),
        (false, false)
    );
}

#[gpui::test]
fn only_what_the_page_draws_is_kept_for_the_next_visit(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let _first = open(&store, cx);
    let providers = json!({ "providers": [{
        "id": "instabox", "label": "Instabox", "state": "connected",
        "connectMethods": ["browser"], "available": true, "plan": "pro",
        "accountLabel": "sam", "accountEmail": "sam@example.com",
        "orgId": "org-1", "purpose": "Builds", "connectedAt": "2026-12-01T10:00:00Z",
    }] });
    requests.answer("cloudBoxes providers", Ok(providers), cx);
    let boxes = json!({ "boxes": [{
        "boxId": "gx_one", "provider": "instabox", "providerBoxId": "machine-1",
        "name": "box-one", "state": "running",
        "projectKey": "github.com/example/cake-shop", "tailcatAddress": "address-1",
        "privateDir": "/private/one", "gxserverVersion": "1.0.0", "costTotalUsd": 1.5,
        "sessions": [{
            "projectId": "project-1", "sessionId": "session-1", "title": "fix the login page",
            "agentSessionId": "agent-1", "branch": "login",
        }],
    }] });
    requests.answer("cloudBoxes list", Ok(boxes), cx);

    let again = open(&store, cx);
    let (service, row) = again.read_with(cx, |page, _| {
        let service = page.cloud.providers.as_ref().expect("known")[0].clone();
        let row = page.cloud.boxes.as_ref().expect("known")[0].clone();
        (json!(service), json!(row))
    });
    for (drawn, value) in [
        (&service["label"], "Instabox"),
        (&service["plan"], "pro"),
        (&service["accountEmail"], "sam@example.com"),
        (&row["name"], "box-one"),
        (&row["projectKey"], "cake-shop"),
        (&row["sessions"][0]["title"], "fix the login page"),
    ] {
        assert_eq!(drawn, value);
    }
    let kept = format!("{service}{row}");
    for hidden in [
        "org-1",
        "Builds",
        "2026-12-01",
        "machine-1",
        "github.com",
        "address-1",
        "/private",
        "1.0.0",
        "agent-1",
        "\"login\"",
    ] {
        assert!(!kept.contains(hidden), "{hidden} is kept");
    }
}

#[gpui::test]
fn a_list_from_before_a_destroy_is_not_used(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let list = |names: &[&str]| {
        let rows: Vec<Value> = names.iter().map(|name| json!({ "name": name })).collect();
        Ok(json!({ "boxes": rows }))
    };
    let names = |page: &CloudBoxesTab| -> Vec<String> {
        let rows = page.boxes.iter().flatten();
        rows.map(|row| row.name.clone()).collect()
    };
    let page = open(&store, cx);
    requests.answer("agentbox list", list(&["shop", "blog"]), cx);

    page.update(cx, |page, cx| {
        page.load_boxes(cx);
        page.change_box("shop".to_string(), "destroy", cx);
    });
    requests.answer("agentbox destroy", Ok(json!({ "ok": true })), cx);
    assert_eq!(page.read_with(cx, |page, _| names(page)), ["blog"]);
    assert_eq!(requests.count("agentbox list"), 1);
    // This one was asked before the box was destroyed; the next one is asked after it.
    requests.answer("agentbox list", list(&["shop", "blog"]), cx);
    assert_eq!(page.read_with(cx, |page, _| names(page)), ["blog"]);
    assert_eq!(requests.count("agentbox list"), 1);
    requests.answer("agentbox list", list(&["blog"]), cx);
    assert_eq!(page.read_with(cx, |page, _| names(page)), ["blog"]);
    assert_eq!(requests.count("agentbox list"), 0);
}

#[gpui::test]
fn refresh_dims_only_when_a_read_takes_long(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let page = open(&store, cx);
    let off = |cx: &mut VisualTestContext| {
        page.read_with(cx, |page, cx| {
            let agentbox = page.boxes_wait.off(!page.boxes_loading, false, cx);
            (page.cloud.refresh_off(cx), agentbox)
        })
    };
    let answer_all = |requests: &mut Requests, cx: &mut VisualTestContext| {
        for name in ["agentbox list", "cloudBoxes list", "cloudBoxes spend"] {
            requests.answer(name, Ok(json!({ "boxes": [] })), cx);
        }
    };
    assert_eq!(off(cx), (Off::Waits, Off::Waits));
    cx.executor().advance_clock(LATE_AFTER);
    cx.run_until_parked();
    assert_eq!(off(cx), (Off::Yes, Off::Yes));
    answer_all(&mut requests, cx);
    assert_eq!(off(cx), (Off::No, Off::No));

    // The same when the page reads again by itself.
    page.update(cx, |page, cx| {
        page.load_boxes(cx);
        page.load_cloud_boxes(false, cx);
        page.load_cloud_spend(false, cx);
    });
    assert_eq!(off(cx), (Off::Waits, Off::Waits));
    answer_all(&mut requests, cx);
    assert_eq!(off(cx), (Off::No, Off::No));
}

#[gpui::test]
fn a_stop_shows_at_once_when_it_worked(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host.clone());
    let list = || Ok(json!({ "boxes": [{ "name": "shop", "state": "running" }] }));
    let state = |page: &CloudBoxesTab| page.boxes.as_ref().expect("known")[0].state.clone();
    let page = open(&store, cx);
    requests.answer("agentbox list", list(), cx);
    let stop = |cx: &mut VisualTestContext| {
        page.update(cx, |page, cx| {
            page.load_boxes(cx);
            page.change_box("shop".to_string(), "stop", cx);
        });
    };

    stop(cx);
    requests.answer("agentbox stop", Err("no answer".to_string()), cx);
    assert_eq!(
        page.read_with(cx, |page, _| state(page)).as_deref(),
        Some("running")
    );
    assert_eq!(host.borrow().told, ["no answer"]);
    requests.answer("agentbox list", list(), cx);
    requests.answer("agentbox list", list(), cx);

    stop(cx);
    requests.answer("agentbox stop", Ok(json!({ "ok": true })), cx);
    assert_eq!(
        page.read_with(cx, |page, _| state(page)).as_deref(),
        Some("stopped")
    );
    // The list from before it doesn't take it back.
    requests.answer("agentbox list", list(), cx);
    assert_eq!(
        page.read_with(cx, |page, _| state(page)).as_deref(),
        Some("stopped")
    );
    assert_eq!(requests.count("agentbox list"), 1);
}

#[gpui::test]
fn a_command_that_was_stopped_shows_at_once(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let list = || {
        Ok(json!({ "boxes": [
            { "id": "one", "provider": "instabox", "state": "working", "runId": "run" },
        ] }))
    };
    let runs = |page: &CloudBoxesTab| -> Vec<Option<String>> {
        let rows = page.cloud.run_boxes.iter().flatten();
        rows.map(|row| row.run_id.clone()).collect()
    };
    let page = open(&store, cx);
    requests.answer("cloudBoxes runs", list(), cx);
    let change = |action: &'static str, cx: &mut VisualTestContext| {
        page.update(cx, |page, cx| {
            page.load_run_boxes(cx);
            page.change_run_box("one".to_string(), action, json!({}), "not done", cx);
        });
    };

    change("runStop", cx);
    requests.answer("cloudBoxes runStop", Err("no answer".to_string()), cx);
    let running = Some("run".to_string());
    assert_eq!(page.read_with(cx, |page, _| runs(page)), [running]);
    requests.answer("cloudBoxes runs", list(), cx);
    requests.answer("cloudBoxes runs", list(), cx);

    change("runStop", cx);
    requests.answer("cloudBoxes runStop", Ok(json!({ "runId": "run" })), cx);
    assert_eq!(page.read_with(cx, |page, _| runs(page)), [None::<String>]);
    requests.answer("cloudBoxes runs", list(), cx);
    assert_eq!(page.read_with(cx, |page, _| runs(page)), [None::<String>]);

    change("runDrop", cx);
    requests.answer("cloudBoxes runDrop", Ok(json!({ "dropped": ["main"] })), cx);
    assert!(page.read_with(cx, |page, _| runs(page)).is_empty());
}

#[gpui::test]
fn a_read_from_before_a_change_is_not_used(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let page = open(&store, cx);
    let read = "cloudBoxes list";
    assert_eq!(requests.count(read), 1);

    page.update(cx, |page, cx| page.read_after_change("list", cx));
    assert_eq!(requests.count(read), 1);
    requests.answer(read, Ok(json!({ "boxes": [] })), cx);
    assert!(page.read_with(cx, |page, _| page.cloud.boxes.is_none()));
    assert_eq!(requests.count(read), 1);
    requests.answer(read, Ok(json!({ "boxes": [] })), cx);
    assert!(page.read_with(cx, |page, _| page.cloud.boxes.is_some()));

    // Nothing is out: one read, and its answer counts.
    page.update(cx, |page, cx| page.read_after_change("list", cx));
    requests.answer(read, Ok(json!({ "boxes": [] })), cx);
    assert_eq!(requests.count(read), 0);
}

#[gpui::test]
fn what_an_earlier_visit_knew_waits_for_a_read_that_works(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let limit = |usd: f64| Ok(json!({ "limitUsd": usd, "keptUsd": usd, "todayUsd": 0.0 }));
    let read = "cloudBoxes runLimit";
    let _first = open(&store, cx);
    requests.answer(read, limit(20.0), cx);
    requests.collect();
    requests.open.clear();

    let page = open(&store, cx);
    let type_40 = |cx: &mut VisualTestContext| {
        page.update(cx, |page, cx| page.limit_typed(LimitBox::Day, "40", cx));
    };
    let held = |cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| {
            let usd = page.cloud.limit.as_ref().map(|limit| limit.kept_usd);
            (usd, page.cloud.held("runLimit"))
        })
    };
    assert_eq!(held(cx), (Some(20.0), Some("Checking…")));
    type_40(cx);
    assert_eq!(requests.count(read), 1);

    requests.answer(read, Err("no answer".to_string()), cx);
    assert_eq!(held(cx), (Some(20.0), Some("Last check failed")));
    type_40(cx);
    assert_eq!(requests.count(read), 0);

    page.update(cx, |page, cx| page.load_cloud_all(cx));
    requests.answer(read, limit(50.0), cx);
    assert_eq!(held(cx), (Some(50.0), None));
    type_40(cx);
    // The save. A later read that fails doesn't put the page back to waiting.
    requests.answer(read, limit(40.0), cx);
    page.update(cx, |page, cx| page.load_cloud_limit(cx));
    requests.answer(read, Err("no answer".to_string()), cx);
    assert_eq!(held(cx), (Some(40.0), None));
}

#[gpui::test]
fn a_failed_check_of_agentbox_alone_can_be_tried_again(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let page = open(&store, cx);
    let read = "agentbox status";
    let failed = |cx: &mut VisualTestContext| {
        page.read_with(cx, |page, _| {
            let summary = status_summary(page.status.as_ref());
            page.agentbox_error(&summary).is_some()
        })
    };
    assert!(!failed(cx), "it is still on its way");
    requests.answer(read, Err("no answer".to_string()), cx);
    assert!(failed(cx));

    let status = |error: Value| Ok(json!({ "supported": true, "installed": true, "error": error }));
    page.update(cx, |page, cx| page.refresh_all(cx));
    requests.answer(read, status(Value::Null), cx);
    assert!(!failed(cx));
    page.update(cx, |page, cx| page.refresh_all(cx));
    requests.answer(read, status(json!("no answer")), cx);
    assert!(failed(cx), "it answered that its own check failed");
}

#[gpui::test]
fn a_first_visit_waits_in_the_shape_of_the_last_one(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    store.update(cx, |store, cx| store.set_cloud_services_on(&["boat"], cx));
    let page = open(&store, cx);
    let shape = |cx: &mut VisualTestContext| {
        page.update(cx, |page, cx| {
            let new_here = page.first_visit(cx);
            page.cloud.first_visit = Some(new_here);
            let groups = page.service_groups(&["instabox", "boat"], cx);
            (new_here, groups.on, page.to_come("providers", cx))
        })
    };
    assert_eq!(shape(cx), (false, vec!["boat"], true));
    let providers = |instabox: &str, boat: &str| {
        let service = |id: &str, state: &str| {
            json!({
                "id": id, "label": id, "state": state,
                "connectMethods": ["browser"], "available": true,
            })
        };
        Ok(json!({ "providers": [service("instabox", instabox), service("boat", boat)] }))
    };
    let read = "cloudBoxes providers";
    // The first answer still sorts them; a later one leaves the rows where they are.
    requests.answer(read, providers("connected", "notConnected"), cx);
    assert_eq!(shape(cx), (false, vec!["instabox"], false));
    page.update(cx, |page, cx| page.load_cloud_all(cx));
    requests.answer(read, providers("connected", "connected"), cx);
    assert_eq!(shape(cx), (false, vec!["instabox"], false));
}

#[gpui::test]
fn the_shape_is_known_before_the_page_was_ever_opened(cx: &mut TestAppContext) {
    let providers = json!({ "providers": [
        { "id": "instabox", "state": "connected", "accountEmail": "sam@example.com" },
        { "id": "boat", "state": "notConnected" },
    ] });
    let list = json!({ "boxes": [
        { "boxId": "gx_one", "provider": "instabox", "name": "box-one", "state": "stopped" },
    ] });
    let runs = json!({ "boxes": [
        { "id": "one", "provider": "instabox", "state": "working", "runId": "run" },
    ] });
    let logins = json!({ "logins": [
        { "accountId": "main", "agent": "claude", "state": "off" },
        { "accountId": "work", "agent": "codex", "state": "off" },
    ] });
    assert_eq!(shape_of(&Value::Null, &list, &runs, &logins), None);
    let shape = shape_of(&providers, &list, &runs, &logins).expect("all four answered");
    let known = CloudBoxesShape {
        services_on: vec!["instabox".to_string()],
        rows: vec![
            (last_answers::AWAKE_BOXES, 1),
            (last_answers::ASLEEP_BOXES, 1),
            (last_answers::ACCOUNTS, 2),
        ],
    };
    assert_eq!(shape, known);

    let (store, _host) = settings(cx);
    let cx = cx.add_empty_window();
    store.update(cx, |store, cx| {
        for (list, rows) in &shape.rows {
            store.remember_rows(list, *rows, cx);
        }
        let on: Vec<&str> = shape.services_on.iter().map(String::as_str).collect();
        store.set_cloud_services_on(&on, cx);
    });
    let page = open(&store, cx);
    page.update(cx, |page, cx| {
        assert!(!page.first_visit(cx));
        assert!(page.was_on("instabox", cx) && !page.was_on("boat", cx));
        assert_eq!(page.rows_to_come(last_answers::ACCOUNTS, 9, cx), 2);
    });
}

#[gpui::test]
fn how_long_the_lists_are_is_remembered(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let page = open(&store, cx);
    let rows = |list: &'static str, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, cx| page.rows_to_come(list, 9, cx))
    };
    let runs = json!({ "boxes": [
        { "id": "one", "provider": "instabox", "state": "working", "runId": "run" },
    ] });
    requests.answer("cloudBoxes runs", Ok(runs), cx);
    assert_eq!(rows(last_answers::AWAKE_BOXES, cx), 9);
    requests.answer("cloudBoxes list", Ok(json!({ "boxes": [] })), cx);
    assert_eq!(rows(last_answers::AWAKE_BOXES, cx), 1);
    assert_eq!(rows(last_answers::ASLEEP_BOXES, cx), 0);

    let logins = json!({ "logins": [
        { "accountId": "main", "agent": "claude", "state": "off" },
        { "accountId": "work", "agent": "codex", "state": "off" },
    ] });
    requests.answer("cloudBoxes agentLogins", Ok(logins), cx);
    assert_eq!(rows(last_answers::ACCOUNTS, cx), 2);

    // Without AgentBox its group of boxes isn't there at all.
    let list = json!({ "boxes": [{ "name": "shop" }] });
    requests.answer("agentbox list", Ok(list), cx);
    let status = |installed: bool| Ok(json!({ "supported": true, "installed": installed }));
    requests.answer("agentbox status", status(true), cx);
    assert_eq!(rows(AGENTBOX_ROWS, cx), 2);
    page.update(cx, |page, cx| page.load_status(false, cx));
    requests.answer("agentbox status", status(false), cx);
    assert_eq!(rows(AGENTBOX_ROWS, cx), 0);
}

#[gpui::test]
fn what_could_not_be_read_is_still_to_come(cx: &mut TestAppContext) {
    let (store, host) = settings(cx);
    let cx = cx.add_empty_window();
    let mut requests = Requests::of(host);
    let page = open(&store, cx);
    let to_come = |read: &'static str, cx: &mut VisualTestContext| {
        page.read_with(cx, |page, cx| page.to_come(read, cx))
    };
    let failed = || Err("no answer".to_string());
    for read in ["runLimit", "spend", "sizes", "agentLogins"] {
        assert!(to_come(read, cx));
        requests.answer(&format!("cloudBoxes {read}"), failed(), cx);
        assert!(to_come(read, cx));
    }

    // Chat boxes that are known show, also when the ones for commands couldn't be read.
    requests.answer("cloudBoxes list", Ok(json!({ "boxes": [] })), cx);
    requests.answer("cloudBoxes runs", failed(), cx);
    assert!(to_come("list", cx));
    let runs = json!({ "boxes": [
        { "id": "one", "provider": "instabox", "state": "working", "runId": "run" },
    ] });
    page.update(cx, |page, cx| page.load_cloud_all(cx));
    requests.answer("cloudBoxes list", failed(), cx);
    requests.answer("cloudBoxes runs", Ok(runs), cx);
    assert!(!to_come("list", cx));
}

#[gpui::test]
fn a_link_that_waits_for_the_page_ends_when_the_user_leaves(cx: &mut TestAppContext) {
    let (store, _host) = settings(cx);
    let cx = cx.add_empty_window();
    store.update(cx, |store, cx| {
        store.update_setting("cloudBoxesEnabled", json!(true), cx)
    });
    let go = |tab: SettingsTabId, cx: &mut VisualTestContext| {
        store.update(cx, |store, cx| store.set_active_tab(tab, cx));
        cx.run_until_parked();
    };
    go(SettingsTabId::CloudBoxes, cx);
    let page = open(&store, cx);
    page.update(cx, |page, _| {
        page.cloud.linked = Some("cloudLifetime".to_string())
    });
    store.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(page.read_with(cx, |page, _| page.cloud.linked.is_some()));

    go(SettingsTabId::Sync, cx);
    assert!(page.read_with(cx, |page, _| page.cloud.linked.is_none()));
}
