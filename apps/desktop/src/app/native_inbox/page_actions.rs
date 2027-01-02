//! What the rows of a Live page's menu do where the page is a row and not open (gx-chat-core
//! `extras/page_menu.rs`): in the full Inbox, and for the chat's rows what the app itself runs. The
//! open page's own menu shares Take back answer and Import answers with it
//! (window/visual_page_modal/more_menu.rs).

use ghostex_gx_chat_core::extras::page_menu;
use ghostex_gx_core::{InboxMark, MachineId};
use gpui::Context;
use serde_json::{Value, json};
use std::rc::Rc;

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::toast::{
    GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel, GpuiChatUndoToast,
};

const TAKE_BACK_ENDPOINT: &str = "/api/takeBackVisualPageAnswers";
const UNDO_SHOWN_MS: u64 = 10_000;

/// A page's answer to take back, or to put back as it was.
#[derive(Clone)]
pub(crate) struct PageAnswerChange {
    pub(crate) page_id: String,
    /// The page's computer, and the way to it (`None` for this one).
    pub(crate) machine: MachineId,
    pub(crate) remote: Option<GpuiRemoteGxserverRequestTarget>,
    pub(crate) put_back: bool,
    /// Pressed in the full Inbox, where an open Catch up says it itself.
    pub(crate) in_inbox: bool,
    /// The done item of Catch up it was pressed on, and how it was done.
    pub(crate) run_item: Option<(String, InboxMark)>,
}

/// How importing the answers of an exported page went.
#[cfg(not(ghostex_web))]
pub(crate) struct ImportedAnswers {
    pub(crate) level: &'static str,
    pub(crate) title: &'static str,
    pub(crate) message: String,
    /// The page that took them.
    pub(crate) page_id: Option<String>,
}

/// The answers an exported page gives are at most this long (gx-chat-core `page_import.rs`).
#[cfg(not(ghostex_web))]
const ANSWERS_MAX_BYTES: u64 =
    ghostex_gx_chat_core::questions::page_import::EXPORTED_MAX_BYTES as u64;

/// Import answers: asks for the `.json` an exported copy of a page gave, which goes to the page's
/// gxserver (`/api/importVisualPageAnswers`): it sends the agent the page's answers message and
/// marks the page answered. `None` when no file was picked.
#[cfg(not(ghostex_web))]
pub(crate) fn import_page_answers(
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    cx: &mut gpui::App,
) -> gpui::Task<Option<ImportedAnswers>> {
    let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Import answers".into()),
    });
    let remote_page = remote.is_some();
    cx.spawn(async move |_| {
        let Ok(Ok(Some(paths))) = paths.await else {
            return None;
        };
        let path = paths.into_iter().next()?;
        let text = std::fs::metadata(&path)
            .ok()
            .filter(|metadata| metadata.len() <= ANSWERS_MAX_BYTES)
            .and_then(|_| std::fs::read_to_string(&path).ok());
        let outcome = match text {
            None => Err("The file could not be read, or is too large to be answers.".to_string()),
            Some(text) => gx_rpc(
                remote,
                "/api/importVisualPageAnswers",
                json!({ "exported": text }),
            )
            .await
            .map_err(|error| {
                // A computer with an older Ghostex has no import (404, unknown endpoint).
                let lower = error.message.to_ascii_lowercase();
                if remote_page
                    && (lower.contains("not found")
                        || lower.contains("unknown")
                        || lower.contains("404")
                        || lower.contains("importvisualpageanswers"))
                {
                    "Update Ghostex on the page's computer to import answers.".to_string()
                } else if error.message.contains("projectId") {
                    "These answers are for a page this computer doesn't know. Drop the file on the chat box instead.".to_string()
                } else {
                    error.message
                }
            }),
        };
        Some(match outcome {
            Ok(result) => {
                let title = result["title"].as_str().unwrap_or("the page");
                let (level, message) = match result["error"].as_str() {
                    Some(error) => (
                        "warning",
                        format!("Answers to \"{title}\" were imported. {error}"),
                    ),
                    None => (
                        "success",
                        format!("Answers to \"{title}\" were sent to the agent."),
                    ),
                };
                ImportedAnswers {
                    level,
                    title: "Answers imported",
                    message,
                    page_id: result["pageId"].as_str().map(str::to_string),
                }
            }
            Err(message) => ImportedAnswers {
                level: "warning",
                title: "Answers not imported",
                message,
                page_id: None,
            },
        })
    })
}

impl GhostexGpuiApp {
    /// Takes an answer back, or puts it back, and says so; a refusal says why. `then` hears whether
    /// it went through.
    pub(crate) fn change_page_answer(
        &mut self,
        change: PageAnswerChange,
        then: impl FnOnce(bool, &mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let mut params = json!({ "pageId": change.page_id });
            if change.put_back {
                params["undo"] = json!(true);
            }
            let answer = gx_rpc(change.remote.clone(), TAKE_BACK_ENDPOINT, params).await;
            let landed = answer.is_ok();
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(_) => this.gx_store_page_answer_changed(&change, cx),
                    Err(error) => this.page_answer_not_changed(&change, error.message, cx),
                }
                if landed && !change.put_back {
                    this.show_answer_taken_back(change, cx);
                }
            });
            cx.update(|cx| then(landed, cx));
        })
        .detach();
    }

    fn page_answer_not_changed(
        &mut self,
        change: &PageAnswerChange,
        message: String,
        cx: &mut Context<Self>,
    ) {
        if let Some((key, mark)) = change.run_item.as_ref().filter(|_| !change.put_back) {
            self.inbox_run_restore_failed(key, *mark);
            cx.notify();
        }
        let message = if page_menu::is_older_computer(&message) {
            "Update Ghostex on that computer first.".to_string()
        } else {
            message
        };
        let title = if change.put_back {
            "Answer not put back"
        } else {
            "Answer not taken back"
        };
        self.dispatch_gpui_app_modal_toast("warning", title, &message, cx);
    }

    fn show_answer_taken_back(&mut self, change: PageAnswerChange, cx: &mut Context<Self>) {
        if change.in_inbox && self.inbox_run_page_taken_back(&change.page_id) {
            cx.notify();
            return;
        }
        let app = cx.weak_entity();
        let undo = PageAnswerChange {
            put_back: true,
            ..change
        };
        let page_id = undo.page_id.clone();
        let run: Rc<dyn Fn(&mut gpui::App)> = Rc::new(move |cx| {
            let undo = undo.clone();
            let _ = app.update(cx, |app, cx| app.change_page_answer(undo, |_, _| {}, cx));
        });
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: "page-answer-taken-back".to_string(),
                level: GpuiAppToastLevel::Success,
                title: page_menu::TAKEN_BACK.to_string(),
                description: Some(page_menu::NOT_TOLD.to_string()),
                copy_text: None,
                action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                    chat: gpui::WeakEntity::new_invalid(),
                    command: json!({ "putAnswerBack": page_id }),
                    label: None,
                    clock: Default::default(),
                    run: Some(run),
                }))),
                loading: false,
                persistent: false,
                duration_ms: UNDO_SHOWN_MS,
                epoch: 0,
            },
            cx,
        );
    }

    /// A row of a page's menu in the full Inbox: `command` is `{action, page, machineId, projectId,
    /// sessionId}`, `page` being the item's `pageMenu`.
    pub(super) fn run_inbox_page_action(
        &mut self,
        machine: MachineId,
        command: &Value,
        cx: &mut Context<Self>,
    ) {
        let page = &command["page"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let (id, action) = (text(&page["id"]), text(&command["action"]));
        let Some(remote) = self.gx_store_inbox_route(&machine) else {
            self.dispatch_gpui_app_modal_toast(
                "warning",
                "This page is on another computer",
                "Connect that computer and try again.",
                cx,
            );
            return;
        };
        match action.as_str() {
            "takeBack" | "putBack" => {
                let change = PageAnswerChange {
                    page_id: id,
                    machine,
                    remote,
                    put_back: action == "putBack",
                    in_inbox: true,
                    run_item: None,
                };
                self.change_page_answer(change, |_, _| {}, cx);
            }
            "star" => {
                let machine = machine.clone();
                let params = json!({
                    "kind": "pageStar",
                    "questionId": id,
                    "starred": page["starred"] != true,
                    "projectId": command["projectId"],
                    "sessionId": command["sessionId"],
                });
                cx.spawn(async move |this, cx| {
                    let answer = gx_rpc(remote, "/api/answerSessionChatPrompt", params).await;
                    let _ = this.update(cx, |this, cx| match answer {
                        Ok(_) => this.gx_store_refresh_inbox(machine, cx),
                        Err(error) => this.dispatch_gpui_app_modal_toast(
                            "warning",
                            "The page's star was not changed",
                            &error.message,
                            cx,
                        ),
                    });
                })
                .detach();
            }
            _ => self.run_inbox_page_file_action(&machine, remote, command, cx),
        }
    }

    /// The rows that leave Ghostex: a link, a browser, a file.
    #[cfg(not(ghostex_web))]
    fn run_inbox_page_file_action(
        &mut self,
        machine: &MachineId,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        command: &Value,
        cx: &mut Context<Self>,
    ) {
        let page = &command["page"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let action = text(&command["action"]);
        match action.as_str() {
            "shareLink" => {
                let resolved = self.resolve_machine_visual_page_url(
                    machine.remote_id().unwrap_or_default(),
                    command["projectId"].as_str().unwrap_or_default(),
                    page["url"].as_str().unwrap_or_default(),
                );
                let Some(url) = self.reachable_page_url(resolved, cx) else {
                    return;
                };
                let title = Some(text(&page["title"])).filter(|title| !title.trim().is_empty());
                // Catch up has the page on screen.
                let printing = cx.weak_entity();
                let print = (command["onScreen"] == true).then(|| {
                    std::rc::Rc::new(move |cx: &mut gpui::App| {
                        let _ = printing.update(cx, |this, cx| {
                            let inbox = this.islands_inbox().or(this.inbox_takeover.as_ref());
                            let surface =
                                inbox.and_then(|inbox| inbox.read(cx).live_page_on_screen());
                            this.export_page_as_pdf(surface, cx);
                        });
                    }) as std::rc::Rc<dyn Fn(&mut gpui::App)>
                });
                crate::app::window::share_link_popover::open_share_link_popover(
                    crate::app::window::share_link_popover::ShareLinkTarget::Page(
                        crate::app::window::share_link_popover::SharedPage {
                            page_id: text(&page["id"]),
                            title: title.unwrap_or_else(|| "Live page".to_string()),
                            url,
                            print,
                            import: None,
                        },
                    ),
                    remote,
                    self.main_window_handle,
                    cx,
                );
            }
            "openInBrowser" => {
                let url = page["url"].as_str().unwrap_or_default();
                self.open_link_outside(url, machine.remote_id(), cx);
            }
            _ => {}
        }
    }

    #[cfg(ghostex_web)]
    fn run_inbox_page_file_action(
        &mut self,
        _machine: &MachineId,
        _remote: Option<GpuiRemoteGxserverRequestTarget>,
        command: &Value,
        cx: &mut Context<Self>,
    ) {
        let url = command["page"]["url"].as_str().unwrap_or_default();
        match command["action"].as_str() {
            Some("openInBrowser") => cx.open_url(url),
            Some("exportPage") => cx.open_url(&crate::app::native_chat::exported_page_url(url)),
            _ => {}
        }
    }

    /// Import answers from the Share window of a page that isn't open on its own.
    #[cfg(not(ghostex_web))]
    pub(crate) fn import_answers_to_page(
        &mut self,
        remote: Option<GpuiRemoteGxserverRequestTarget>,
        cx: &mut Context<Self>,
    ) {
        let imported = import_page_answers(remote, cx);
        cx.spawn(async move |this, cx| {
            let Some(imported) = imported.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.dispatch_gpui_app_modal_toast(
                    imported.level,
                    imported.title,
                    &imported.message,
                    cx,
                )
            });
        })
        .detach();
    }
}
