//! A click on a Slack link opens the message, thread or channel in the Slack app, when it is
//! installed and the workspace's ID is known. Which links count, the address the app gets and how
//! an ID is learned: `ghostex_gx_core::slack_links`, which has the user's decision.
//!
//! The IDs stay on this computer, in `slack-workspaces.json`. Nothing asks Slack for them.

use std::ffi::OsStr;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use ghostex_gx_core::slack_links::{SlackLink, SlackWorkspaces};
use ghostex_i18n::{tr, tr_args};
use gpui::{App, Context, Entity, WeakEntity};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::native_chat::state::NativeChatView;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
    GpuiChatUndoToast,
};

const KEPT_FILE: &str = "slack-workspaces.json";
/// Slack may be installed or removed while Ghostex runs.
const LOOK_AGAIN: Duration = Duration::from_secs(10);

static KEPT: Mutex<Option<SlackWorkspaces>> = Mutex::new(None);
static APP_INSTALLED: AtomicBool = AtomicBool::new(false);
static LOOKED_AT: Mutex<Option<Instant>> = Mutex::new(None);
static NOTICES: AtomicU64 = AtomicU64::new(0);

/// "Open in Slack", the row on top of a link's menu.
pub(crate) fn open_in_slack_row() -> &'static str {
    tr("Open in Slack")
}

fn kept_file() -> std::path::PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .state_dir
        .join(KEPT_FILE)
}

/// Reads or changes what is known, and saves a change.
fn with_workspaces<T>(f: impl FnOnce(&mut SlackWorkspaces) -> T) -> T {
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let workspaces = kept.get_or_insert_with(|| {
        let saved = std::fs::read_to_string(kept_file())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_default();
        SlackWorkspaces::from_value(&saved)
    });
    let before = workspaces.clone();
    let answer = f(workspaces);
    if *workspaces != before {
        let path = kept_file();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, workspaces.to_value().to_string());
    }
    answer
}

/// Looks whether the Slack app is installed, off the main thread and without starting it. The
/// answer is there for the next click.
pub(crate) fn look_for_app() {
    {
        let mut looked = LOOKED_AT.lock().unwrap_or_else(PoisonError::into_inner);
        if looked.is_some_and(|at| at.elapsed() < LOOK_AGAIN) {
            return;
        }
        *looked = Some(Instant::now());
    }
    let _ = std::thread::Builder::new()
        .name("slack-app-check".into())
        .spawn(app_is_here);
}

fn app_is_here() -> bool {
    let here = system_opens_slack();
    APP_INSTALLED.store(here, Ordering::Relaxed);
    here
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn system_opens_slack() -> bool {
    crate::app::browser_site_requests::registered_app_for_link("slack://open", "slack").is_some()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn system_opens_slack() -> bool {
    std::process::Command::new("xdg-mime")
        .args(["query", "default", "x-scheme-handler/slack"])
        .output()
        .is_ok_and(|answer| {
            answer.status.success() && !String::from_utf8_lossy(&answer.stdout).trim().is_empty()
        })
}

/// Opens `address` in the Slack app. When that fails after all, `link` goes to the default
/// browser, so the click is never lost.
fn start_app(address: String, link: String) {
    let _ = std::thread::Builder::new()
        .name("slack-link".into())
        .spawn(move || {
            let opened = app_is_here()
                && crate::app::helpers::os_cli::open_confirmed::gpui_os_open_confirmed(OsStr::new(
                    &address,
                ))
                .is_ok();
            if !opened {
                let _ = crate::app::helpers::gpui_open_external_http_url(&link);
            }
        });
}

/// A plain click on `url`. `true`: the Slack app opens it. `false`: it opens as any other link,
/// which is the caller's. For a workspace whose ID is not known yet that is so as well, while
/// Ghostex looks for the ID in `chat`, the chat the link is in, and asks the user once.
pub(crate) fn open_clicked(url: &str, chat: Option<Entity<NativeChatView>>, cx: &mut App) -> bool {
    let Some(link) = SlackLink::parse(url) else {
        return false;
    };
    look_for_app();
    let address = with_workspaces(|workspaces| {
        workspaces.see(&link);
        link.app_address(workspaces)
    });
    if !APP_INSTALLED.load(Ordering::Relaxed) {
        return false;
    }
    if let Some(address) = address {
        start_app(address, url.trim().to_string());
        return true;
    }
    if let Some(workspace) = link.workspace() {
        learn_or_ask(workspace.to_string(), chat, cx);
    }
    false
}

/// Whether the menu of `url` has Open in Slack.
pub(crate) fn offers(url: &str) -> bool {
    if SlackLink::parse(url).is_none() {
        return false;
    }
    look_for_app();
    APP_INSTALLED.load(Ordering::Relaxed)
}

/// Open in Slack was chosen for `url`: a workspace that is still not known may ask again. The
/// caller then opens it as a click does.
pub(crate) fn ask_again(url: &str) {
    if let Some(name) = SlackLink::parse(url)
        .as_ref()
        .and_then(SlackLink::workspace)
    {
        with_workspaces(|workspaces| workspaces.ask_again(name));
    }
}

/// The address the app opens `url` by right now, for a web page's own menu, which has no way to
/// ask.
fn known_address(url: &str) -> Option<String> {
    let link = SlackLink::parse(url)?;
    look_for_app();
    with_workspaces(|workspaces| link.app_address(workspaces))
        .filter(|_| APP_INSTALLED.load(Ordering::Relaxed))
}

/// Whether a web page's menu has Open in Slack for `url`.
pub(crate) fn page_menu_offers(url: &str) -> bool {
    known_address(url).is_some()
}

/// Open in Slack in a web page's menu.
pub(crate) fn open_from_page_menu(url: &str) -> bool {
    let Some(address) = known_address(url) else {
        return false;
    };
    start_app(address, url.trim().to_string());
    true
}

/// Puts Open in Slack on top of a chat's menu for a Slack link (gx-chat-core
/// composer/reference_menu.rs has the link's other rows).
pub(crate) fn add_to_chat_menu(rows: &mut Vec<Value>) {
    let url = rows
        .iter()
        .filter(|row| row["command"]["action"] == "openLink")
        .find_map(|row| row["command"]["url"].as_str())
        .filter(|url| offers(url))
        .map(str::to_string);
    if let Some(url) = url {
        rows.insert(
            0,
            json!({
                "label": "Open in Slack",
                "iconPath": "titlebar/external-link.svg",
                "command": { "type": "host", "action": "openInSlack", "url": url },
            }),
        );
    }
}

/// Runs on the app's next turn, so the chat and the app are free to be read.
fn learn_or_ask(workspace: String, chat: Option<Entity<NativeChatView>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Some(chat) = chat {
            let items = cx.update(|cx| chat.read(cx).items.clone());
            cx.background_executor()
                .spawn(async move {
                    for item in items.iter() {
                        if let Ok(item) = serde_json::to_value(item) {
                            with_workspaces(|workspaces| workspaces.learn_from_value(&item));
                        }
                    }
                })
                .await;
        }
        cx.update(|cx| {
            let asks = with_workspaces(|workspaces| workspaces.take_question(&workspace));
            let app = crate::app::workspace_windows::active_workspace_window(cx)
                .and_then(|(_, app)| app.upgrade());
            if let Some(app) = app.filter(|_| asks) {
                app.update(cx, |app, cx| {
                    app.show_slack_address_notice(workspace, false, cx)
                });
            }
        });
    })
    .detach();
}

impl GhostexGpuiApp {
    /// Asks for the address of `workspace`, which holds its ID. `again`: what was pasted is not it.
    fn show_slack_address_notice(
        &mut self,
        workspace: String,
        again: bool,
        cx: &mut Context<Self>,
    ) {
        let title = if again {
            tr("That's not the workspace's address").to_string()
        } else {
            tr_args(
                "Open {workspace} in the Slack app",
                &[("workspace", &workspace)],
            )
        };
        let words = tr(
            "Ghostex needs this workspace's address once. Open Slack in your browser, copy the address that starts with app.slack.com/client, then press Paste address.",
        );
        let app = cx.weak_entity();
        // The press also removes its own notice, so each one has an id of its own.
        let number = NOTICES.fetch_add(1, Ordering::Relaxed);
        let action = GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
            chat: WeakEntity::new_invalid(),
            command: json!({ "slackAddress": workspace, "number": number }),
            label: Some(tr("Paste address").to_string()),
            clock: Default::default(),
            run: Some(Rc::new(move |cx| {
                let _ = app.update(cx, |app, cx| app.paste_slack_address(&workspace, cx));
            })),
        }));
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: format!("slack-address-{number}"),
                level: if again {
                    GpuiAppToastLevel::Warning
                } else {
                    GpuiAppToastLevel::Info
                },
                title,
                description: Some(words.to_string()),
                copy_text: None,
                action: Some(action),
                loading: false,
                // The user is in the browser meanwhile.
                persistent: true,
                duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                epoch: 0,
            },
            cx,
        );
    }

    fn paste_slack_address(&mut self, workspace: &str, cx: &mut Context<Self>) {
        let pasted = cx.read_from_clipboard().and_then(|item| item.text());
        let kept = pasted
            .is_some_and(|text| with_workspaces(|workspaces| workspaces.paste(workspace, &text)));
        if !kept {
            self.show_slack_address_notice(workspace.to_string(), true, cx);
            return;
        }
        let words = tr_args(
            "Links to {workspace} open in the Slack app from now on.",
            &[("workspace", workspace)],
        );
        self.dispatch_gpui_app_modal_toast("success", tr("Address saved"), &words, cx);
    }
}
