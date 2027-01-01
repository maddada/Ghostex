//! claude.ai in the Share window: this computer's gxserver puts the page there with a hidden Claude
//! Code (server/src/sharing/claude_page/, with the user's decision), and this asks how far it is,
//! until it is done, also after the window was closed. A toast then says how it went.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui::{App, Context, WeakEntity};
use serde_json::{Value, json};

use super::view::{AccountPick, ClaudeAccount, LinkShown, Place, ShareBody};
use super::{ShareLinkPopoverWindow, ShareLinkTarget, SharedPage, open_share_link_popover};
use crate::app::gx_store::gx_rpc;
use crate::app::model::GpuiRemoteGxserverRequestTarget;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel,
    GpuiChatUndoToast,
};

const ASK_AGAIN: Duration = Duration::from_millis(1_000);
/// gxserver gives up sooner; this only ends the asking when it is gone.
const ASKED_MOST: u32 = 360;

thread_local! {
    /// The open window of each page, which hears how its page is doing.
    static WINDOWS: RefCell<HashMap<String, WeakEntity<ShareLinkPopoverWindow>>> =
        RefCell::default();
    /// The pages being asked about now.
    static FOLLOWED: RefCell<HashSet<String>> = RefCell::default();
}

/// What the window knows of the page on claude.ai.
#[derive(Default)]
pub(super) enum ClaudeState {
    #[default]
    Asking,
    Known(Known),
    /// A gxserver from before 2027-01-01.
    Unsupported,
}

pub(super) struct Known {
    /// gxserver's `claudeRead`.
    state: Value,
    /// The account picked in this window, by its id.
    picked: Option<String>,
    accounts_open: bool,
}

fn accounts(state: &Value) -> Vec<ClaudeAccount> {
    (state["accounts"].as_array().into_iter().flatten())
        .map(|account| ClaudeAccount {
            id: account["id"].as_str().unwrap_or_default().to_string(),
            name: account["name"].as_str().unwrap_or_default().to_string(),
            plan: account["plan"].as_str().map(str::to_string),
        })
        .collect()
}

impl Known {
    fn account_id(&self) -> Option<&str> {
        self.picked
            .as_deref()
            .or_else(|| self.state["accountId"].as_str())
    }

    fn pick(&self) -> AccountPick {
        let accounts = accounts(&self.state);
        let picked = (accounts.iter())
            .position(|account| Some(account.id.as_str()) == self.account_id())
            .unwrap_or(0);
        AccountPick {
            accounts,
            picked,
            open: self.accounts_open,
        }
    }

    fn is_busy(&self) -> bool {
        self.state["job"]["state"] == "making" || self.state["looking"] == true
    }
}

impl ClaudeState {
    pub(super) fn link(&self) -> Option<&str> {
        match self {
            Self::Known(known) => known.state["copy"]["url"].as_str(),
            _ => None,
        }
    }

    pub(super) fn toggle_accounts(&mut self) {
        if let Self::Known(known) = self {
            known.accounts_open = !known.accounts_open;
        }
    }

    pub(super) fn pick_account(&mut self, index: usize) {
        if let Self::Known(known) = self {
            known.accounts_open = false;
            known.picked = (accounts(&known.state).into_iter().nth(index)).map(|picked| picked.id);
        }
    }

    pub(super) fn body(&self) -> ShareBody {
        let Self::Known(known) = self else {
            return ShareBody::Loading;
        };
        let state = &known.state;
        if state["available"] != true {
            let reason = state["reason"].as_str().unwrap_or("Needs Claude Code.");
            return ShareBody::Unavailable(reason.to_string());
        }
        let job = &state["job"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        match job["state"].as_str() {
            Some("making") => return ShareBody::ClaudeMaking,
            Some("private") => {
                return ShareBody::ClaudePrivate {
                    what: text(&job["what"]),
                    earlier: state["copy"].is_object(),
                };
            }
            Some("failed") => {
                return ShareBody::ClaudeFailed {
                    reason: text(&job["reason"]),
                    sign_in: job["signIn"] == true,
                    earlier: state["copy"].is_object(),
                    accounts: known.pick(),
                };
            }
            _ => {}
        }
        let copy = &state["copy"];
        let Some(url) = copy["url"].as_str() else {
            return ShareBody::ClaudeNew(known.pick());
        };
        let who = match copy["access"].as_str() {
            Some("public") => "Anyone with the link can open it",
            Some("org") => "Your organization can open it",
            Some("users") => "The people you picked can open it",
            _ => {
                return ShareBody::ClaudeOnlyYou {
                    looking: state["looking"] == true,
                    older: copy["older"] == true,
                };
            }
        };
        ShareBody::ClaudeLink {
            older: copy["older"] == true,
            link: LinkShown {
                url: crate::app::window::share_popover_view::broadcast_link(url),
                who: who.to_string(),
                live: true,
                ..LinkShown::default()
            },
            account: copy["accountName"].as_str().map(|name| {
                crate::app::screenshot_mode::masked_string(name.to_string()).to_string()
            }),
        }
    }

    /// Takes gxserver's newer answer, with what was picked in this window.
    fn hear(&mut self, state: Value) {
        let (picked, accounts_open) = match std::mem::take(self) {
            Self::Known(known) => (known.picked, known.accounts_open),
            _ => (None, false),
        };
        *self = Self::Known(Known {
            state,
            picked,
            accounts_open,
        });
    }
}

impl ShareLinkPopoverWindow {
    fn page(&self) -> Option<&SharedPage> {
        match &self.target {
            ShareLinkTarget::Page(page) => Some(page),
            ShareLinkTarget::Port { .. } => None,
        }
    }

    /// Asks where the page is on claude.ai, and claude.ai itself who may open it there.
    pub(super) fn ask_claude(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.page().cloned() else {
            self.claude = ClaudeState::Unsupported;
            return;
        };
        WINDOWS.with_borrow_mut(|windows| {
            windows.insert(page.page_id.clone(), cx.weak_entity());
        });
        cx.spawn(async move |this, cx| {
            let read = |op: &'static str| {
                gx_rpc(
                    None,
                    "/api/sharing",
                    json!({ "op": op, "pageId": page.page_id }),
                )
            };
            let mut known = read("claudeRead").await;
            // Shared with everyone already: nothing to ask.
            let asks = known.as_ref().is_ok_and(|state| {
                state["copy"].is_object()
                    && state["copy"]["access"] != "public"
                    && state["job"].is_null()
            });
            if asks {
                known = read("claudeLook").await;
            }
            let _ = this.update(cx, |this, cx| {
                match known {
                    Ok(state) => this.hear_of_claude(state, cx),
                    Err(_) => this.claude = ClaudeState::Unsupported,
                }
                this.fit.refit();
                cx.notify();
            });
        })
        .detach();
    }

    fn hear_of_claude(&mut self, state: Value, cx: &mut Context<Self>) {
        self.claude.hear(state);
        if let (ClaudeState::Known(known), Some(page)) = (&self.claude, self.page())
            && known.is_busy()
        {
            follow(page.clone(), self.remote.clone(), cx);
        }
        self.fit.refit();
        cx.notify();
    }

    fn ask_claude_to(&mut self, request: Value, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(None, "/api/sharing", request).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(state) => this.hear_of_claude(state, cx),
                    Err(error) => this.error = Some(error.message),
                }
                this.fit.refit();
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the page on claude.ai, or its newer version in place of the one there. `anyway`: also
    /// when it shows something private.
    pub(super) fn create_claude(&mut self, anyway: bool, cx: &mut Context<Self>) {
        let (ClaudeState::Known(known), Some(page)) = (&self.claude, self.page()) else {
            return;
        };
        if self.busy || known.is_busy() && known.state["looking"] != true {
            return;
        }
        // A newer version goes where the page is, unless another account was picked.
        let account_id = (known.picked.as_deref())
            .or_else(|| {
                let failed = known.state["job"]["state"] == "failed";
                known.state["copy"]["accountId"]
                    .as_str()
                    .filter(|_| !failed)
            })
            .or_else(|| known.account_id());
        let request = json!({
            "op": "claudeCreate",
            "pageId": page.page_id,
            "url": page.url,
            "accountId": account_id,
            "anyway": anyway,
        });
        self.busy = true;
        self.error = None;
        self.keep_place(cx);
        self.ask_claude_to(request, cx);
    }

    /// Stops it, or puts away how it ended.
    pub(super) fn cancel_claude(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.page() {
            let request = json!({ "op": "claudeCancel", "pageId": page.page_id });
            self.ask_claude_to(request, cx);
        }
    }

    pub(super) fn look_at_claude(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = self.page() {
            let request = json!({ "op": "claudeLook", "pageId": page.page_id });
            self.ask_claude_to(request, cx);
        }
    }
}

/// Asks about `page` until nothing is going on with it any more. Its window hears each answer; once
/// that is closed, a toast says how a new page or a newer version went.
fn follow(page: SharedPage, remote: Option<GpuiRemoteGxserverRequestTarget>, cx: &mut App) {
    if !FOLLOWED.with_borrow_mut(|followed| followed.insert(page.page_id.clone())) {
        return;
    }
    cx.spawn(async move |cx| {
        let mut made = false;
        for _ in 0..ASKED_MOST {
            cx.background_executor().timer(ASK_AGAIN).await;
            let request = json!({ "op": "claudeRead", "pageId": page.page_id });
            let Ok(state) = gx_rpc(None, "/api/sharing", request).await else {
                continue;
            };
            let making = state["job"]["state"] == "making";
            made |= making;
            let busy = making || state["looking"] == true;
            let window = WINDOWS.with_borrow(|windows| windows.get(&page.page_id)?.upgrade());
            cx.update(|cx| match window {
                Some(window) => window.update(cx, |window, cx| {
                    window.claude.hear(state);
                    window.fit.refit();
                    cx.notify();
                }),
                None if made && !busy => say_how_it_went(&page, remote.clone(), &state, cx),
                None => {}
            });
            if !busy {
                break;
            }
        }
        FOLLOWED.with_borrow_mut(|followed| followed.remove(&page.page_id));
    })
    .detach();
}

fn say_how_it_went(
    page: &SharedPage,
    remote: Option<GpuiRemoteGxserverRequestTarget>,
    state: &Value,
    cx: &mut App,
) {
    let Some(app) = crate::app::pending_actions::first_app(cx) else {
        return;
    };
    let job = &state["job"];
    let url = state["copy"]["url"].as_str().map(str::to_string);
    let only_you = state["copy"]["access"] == "owner";
    let (level, title, description) = match (job["state"].as_str(), &url) {
        (Some("private"), _) => (
            GpuiAppToastLevel::Warning,
            "The page shows something private",
            format!("{} is not on claude.ai yet.", page.title),
        ),
        (Some("failed"), _) => (
            GpuiAppToastLevel::Warning,
            "The page isn't on claude.ai",
            job["reason"].as_str().unwrap_or_default().to_string(),
        ),
        (_, Some(_)) if only_you => (
            GpuiAppToastLevel::Success,
            "The page is on claude.ai",
            format!("{}. Press Share there to let others in.", page.title),
        ),
        (_, Some(_)) => (
            GpuiAppToastLevel::Success,
            "The page is updated on claude.ai",
            format!("{}. The link is the same.", page.title),
        ),
        // Cancelled.
        (_, None) => return,
    };
    let opens_there = job.is_null() && only_you;
    let page = page.clone();
    let run: Rc<dyn Fn(&mut App)> = Rc::new(move |cx| match &url {
        Some(url) if opens_there => cx.open_url(url),
        _ => open_share_link_popover(
            ShareLinkTarget::Page(page.clone()),
            remote.clone(),
            None,
            cx,
        ),
    });
    let toast = GpuiAppToast {
        copy_text: None,
        id: "share-claude-page".to_string(),
        level,
        title: title.to_string(),
        description: Some(description),
        loading: false,
        persistent: true,
        duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
        action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
            chat: gpui::WeakEntity::new_invalid(),
            command: json!({ "sharePage": Place::Claude.key() }),
            label: Some(
                if opens_there {
                    "Open claude.ai"
                } else {
                    "Open Share"
                }
                .to_string(),
            ),
            clock: Default::default(),
            run: Some(run),
        }))),
        epoch: 0,
    };
    app.update(cx, |app, cx| app.upsert_gpui_app_toast(toast, cx));
}
