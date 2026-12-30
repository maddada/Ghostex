//! A page's calls to the computer it shows, whose answers can come late: the page shows another
//! computer by then, or is left, or Settings is closed. An answer about another computer changes
//! nothing on the page, and a change that failed is said in any case: on the page while the user
//! can see it there, else as a notice.

use super::model::SettingsTabId;
use super::store::{SettingsStore, store_machine_gxserver_rpc};
use super::tabs::machine_picker::machine_status;
use gpui::{App, AsyncApp, Context, Entity, WeakEntity};
use serde_json::{Value, json};
use std::time::Duration;

pub(crate) struct Call<'a> {
    pub(crate) store: &'a Entity<SettingsStore>,
    /// The computer asked (`None`: this one).
    pub(crate) machine: Option<&'a str>,
    pub(crate) path: &'a str,
    pub(crate) params: Value,
    pub(crate) timeout: Duration,
    /// What says that a change failed; `None` for a read, which only matters to its page.
    pub(crate) notice: Option<Notice>,
}

/// What says that a change failed where its page can't.
pub(crate) struct Notice {
    store: Entity<SettingsStore>,
    /// The page the click was on.
    tab: SettingsTabId,
    /// The computer's name at the click: another one may be picked when the answer comes.
    computer: String,
    title: String,
    /// The page says a failure as a notice too, so it needs no second one.
    page_tells: bool,
}

impl Notice {
    /// For a click on the page that is open now, about computer `machine` (`None`: this one):
    /// "Couldn't save Dictation".
    pub(crate) fn new(store: &Entity<SettingsStore>, machine: Option<&str>, cx: &App) -> Self {
        let tab = store.read(cx).active_tab();
        let computer = match machine {
            Some(id) => machine_status(store.read(cx), id)
                .map(|(name, _)| name)
                .unwrap_or_else(|| ghostex_i18n::tr("the remote machine").to_string()),
            None => ghostex_i18n::tr("This computer").to_string(),
        };
        Self {
            store: store.clone(),
            tab,
            computer,
            title: ghostex_i18n::tr_args(
                "Couldn't save {setting}",
                &[("setting", ghostex_i18n::tr(tab.title()))],
            ),
            page_tells: false,
        }
    }

    /// Another title, in the user's language: what wasn't done, a sentence of its own.
    pub(crate) fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub(crate) fn when_the_page_cannot(mut self) -> Self {
        self.page_tells = true;
        self
    }

    /// Says `error`, unless the page has it (`on_page`) and is the one the user looks at.
    pub(crate) fn say_unless_seen(self, on_page: bool, error: &str, cx: &mut App) {
        let store = self.store.read(cx);
        // A page can outlive its window for a moment: nobody sees it then.
        let looked_at = !store.is_closed() && store.active_tab() == self.tab;
        if on_page && (self.page_tells || looked_at) {
            return;
        }
        self.say(error, cx);
    }

    /// The computer stopped answering before the install or removal of `name` ended. No page says
    /// it: it may well have worked.
    pub(crate) fn say_unknown(self, name: &str, error: &str, cx: &mut App) {
        self.titled(ghostex_i18n::tr_args(
            "Couldn't check if the change to {name} finished",
            &[("name", name)],
        ))
        .say(error, cx);
    }

    fn say(self, error: &str, cx: &mut App) {
        let why = match error.trim() {
            "" => self.computer,
            error => format!("{}: {}", self.computer, ghostex_i18n::tr_sent(error)),
        };
        self.store
            .update(cx, |store, cx| store.toast("error", &self.title, &why, cx));
    }
}

/// Sends `call` for `page`. `answered` gets the answer while the page still shows what it was about
/// (`same`, the computer above all) and says there what went wrong; else the call's notice does.
pub(crate) fn send<V: 'static>(
    page: WeakEntity<V>,
    call: Call<'_>,
    same: impl FnOnce(&V) -> bool + 'static,
    answered: impl FnOnce(&mut V, Result<Value, String>, &mut Context<V>) + 'static,
    cx: &mut App,
) {
    let notice = call.notice;
    store_machine_gxserver_rpc(
        call.store,
        call.machine,
        call.path,
        call.params,
        call.timeout,
        move |result, cx| {
            let error = result.as_ref().err().cloned();
            let on_page = page.update(cx, |page, cx| {
                let same = same(page);
                if same {
                    answered(page, result, cx);
                    cx.notify();
                }
                same
            });
            if let (Some(notice), Some(error)) = (notice, error) {
                notice.say_unless_seen(on_page.unwrap_or(false), &error, cx);
            }
        },
        cx,
    );
}

pub(crate) const TOOLS_ENDPOINT: &str = "/api/managedTools";
const JOB_START_TIMEOUT: Duration = Duration::from_secs(60);
const JOB_READ_TIMEOUT: Duration = Duration::from_secs(15);
const JOB_POLL: Duration = Duration::from_secs(1);
/// The wait after a read without an answer.
const JOB_RETRY: Duration = Duration::from_secs(5);
/// So many reads in a row without an answer end the following of a job.
const JOB_UNANSWERED: usize = 20;

/// What `machine`'s gxserver answers about its tools (`/api/managedTools`).
pub(crate) async fn ask_tools(
    store: &Entity<SettingsStore>,
    machine: Option<&str>,
    params: Value,
    cx: &mut AsyncApp,
) -> Result<Value, String> {
    let timeout = match params["action"].as_str() {
        Some("start") => JOB_START_TIMEOUT,
        _ => JOB_READ_TIMEOUT,
    };
    let answer = cx.update(|cx| {
        let (sender, receiver) = futures::channel::oneshot::channel();
        store_machine_gxserver_rpc(
            store,
            machine,
            TOOLS_ENDPOINT,
            params,
            timeout,
            move |result, _| {
                let _ = sender.send(result);
            },
            cx,
        );
        receiver
    });
    answer.await.unwrap_or_else(|_| Err(String::new()))
}

/// Whether the install or removal `tool` tells about still runs.
pub(crate) fn job_runs(tool: &Value) -> bool {
    matches!(tool["job"]["status"].as_str(), Some("queued" | "running"))
}

/// How an install or removal ended.
pub(crate) enum JobEnd {
    Worked,
    Failed(String),
    /// Its computer stopped answering, for this reason.
    Unknown(String),
}

/// Follows the job of `tool` (its last answer) until it ends, whether or not its page is open.
pub(crate) async fn job_end(
    store: &Entity<SettingsStore>,
    machine: Option<&str>,
    id: &str,
    mut tool: Value,
    cx: &mut AsyncApp,
) -> JobEnd {
    let mut unanswered = 0;
    while job_runs(&tool) {
        let pause = if unanswered == 0 { JOB_POLL } else { JOB_RETRY };
        cx.background_executor().timer(pause).await;
        match ask_tools(store, machine, json!({ "action": "read", "tool": id }), cx).await {
            Ok(answer) => {
                unanswered = 0;
                tool = answer;
            }
            Err(error) => {
                unanswered += 1;
                if unanswered >= JOB_UNANSWERED {
                    return JobEnd::Unknown(error);
                }
            }
        }
    }
    let job = &tool["job"];
    if job["status"] == "failed" {
        JobEnd::Failed(
            job["error"]
                .as_str()
                .unwrap_or("It didn't finish.")
                .to_string(),
        )
    } else {
        JobEnd::Worked
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::super::tabs::sync::tests::settings;
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Page {
        computer: &'static str,
        answers: Vec<Result<Value, String>>,
    }

    enum Then {
        Stays,
        ShowsAnother,
        IsLeft,
        Closes,
        /// The window is gone and something still holds its page.
        ClosesHeld,
    }

    /// What the page and the notices say once a save made on computer `a` has its answer.
    fn after(then: Then, result: Result<Value, String>, cx: &mut TestAppContext) -> (usize, usize) {
        let (store, host) = settings(cx);
        store.update(cx, |store, cx| {
            store.set_active_tab(SettingsTabId::VoiceAgent, cx)
        });
        let page = cx.new(|_| Page {
            computer: "a",
            answers: Vec::new(),
        });
        cx.update(|cx| {
            let call = Call {
                store: &store,
                machine: None,
                path: "/api/save",
                params: json!({}),
                timeout: Duration::from_secs(1),
                notice: Some(Notice::new(&store, None, cx)),
            };
            let answered =
                |page: &mut Page, result, _: &mut Context<Page>| page.answers.push(result);
            send(
                page.downgrade(),
                call,
                |page| page.computer == "a",
                answered,
                cx,
            );
        });
        let (_, reply) = host.borrow_mut().asked.pop().unwrap();
        let mut page = Some(page);
        match then {
            Then::Stays => {}
            Then::ShowsAnother => {
                page.as_ref()
                    .unwrap()
                    .update(cx, |page, _| page.computer = "b");
            }
            Then::IsLeft => {
                store.update(cx, |store, cx| {
                    store.set_active_tab(SettingsTabId::Sync, cx)
                });
            }
            Then::Closes => {
                page = None;
                cx.run_until_parked();
            }
            Then::ClosesHeld => store.update(cx, |store, _| store.window_gone()),
        }
        cx.update(|cx| reply(result, cx));
        let on_page = page.map_or(0, |page| page.read_with(cx, |page, _| page.answers.len()));
        let told = host.borrow().told.len();
        (on_page, told)
    }

    #[gpui::test]
    fn a_failed_save_is_always_said_somewhere(cx: &mut TestAppContext) {
        let failed = || Err("no answer".to_string());
        assert_eq!(after(Then::Stays, failed(), cx), (1, 0));
        assert_eq!(after(Then::ShowsAnother, failed(), cx), (0, 1));
        assert_eq!(after(Then::IsLeft, failed(), cx), (1, 1));
        assert_eq!(after(Then::Closes, failed(), cx), (0, 1));
        assert_eq!(after(Then::ClosesHeld, failed(), cx), (1, 1));
    }

    #[gpui::test]
    fn a_save_that_worked_is_quiet(cx: &mut TestAppContext) {
        assert_eq!(after(Then::Stays, Ok(json!({})), cx), (1, 0));
        assert_eq!(after(Then::ShowsAnother, Ok(json!({})), cx), (0, 0));
        assert_eq!(after(Then::IsLeft, Ok(json!({})), cx), (1, 0));
        assert_eq!(after(Then::Closes, Ok(json!({})), cx), (0, 0));
    }

    #[gpui::test]
    fn an_install_whose_computer_stops_answering_is_not_known(cx: &mut TestAppContext) {
        let (store, host) = settings(cx);
        host.borrow_mut().asked.clear();
        let end = Rc::new(RefCell::new(None));
        let ended = end.clone();
        let running = json!({ "job": { "status": "running" } });
        cx.spawn(|mut cx| async move {
            let end = job_end(&store, None, "gh", running, &mut cx).await;
            *ended.borrow_mut() = Some(end);
        })
        .detach();
        for _ in 0..JOB_UNANSWERED {
            assert!(end.borrow().is_none());
            cx.executor().advance_clock(JOB_RETRY);
            cx.run_until_parked();
            let (_, reply) = host.borrow_mut().asked.pop().expect("asked again");
            cx.update(|cx| reply(Err("no answer".to_string()), cx));
            cx.run_until_parked();
        }
        let end = end.borrow_mut().take();
        assert!(matches!(end, Some(JobEnd::Unknown(error)) if error == "no answer"));
        assert!(host.borrow().asked.is_empty());
    }
}
