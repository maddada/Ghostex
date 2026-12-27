//! The Storage page's calls to each computer's gxserver (`/api/storage*`, relayed to another
//! computer through its tunnel): its state, scans polled until done, Ghostex space, removing what
//! the review lists, and installing the scanner on a computer that lacks it.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use ghostex_gx_protocol::storage_component::{
    GhostexSpace, RefusedPath, RemovalMode, RemoveResult, STORAGE_COMPONENT,
    STORAGE_GHOSTEX_SPACE_ENDPOINT, STORAGE_REMOVE_ENDPOINT, STORAGE_SCAN_ENDPOINT,
    STORAGE_STATE_ENDPOINT, StorageRemoveRequest, StorageScanReply, StorageState,
};
use gpui::Context;
use serde_json::{Value, json};
use web_time::Instant;

use super::model::{InstallPhase, Outcome, ScanPhase, StoragePage, crumbs_to};
use crate::app::gx_store::{GxRpcError, gx_rpc, gx_rpc_with_timeout};

/// How often a running scan is asked how far it got.
const SCAN_POLL: Duration = Duration::from_millis(500);
/// How often an install that waits or runs is read again, and for how long at most.
const INSTALL_POLL: Duration = Duration::from_secs(2);
const INSTALL_WAIT: Duration = Duration::from_secs(11 * 60);
/// Removing many folders on a slow disk takes a while.
const REMOVE_TIMEOUT: Duration = Duration::from_secs(10 * 60);

type Target = Option<crate::GpuiRemoteGxserverRequestTarget>;

impl StoragePage {
    fn target_of(&self, id: &str) -> Target {
        self.computers
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.target.clone())
    }

    /// Lists the computers again and reads the one on screen: its state, then its last scan (the
    /// scanner's cache answers at once) and its Ghostex space. `fresh` walks the disk again.
    pub(crate) fn load(&mut self, fresh: bool, cx: &mut Context<Self>) {
        self.computers = self.list_computers(cx);
        if !self.computers.iter().any(|c| c.id == self.selected) {
            self.selected = "local".into();
        }
        self.load_computer(self.selected.clone(), fresh, cx);
    }

    /// Reads computer `id` as [`Self::load`] does.
    fn load_computer(&mut self, id: String, fresh: bool, cx: &mut Context<Self>) {
        let target = self.target_of(&id);
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(target, STORAGE_STATE_ENDPOINT, json!({})).await;
            let _ = this.update(cx, |this, cx| {
                let state = parse::<StorageState>(answer);
                let installed = state.as_ref().is_ok_and(|state| state.installed);
                if id == "local" {
                    super::presence::note_storage_installed(installed, cx);
                }
                let data = this.data.entry(id.clone()).or_default();
                if let Ok(state) = &state {
                    if matches!(state.phase.as_str(), "downloading" | "installing") {
                        data.install = InstallPhase::Working(state.phase.clone());
                    }
                }
                data.state = Some(state);
                if installed {
                    let view_path = data.view_node().map(|(_, path)| path);
                    let root = data.root.clone();
                    this.scan(id.clone(), root, view_path, fresh, cx);
                    this.load_space(id.clone(), fresh, cx);
                } else {
                    data.phase = ScanPhase::NotInstalled;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Rescan: walks the folder on screen's scan again and keeps the map where it is.
    pub(crate) fn rescan(&mut self, cx: &mut Context<Self>) {
        self.outcome = None;
        self.load(true, cx);
    }

    /// Scans folder `root` (from the cache when it can) and shows it once it is done.
    pub(crate) fn scan_root(&mut self, root: String, fresh: bool, cx: &mut Context<Self>) {
        let id = self.selected.clone();
        self.scan(id, Some(root.clone()), Some(root), fresh, cx);
    }

    /// Starts or joins a scan of `root` (the home folder when `None`) on computer `id`, then asks
    /// every half second until it is done; `show` is the folder to open once it is.
    fn scan(
        &mut self,
        id: String,
        root: Option<String>,
        show: Option<String>,
        fresh: bool,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        self.scan_moves = self.moves;
        let generation = self.generation;
        let target = self.target_of(&id);
        let data = self.data.entry(id.clone()).or_default();
        data.phase = ScanPhase::Scanning(None);
        cx.notify();
        self.poll_scan(id, target, root, show, fresh, generation, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn poll_scan(
        &mut self,
        id: String,
        target: Target,
        root: Option<String>,
        show: Option<String>,
        fresh: bool,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let mut params = json!({ "fresh": fresh });
        if let Some(root) = &root {
            params["root"] = json!(root);
        }
        let request_target = target.clone();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(request_target, STORAGE_SCAN_ENDPOINT, params).await;
            let again = this
                .update(cx, |this, cx| {
                    if this.generation != generation {
                        return false;
                    }
                    let data = this.data.entry(id.clone()).or_default();
                    let reply = match parse::<StorageScanReply>(answer) {
                        Ok(reply) => reply,
                        Err(error) => {
                            data.phase = ScanPhase::Failed(error);
                            cx.notify();
                            return false;
                        }
                    };
                    let again = match reply.state.as_str() {
                        "scanning" => {
                            data.phase = ScanPhase::Scanning(reply.progress);
                            true
                        }
                        "done" => match reply.result {
                            Some(result) => {
                                let separator = data.separator();
                                let key = result.root.clone();
                                let crumbs = show
                                    .as_deref()
                                    .and_then(|path| crumbs_to(&result, path, separator))
                                    .unwrap_or_default();
                                data.scans.insert(key.clone(), Rc::new(result));
                                // The user went elsewhere meanwhile: keep the scan, stay there.
                                if this.moves == this.scan_moves || data.root.is_none() {
                                    data.root = Some(key);
                                    data.crumbs = crumbs;
                                    this.hovered = None;
                                }
                                data.phase = ScanPhase::Done;
                                false
                            }
                            None => {
                                data.phase = ScanPhase::Failed("The scan sent nothing.".into());
                                false
                            }
                        },
                        "notInstalled" => {
                            data.phase = ScanPhase::NotInstalled;
                            if let Some(Ok(state)) = data.state.as_mut() {
                                state.installed = false;
                            }
                            false
                        }
                        _ => {
                            data.phase = ScanPhase::Failed(
                                reply
                                    .error
                                    .unwrap_or_else(|| "The scan stopped.".to_string()),
                            );
                            false
                        }
                    };
                    cx.notify();
                    again
                })
                .unwrap_or(false);
            if !again {
                return;
            }
            cx.background_executor().timer(SCAN_POLL).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.poll_scan(id, target, root, show, false, generation, cx);
                }
            });
        })
        .detach();
    }

    /// Reads computer `id`'s Ghostex space (worktrees, build output, test copies, agent temp).
    fn load_space(&mut self, id: String, refresh: bool, cx: &mut Context<Self>) {
        let target = self.target_of(&id);
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(
                target,
                STORAGE_GHOSTEX_SPACE_ENDPOINT,
                json!({ "refresh": refresh, "livePages": true }),
            )
            .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(space) = parse::<GhostexSpace>(answer) {
                    this.data.entry(id).or_default().space = Some(space);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The review's Move to Trash or Delete permanently: removes what is ticked on the reviewed
    /// computer (the map's folders under the scan's root, Ghostex space items by gxserver's own
    /// rules), then shows what came back and scans again.
    pub(crate) fn remove_reviewed(&mut self, mode: RemovalMode, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_mut() else {
            return;
        };
        if review.busy.is_some() {
            return;
        }
        let ticked: Vec<_> = review
            .items
            .iter()
            .filter(|item| item.checked && item.pick.removable)
            .cloned()
            .collect();
        if ticked.is_empty() {
            return;
        }
        review.busy = Some(mode.clone());
        review.error = None;
        let id = review.computer.clone();
        let target = self.target_of(&id);
        let shown_root = self.data.get(&id).and_then(|data| data.root.clone());
        let (space, map): (Vec<_>, Vec<_>) = ticked.iter().partition(|item| item.pick.space_item);
        let mut requests = Vec::new();
        // A folder may have been selected while another one's scan was on screen, and the scanner
        // removes only what is under the root it is given.
        let mut by_root: BTreeMap<Option<String>, Vec<String>> = BTreeMap::new();
        for item in &map {
            let root = (self.data.get(&id)).and_then(|data| data.scanned_root_of(&item.path));
            by_root.entry(root).or_default().push(item.path.clone());
        }
        for (root, paths) in by_root {
            requests.push(StorageRemoveRequest {
                paths,
                root: root.or_else(|| shown_root.clone()),
                mode: mode.clone(),
            });
        }
        // Ghostex-space items always delete for real (see review.rs), whichever button was pressed.
        if !space.is_empty() {
            requests.push(StorageRemoveRequest {
                paths: space.iter().map(|item| item.path.clone()).collect(),
                root: None,
                mode: RemovalMode::Permanent,
            });
        }
        let reviewed: Vec<String> = ticked.iter().map(|item| item.path.clone()).collect();
        let trashed = mode == RemovalMode::Trash && !map.is_empty();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut freed = 0i64;
            let mut kept: Vec<RefusedPath> = Vec::new();
            let mut error = None;
            for request in requests {
                let params = serde_json::to_value(&request).unwrap_or(Value::Null);
                let answer = gx_rpc_with_timeout(
                    target.clone(),
                    STORAGE_REMOVE_ENDPOINT,
                    params,
                    REMOVE_TIMEOUT,
                )
                .await;
                match parse::<RemoveResult>(answer) {
                    Ok(result) => {
                        freed += result.freed_bytes;
                        kept.extend(result.refused);
                        kept.extend(result.failed);
                    }
                    Err(message) => error = Some(message),
                }
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(message) = error.filter(|_| freed == 0 && kept.is_empty()) {
                    if let Some(review) = this.review.as_mut() {
                        review.busy = None;
                        review.error = Some(message);
                    }
                    cx.notify();
                    return;
                }
                this.review = None;
                let data = this.data.entry(id.clone()).or_default();
                for path in &reviewed {
                    if !kept.iter().any(|refused| &refused.path == path) {
                        data.picks.remove(path);
                    }
                }
                // Other folders' scans may still hold what went; they are asked for again.
                let shown = data.root.clone();
                data.scans.retain(|root, _| shown.as_ref() == Some(root));
                this.outcome = Some(Outcome {
                    computer: id.clone(),
                    freed,
                    trashed,
                    kept,
                });
                // The disk's free space and the map change with it.
                this.load_computer(id, true, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Install on the computer on screen: gxserver answers with the owner's approval request and
    /// installs the scanner itself once they approve; the page reads its state until it is in.
    pub(crate) fn install(&mut self, cx: &mut Context<Self>) {
        let id = self.selected.clone();
        let target = self.target_of(&id);
        let data = self.current_mut();
        if matches!(
            data.install,
            InstallPhase::Asking | InstallPhase::Waiting | InstallPhase::Working(_)
        ) {
            return;
        }
        data.install = InstallPhase::Asking;
        cx.notify();
        let request_target = target.clone();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(
                request_target,
                "/api/extensionComponents",
                json!({ "op": "install", "name": STORAGE_COMPONENT }),
            )
            .await;
            let follow = this
                .update(cx, |this, cx| {
                    let data = this.data.entry(id.clone()).or_default();
                    let follow = match answer {
                        Ok(_) => {
                            data.install = InstallPhase::Working("installing".into());
                            true
                        }
                        Err(error) if needs_approval(&error) => {
                            data.install = InstallPhase::Waiting;
                            true
                        }
                        Err(error) => {
                            data.install = InstallPhase::Failed(error.message);
                            false
                        }
                    };
                    cx.notify();
                    follow
                })
                .unwrap_or(false);
            if follow {
                let _ = this.update(cx, |this, cx| {
                    this.follow_install(id, target, Instant::now(), cx)
                });
            }
        })
        .detach();
    }

    /// Reads the install's progress every two seconds until the scanner is in (then reads the
    /// computer as on opening), it failed, or the approval was never given.
    fn follow_install(
        &mut self,
        id: String,
        target: Target,
        since: Instant,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(INSTALL_POLL).await;
            let answer = gx_rpc(target.clone(), STORAGE_STATE_ENDPOINT, json!({})).await;
            let _ = this.update(cx, |this, cx| {
                let waiting = since.elapsed() < INSTALL_WAIT;
                let data = this.data.entry(id.clone()).or_default();
                // What to do next: read the computer again, ask again, or stop.
                let (reload, again) = match parse::<StorageState>(answer) {
                    Ok(state) if state.installed => {
                        data.install = InstallPhase::None;
                        data.state = Some(Ok(state));
                        (true, false)
                    }
                    Ok(state) if state.phase == "failed" => {
                        data.install = InstallPhase::Failed(
                            state
                                .phase_detail
                                .unwrap_or_else(|| "The download didn't finish.".into()),
                        );
                        (false, false)
                    }
                    Ok(state) => {
                        if matches!(state.phase.as_str(), "downloading" | "installing") {
                            data.install = InstallPhase::Working(state.phase.clone());
                        } else if !waiting {
                            data.install = InstallPhase::None;
                        }
                        (false, waiting)
                    }
                    Err(_) if waiting => (false, true),
                    Err(message) => {
                        data.install = InstallPhase::Failed(message);
                        (false, false)
                    }
                };
                if reload {
                    if id == "local" {
                        super::presence::note_storage_installed(true, cx);
                    }
                    this.load_computer(id, false, cx);
                } else if again {
                    this.follow_install(id, target, since, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Whether gxserver refused the install until the owner approves it.
pub(crate) fn needs_approval(error: &GxRpcError) -> bool {
    error.approval.is_some()
        || matches!(
            error.code.as_deref(),
            Some("approvalRequired" | "approvalPending")
        )
        || error.message.to_lowercase().contains("approv")
}

/// An answer read as `T`, or why not in words.
fn parse<T: serde::de::DeserializeOwned>(answer: Result<Value, GxRpcError>) -> Result<T, String> {
    match answer {
        Ok(value) => serde_json::from_value(value)
            .map_err(|_| "This computer's Ghostex answered in a way this app can't read.".into()),
        Err(error) if error.unanswered => Err("That computer didn't answer.".into()),
        Err(error)
            if error.code.as_deref() == Some("notFound") || error.message.contains("404") =>
        {
            Err("That computer's Ghostex is too old for Storage. Update it first.".into())
        }
        Err(error) => Err(error.message),
    }
}
