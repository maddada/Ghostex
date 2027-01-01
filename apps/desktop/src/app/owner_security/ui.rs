//! The approval notice: a request an agent (or a phone, or the CLI) made on this computer or a
//! connected one shows in the centred notice modal with Deny and Approve (app/notice_modal_host.rs);
//! Approve runs the system prompt and signs it for that computer's gxserver. The notice goes when
//! the request is decided anywhere (here, on the phone) or expires.

use ghostex_gx_protocol::approval::{ApprovalRequest, SensitiveAction};

use super::Transport;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::device_checks::{
    mesh_asked::ON_THE_CARD, mesh_phones, phone_check,
};
use crate::app::window::toast::{GpuiAppToast, GpuiAppToastAction, GpuiAppToastLevel};

// CDXC:Security 2026-12-21 WHY: #2006. A request can arrive before the connection or
// owner session is ready. A notice pointing elsewhere isn't an Approve card. Retry on
// renewal without repeating that notice or reviving a request that ended during the check.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Delivery {
    NoticeOnly { asked: bool },
    Shown,
    Ended,
}

static SEEN_REQUESTS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, Delivery>>,
> = std::sync::LazyLock::new(Default::default);

fn deliveries() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, Delivery>> {
    SEEN_REQUESTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn card_id(machine_id: Option<&str>, request_id: &str) -> String {
    format!(
        "security-approval-{}-{request_id}",
        machine_id.unwrap_or("local")
    )
}

/*
CDXC:RemotePairing 2026-11-09 WHY:
User, about the phone's pairing card: "i don't understand as a user what the heck I need to do
here". The phone now says that Ghostex on the computer shows "Approve this phone?" with the same
three words, so a phone's pairing request is titled that here instead of the generic
"Approval needed" (a computer asking to connect through Easy Connect reads "Approve this
computer?"). gxserver writes the summary: a phone's starts with "Pair", a computer's with "Let".
*/
/// Why a card's Approve or Deny didn't go through.
enum Decided {
    /// A newer request replaced the card's ([`super::CardRequest::Moved`]).
    Moved(ApprovalRequest),
    /// The request no longer waits; the plain words why.
    Gone(String),
    /// gxserver or the prompt refused.
    Failed(String),
}

/// What a card's decision did: the unlock card let this app in with its old owner key.
const UNLOCKED: bool = true;

/*
CDXC:RemotePairing 2026-12-25 DECISION:
User, connecting two Macs from the phone: "I didn't see approval on the PC. Maybe it appeared on the PC and then went away right away because I approved on my phone with the fingerprint". A request the phone is answering (`phoneAnswersUntilMs`, server/src/remote_access/pairing_code.rs) shows no card while it does; unanswered, its card comes after that and stays.
*/
/// The longest a card waits for the phone, whatever the other computer's clock says.
const LONGEST_PHONE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The cards held back for the phone now, by card id.
fn held_for_phone() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static HELD: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::LazyLock::new(Default::default);
    HELD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// How long `request`'s card waits for the phone; `None` to show it now.
fn phone_answers_for(request: &ApprovalRequest, now_ms: u64) -> Option<std::time::Duration> {
    let left = request.phone_answers_until_ms?.checked_sub(now_ms)?;
    (left > 0).then(|| std::time::Duration::from_millis(left).min(LONGEST_PHONE_WAIT))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// The notice's title: what the person is asked to approve.
fn approval_title(request: &ApprovalRequest) -> &'static str {
    if request.action == SensitiveAction::RaiseCloudLimit {
        return match request.target.as_deref() {
            Some(ghostex_gx_protocol::approval::CLOUD_BOX_WITHOUT_PRICE) => "Start a cloud box?",
            _ => "Raise the cloud box limit?",
        };
    }
    if request.action == SensitiveAction::UseCloudBoxes {
        return "Use a box for this project?";
    }
    if request.action == SensitiveAction::OutsideAppMessage {
        return "Send this app's message?";
    }
    if request.action != SensitiveAction::PairingApproveDevice {
        return "Approval needed";
    }
    // The same question the Connect a phone window asks (CDXC:RemotePairing 2026-11-10 in
    // window/connect_device_modal.rs).
    if request.summary.starts_with("Pair ") {
        "Is this your phone?"
    } else {
        "Is this your computer?"
    }
}

impl GhostexGpuiApp {
    /// `approvalRequestsChanged` from this computer's gxserver (`machine_id: None`) or a
    /// connected computer's.
    pub(crate) fn owner_security_on_approval_change(
        &mut self,
        machine_id: Option<String>,
        change: &str,
        request: Option<ApprovalRequest>,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(request) = request else {
            return;
        };
        let id = card_id(machine_id.as_deref(), &request.id);
        if change != "requested" {
            self.owner_security_end_phone_ask(&request.id, cx);
            held_for_phone().remove(&id);
            if change == "expired" && machine_id.is_none() {
                self.connect_device_request_ended(&request.id, cx);
            }
        } else if let Some(wait) = phone_answers_for(&request, now_ms()) {
            self.owner_security_hold_for_phone(machine_id, request, wait, cx);
            return;
        }
        if machine_id.is_none() && change == "requested" {
            if mesh_phones::has_to_read(&request) {
                self.owner_security_read_other_computers(request, cx);
                return;
            }
            if let Some(named) = mesh_phones::already_approved(&request) {
                self.owner_security_let_phone_in(request, named, cx);
                return;
            }
        } else if change != "approved" {
            mesh_phones::forget(&request.id);
        }
        let remote_owner_ask =
            machine_id.is_some() && request.action == SensitiveAction::AddApproverKey;
        if !remote_owner_ask && change == "requested" {
            deliveries().insert(request.id.clone(), Delivery::Shown);
        }
        if change != "requested" {
            if remote_owner_ask {
                deliveries().insert(request.id.clone(), Delivery::Ended);
            }
            // That computer let this app act as the owner there: open the owner session now.
            if change == "approved" && super::asks_for_this_app(&request) {
                // This computer's own owner let this app in here (m7-arch's app on m7-arch).
                if machine_id.is_none() {
                    super::note_owner_key_approved(&Transport::Local);
                }
                if let Some(target) = machine_id
                    .as_deref()
                    .and_then(|machine| self.gpui_remote_gxserver_request_target(machine))
                {
                    super::note_owner_key_approved(&Transport::Remote(target.clone()));
                    #[cfg(not(ghostex_web))]
                    self.finish_joins_once_let_in(target, cx);
                    // Its requests that were notices ("Approve on …") can be approved here now.
                    self.owner_security_show_pending_requests(machine_id.clone(), cx);
                }
                // The new manager is told (Q-4B: "and the new owner is told").
                let computer = machine_id
                    .as_deref()
                    .and_then(crate::app::helpers::gpui_remote_machine_name_from_settings)
                    .unwrap_or_else(super::this_computer_name);
                self.upsert_gpui_app_toast(
                    GpuiAppToast {
                        id: format!("security-manages-{}", machine_id.as_deref().unwrap_or("local")),
                        level: GpuiAppToastLevel::Success,
                        title: format!("{} now manages {computer}", super::this_computer_name()),
                        description: Some(format!(
                            "You can show {computer}'s pairing code and approve its new phones and computers from here."
                        )),
                        copy_text: None,
                        action: None,
                        loading: false,
                        persistent: false,
                        duration_ms: 8000,
                        epoch: 0,
                    },
                    cx,
                );
            }
            self.remove_gpui_app_toast(&id, cx);
            // Shown through another entry of the same computer (`owner_security_show_card`).
            if let Some(machine) = machine_id.as_deref() {
                for sibling in crate::app::remote_conn::connected_computers::gpui_remote_machines_sharing_server_id(machine) {
                    self.remove_gpui_app_toast(&card_id(Some(&sibling), &request.id), cx);
                }
            }
            return;
        }
        // The app's own clicks are approved right where they happen (`approve_own_call`); its
        // background work shows its own card (`owner_security_show_waiting_request`). Another
        // computer's app acting as the owner here is someone else asking, and shows.
        if super::asked_by_this_app(&request) || super::asks_for_this_app(&request) {
            return;
        }
        // The Connect a phone window shows a pairing request itself, words and Approve included:
        // one place for one request (CDXC:RemotePairing 2026-11-10 in
        // window/connect_device_modal.rs). Its notice comes back if the window closes first.
        if machine_id.is_none()
            && request.action
                == ghostex_gx_protocol::approval::SensitiveAction::PairingApproveDevice
            && self.native_app_modal_kind()
                == Some(crate::app::model::GpuiAppModalKind::RemoteSetup)
        {
            return;
        }
        self.owner_security_show_card(machine_id, request, cx);
    }

    /// Shows `request`'s card once `wait` has passed, unless it was answered meanwhile. From then
    /// on it stays like any other card, until it is answered or expires.
    fn owner_security_hold_for_phone(
        &mut self,
        machine_id: Option<String>,
        mut request: ApprovalRequest,
        wait: std::time::Duration,
        cx: &mut gpui::Context<Self>,
    ) {
        let id = card_id(machine_id.as_deref(), &request.id);
        if !held_for_phone().insert(id.clone()) {
            return;
        }
        request.phone_answers_until_ms = None;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                if held_for_phone().remove(&id) {
                    this.owner_security_on_approval_change(
                        machine_id,
                        "requested",
                        Some(request),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// A phone's pairing card also names the other computers it can use then: shows it once those
    /// are known.
    fn owner_security_read_other_computers(
        &mut self,
        request: ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            if mesh_phones::read(cx.background_executor(), &request).await {
                let _ = this.update(cx, |this, cx| {
                    this.owner_security_on_approval_change(None, "requested", Some(request), cx);
                });
            }
        })
        .detach();
    }

    /// The phone whose pairing was approved here just now asks for the computers `named` on that
    /// card, so the same Approve stands for this. When that doesn't work, it gets its own card.
    fn owner_security_let_phone_in(
        &mut self,
        request: ApprovalRequest,
        named: Vec<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        let asked = self.asked_mesh_change(&request, None, None).named(named);
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            if let Err(error) = asked.approve(&executor).await {
                log::info!("a phone that was just paired is asked about again: {error}");
                let _ = this.update(cx, |this, cx| {
                    this.owner_security_show_card_again(None, Transport::Local, request, cx);
                });
            }
        })
        .detach();
    }

    /// Takes down this computer's notice for request `request_id` (the Connect a phone window shows
    /// it now); it is still waiting, so it comes back when that window closes.
    pub(crate) fn owner_security_hide_local_card(
        &mut self,
        request_id: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        self.remove_gpui_app_toast(&card_id(None, request_id), cx);
    }

    /*
    CDXC:Security 2026-11-17 FIX:
    The user ran `ghostex computer-code` on their headless Windows PC and no card came on the Mac for about ten minutes, until the Mac app restarted and listed what waited there. A connected computer's request shows from its `approvalRequestsChanged` event, and its waiting requests are listed only when its stream goes live, so a missed event (or a card queued behind another) left nothing until the next restart. The renewal (once a minute) now also lists each connected computer's waiting requests and shows any this app never showed; one already shown isn't raised again, so a card the user closed stays closed.
    */
    /// Requests still waiting on `machine_id` that this app never showed (their event was missed):
    /// shown now, once each.
    pub(crate) fn owner_security_show_missed_requests(
        &mut self,
        machine_id: String,
        requests: Vec<ApprovalRequest>,
        cx: &mut gpui::Context<Self>,
    ) {
        let missed: Vec<ApprovalRequest> = {
            let seen = deliveries();
            requests
                .into_iter()
                .filter(|request| {
                    matches!(
                        seen.get(&request.id),
                        None | Some(Delivery::NoticeOnly { .. })
                    )
                })
                .collect()
        };
        for request in missed {
            self.owner_security_on_approval_change(
                Some(machine_id.clone()),
                "requested",
                Some(request),
                cx,
            );
        }
    }

    /*
    CDXC:Security 2026-11-26 FIX:
    Review of d8ef5c609 (L6): a bad `GHOSTEX_OWNER_KEYS_STORE` (an unknown value, `file` without a usable GHOSTEX_HOME) or a test copy's home started without it makes every key call fail, and the start only wrote an info log, so nobody learned why the app couldn't act as the owner. The first time this computer's stream goes live, such a problem shows once as a warning toast.
    */
    /// Once per run: a warning when no key can be used at all (`ghostex_owner_keys::store_problem`).
    fn owner_security_warn_unusable_key_store(&mut self, cx: &mut gpui::Context<Self>) {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if WARNED.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        let Some(problem) = ghostex_owner_keys::store_problem() else {
            return;
        };
        log::warn!("owner keys unusable: {problem}");
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: "security-key-store-unusable".to_string(),
                level: GpuiAppToastLevel::Warning,
                title: "Ghostex can't use its keys".to_string(),
                description: Some(format!(
                    "{problem}. Pairing and approvals on this computer won't work until it is started again without this problem."
                )),
                copy_text: None,
                action: None,
                loading: false,
                persistent: true,
                duration_ms: 0,
                epoch: 0,
            },
            cx,
        );
    }

    /// This computer's pairing requests still waiting show as notices: the Connect a phone window,
    /// which showed them, went away.
    pub(crate) fn owner_security_show_pending_pairing_requests(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        let listed = cx
            .background_executor()
            .spawn(async move { super::pending_requests(&Transport::Local) });
        cx.spawn(async move |this, cx| {
            let requests = listed.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                for request in requests.into_iter().filter(|request| {
                    request.action
                        == ghostex_gx_protocol::approval::SensitiveAction::PairingApproveDevice
                }) {
                    this.owner_security_on_approval_change(None, "requested", Some(request), cx);
                }
            });
        })
        .detach();
    }

    /// A computer's stream went live (`machine_id: None` for this one): its requests still
    /// waiting show as cards, including any whose event this app missed (CDXC:Security
    /// 2026-11-09 at `owner_security::pending_requests`), and cards for requests no longer
    /// waiting there go (CDXC:Security 2026-11-10 at `owner_security::card_request`).
    pub(crate) fn owner_security_show_pending_requests(
        &mut self,
        machine_id: Option<String>,
        cx: &mut gpui::Context<Self>,
    ) {
        if machine_id.is_none() {
            self.owner_security_warn_unusable_key_store(cx);
        }
        let transport = match machine_id.as_deref() {
            None => Transport::Local,
            Some(machine) => match self.gpui_remote_gxserver_request_target(machine) {
                Some(target) => Transport::Remote(target),
                None => return,
            },
        };
        let listed = cx
            .background_executor()
            .spawn(async move { super::pending_requests(&transport) });
        cx.spawn(async move |this, cx| {
            let Some(requests) = listed.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                // A card whose request no longer waits there (it lapsed or was answered while this
                // app was away, or gxserver restarted without it) goes; the rest show again.
                let prefix = card_id(machine_id.as_deref(), "");
                let live: std::collections::HashSet<String> = requests
                    .iter()
                    .map(|request| card_id(machine_id.as_deref(), &request.id))
                    .collect();
                let stale: Vec<String> = this
                    .app_notices
                    .queue
                    .iter()
                    .chain(this.app_toasts.iter())
                    .map(|toast| toast.id.clone())
                    .filter(|id| {
                        // `apr_` and 16 characters: never another computer's whose id starts alike.
                        id.strip_prefix(&prefix)
                            .is_some_and(|rest| rest.starts_with("apr_") && rest.len() == 20)
                            && !live.contains(id)
                    })
                    .collect();
                for id in stale {
                    let ended = id.strip_prefix(&prefix).unwrap_or_default();
                    this.owner_security_end_phone_ask(ended, cx);
                    this.remove_gpui_app_toast(&id, cx);
                }
                for request in requests {
                    this.owner_security_on_approval_change(
                        machine_id.clone(),
                        "requested",
                        Some(request),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// The card for a request the app's own background work waits on (a connected computer's
    /// renewal, `remote_conn/connected_computers.rs`): shown once, whoever made it, since that
    /// work never shows the system prompt.
    pub(crate) fn owner_security_show_waiting_request(
        &mut self,
        machine_id: Option<String>,
        request: &ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        // Once per request: a card the user closed doesn't come back on the next renewal.
        static SHOWN: std::sync::Mutex<Option<std::collections::HashSet<String>>> =
            std::sync::Mutex::new(None);
        let first = SHOWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(Default::default)
            .insert(card_id(machine_id.as_deref(), &request.id));
        if first {
            self.owner_security_show_card(machine_id, request.clone(), cx);
        }
    }

    /// The card for a request: with Approve where this app can answer it (this computer, or a
    /// connected one where it acts as the owner with its approver key), else a notice naming where
    /// to approve it (CDXC:Security 2026-11-10 at `owner_security::answerer`).
    fn owner_security_show_card(
        &mut self,
        machine_id: Option<String>,
        request: ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        // It stands in the Inbox of its chat, and nothing waits for the answer
        // (server/src/autopilot/held.rs).
        if request.action == SensitiveAction::AutopilotHeldStep {
            return;
        }
        let Some(machine) = machine_id.clone() else {
            self.owner_security_show_approvable_card(None, request, cx);
            return;
        };
        /*
        CDXC:Security 2026-11-17 FIX:
        The user's Windows PC was in Settings > Devices twice (over SSH, where this app is one of its owners, and through Easy Connect, added later with a key it never approved). Each entry showed that computer's requests: one as a card with Approve, one as "Approve on M7-Desktop", which sent the user to the Windows screen they never use. A request now shows once, through the first entry (by id) of that computer that can approve it, or as one notice when none can; each entry works out the same one, and showing it takes down the others' card for that request.
        */
        let siblings =
            crate::app::remote_conn::connected_computers::gpui_remote_machines_sharing_server_id(
                &machine,
            );
        let targets: Vec<_> = siblings
            .iter()
            .filter_map(|sibling| {
                self.gpui_remote_gxserver_request_target(sibling)
                    .map(|target| (sibling.clone(), target))
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let checked = cx.background_executor().spawn({
            let request = request.clone();
            async move {
                let mut first_elsewhere = None;
                for (sibling, target) in targets {
                    match super::answerer_for(&Transport::Remote(target), &request) {
                        super::Answerer::ThisApp => return (sibling, super::Answerer::ThisApp),
                        elsewhere => {
                            first_elsewhere.get_or_insert((sibling, elsewhere));
                        }
                    }
                }
                first_elsewhere.expect("at least one entry was checked")
            }
        });
        cx.spawn(async move |this, cx| {
            let (chosen, answerer) = checked.await;
            let _ = this.update(cx, |this, cx| {
                if request.action == SensitiveAction::AddApproverKey {
                    if super::asked_by_this_app(&request) || super::asks_for_this_app(&request) {
                        return;
                    }
                    let mut seen = deliveries();
                    let next = match &answerer {
                        super::Answerer::ThisApp => Delivery::Shown,
                        super::Answerer::Elsewhere { asked, .. } => {
                            Delivery::NoticeOnly { asked: *asked }
                        }
                    };
                    match (seen.get(&request.id), next) {
                        (Some(Delivery::Ended), _) => return,
                        // Update the notice after Ask to manage. Otherwise only upgrade to a card.
                        (
                            Some(Delivery::NoticeOnly { asked: false }),
                            Delivery::NoticeOnly { asked: true },
                        ) => {}
                        (Some(_), Delivery::NoticeOnly { .. }) => return,
                        _ => {}
                    }
                    seen.insert(request.id.clone(), next);
                }
                for sibling in &siblings {
                    if *sibling != chosen {
                        this.remove_gpui_app_toast(&card_id(Some(sibling), &request.id), cx);
                    }
                }
                match answerer {
                    super::Answerer::ThisApp => {
                        this.owner_security_show_approvable_card(Some(chosen), request, cx)
                    }
                    super::Answerer::Elsewhere {
                        devices,
                        asked,
                        note,
                        can_ask,
                    } => this.owner_security_show_approve_elsewhere(
                        &chosen,
                        &request,
                        &devices,
                        asked,
                        note.as_deref(),
                        can_ask,
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /*
    CDXC:Security 2026-11-20 FIX:
    The user pasted M7-Desktop's computer code on m7-arch and the Mac showed "M7-Desktop asks for your approval … Approve it in Ghostex on …" with nothing to click: the Mac could approve nothing there (it was added again, CDXC:Security 2026-11-20 in re_added.rs), and asking to be let in waits for the user's own click (CDXC:Security 2026-11-17 at `ensure_owner_session`), which no notice offered. The user (11.12.0): "when the Mac truly can't approve, the notice offers a real 'Let <this Mac> manage <computer>?' action that starts the normal owner enrollment (the user's click and the owner flow decide; nothing auto-approves)." Its button asks there once (`owner_security::ask_to_manage`): that computer's owners get the "Let <this Mac> manage <computer>?" card with its key words, which the notice then names; where this app still holds a key that computer lists (an entry removed and added again, the old shared key), the unlock card shows too, and only its own Approve signs.
    */
    /// A connected computer's request this app can't answer: a notice (no Approve) that says what
    /// it asks and where to approve it; it goes when the request is answered there. `can_ask`: it
    /// offers to ask that computer to let this app in.
    #[allow(clippy::too_many_arguments)]
    fn owner_security_show_approve_elsewhere(
        &mut self,
        machine_id: &str,
        request: &ApprovalRequest,
        devices: &[String],
        asked: bool,
        note: Option<&str>,
        can_ask: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let computer = crate::app::helpers::gpui_remote_machine_name_from_settings(machine_id)
            .unwrap_or_else(|| machine_id.to_string());
        // The ask as its own card words it ("Let m7-arch connect to M7-Desktop?").
        let summary = ghostex_gx_protocol::plain_ask::plain_ask(request, &computer)
            .map(|ask| ask.question)
            .unwrap_or_else(|| format!("{}.", request.summary.trim().trim_end_matches('.')));
        let where_to = match devices {
            [] => format!("in Ghostex on the computer or phone that owns {computer}"),
            several => format!("in Ghostex on {}", several.join(" or ")),
        };
        let then = if asked {
            format!(
                " To answer {computer}'s asks from here next time, approve \"Let {} manage {computer}?\" there too.",
                super::this_computer_name()
            )
        } else {
            String::new()
        };
        let then = match note.filter(|note| !note.is_empty()) {
            Some(note) => format!("{then} {note}"),
            None => then,
        };
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: card_id(Some(machine_id), &request.id),
                level: GpuiAppToastLevel::Info,
                // Not "Approve on {computer}": its owners may all be elsewhere (a headless
                // computer, CDXC:Security 2026-11-17 at `approvers_here` in gxserver).
                title: format!("{computer} asks for your approval"),
                description: Some(format!("{summary} Approve it {where_to}.{then}")),
                copy_text: None,
                action: can_ask.then(|| GpuiAppToastAction::AskToManage {
                    label: format!("Let {} manage {computer}", super::this_computer_name()),
                    machine_id: machine_id.to_string(),
                    request: Box::new(request.clone()),
                }),
                loading: false,
                persistent: true,
                duration_ms: 0,
                epoch: 0,
            },
            cx,
        );
    }

    /// The notice's "Let <this computer> manage <that computer>" (CDXC:Security 2026-11-20 at
    /// `owner_security_show_approve_elsewhere`): asks there once, shows the unlock card where an
    /// old key of this app may let it in, and shows `request` again, now approvable here or naming
    /// the ask's key words.
    pub(crate) fn owner_security_ask_to_manage(
        &mut self,
        machine_id: String,
        request: ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(target) = self.gpui_remote_gxserver_request_target(&machine_id) else {
            self.dispatch_gpui_workspace_action_toast(
                "warning",
                "Computer not connected",
                "Connect to that computer again, then ask.",
                cx,
            );
            return;
        };
        let computer = crate::app::helpers::gpui_remote_machine_name_from_settings(&machine_id)
            .unwrap_or_else(|| machine_id.clone());
        let asked = cx.background_executor().spawn(async move {
            let asked = super::ask_to_manage(&target, None);
            let offer = asked
                .as_ref()
                .ok()
                .and_then(|_| super::old_key_unlock_offer(&target));
            (asked, offer)
        });
        cx.spawn(async move |this, cx| {
            let (asked, offer) = asked.await;
            let _ = this.update(cx, |this, cx| match asked {
                Ok(_) => {
                    if let Some(offer) = offer {
                        this.owner_security_show_unlock_card(machine_id.clone(), offer, cx);
                    }
                    this.owner_security_show_card(Some(machine_id), request, cx);
                }
                Err(error) => this.dispatch_gpui_workspace_action_toast(
                    "warning",
                    &format!("Couldn't ask {computer}"),
                    &error,
                    cx,
                ),
            });
        })
        .detach();
    }

    /// The card that lets this app in on a locked connected computer with its old shared owner
    /// key, once per request; only its Approve signs with that key (CDXC:Security 2026-11-17 at
    /// `owner_security::approve_with_shared_owner_key`).
    pub(crate) fn owner_security_show_unlock_card(
        &mut self,
        machine_id: String,
        request: ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        static SHOWN: std::sync::Mutex<Option<std::collections::HashSet<String>>> =
            std::sync::Mutex::new(None);
        let id = card_id(Some(&machine_id), &request.id);
        let first = SHOWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(Default::default)
            .insert(id.clone());
        let Some(target) = self.gpui_remote_gxserver_request_target(&machine_id) else {
            return;
        };
        if !first {
            return;
        }
        let (title, description) = super::old_key_unlock_card(&target, &request);
        let computer = crate::app::helpers::gpui_remote_machine_name_from_settings(&machine_id)
            .unwrap_or_else(|| machine_id.clone());
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id,
                level: GpuiAppToastLevel::Warning,
                title,
                description: Some(description),
                copy_text: None,
                action: Some(GpuiAppToastAction::SecurityApproval {
                    request: Box::new(request),
                    deny: false,
                    machine_id: Some(machine_id),
                    computer: Some(computer),
                    // This Mac's own key: this Mac's own switch (second review, finding 6).
                    require_presence: super::plain::this_computer_requires_presence(),
                }),
                loading: false,
                persistent: true,
                duration_ms: 0,
                epoch: 0,
            },
            cx,
        );
    }

    /// The card of a phone that asks to use all computers waits until this app and the phone have
    /// the same PIN.
    fn owner_security_show_phone_ask(
        &mut self,
        machine_id: Option<String>,
        request: ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        let target = match machine_id.as_deref() {
            None => None,
            Some(machine) => match self.gpui_remote_gxserver_request_target(machine) {
                Some(target) => Some(target),
                None => return,
            },
        };
        let in_front = cx.active_window().is_some();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let machine = machine_id.as_deref();
            let shows = phone_check::with_pin(&executor, target, machine, in_front, &request).await;
            let shown = matches!(shows, phone_check::Shows::Card(_));
            let _ = this.update(cx, |this, cx| match shows {
                phone_check::Shows::Card(request) => {
                    this.owner_security_show_approvable_card(machine_id, request, cx);
                }
                phone_check::Shows::Notice(why) => {
                    this.owner_security_say_about_phone(machine_id.as_deref(), &request, why, cx);
                }
                phone_check::Shows::Nothing => {}
            });
            if shown {
                // It goes in time even if that computer never says that the ask ran out.
                executor.timer(phone_check::left(&request.id)).await;
                let _ = this.update(cx, |this, cx| {
                    this.owner_security_end_phone_ask(&request.id, cx);
                });
            }
        })
        .detach();
    }

    /// The phone's ask `request_id` ended: its card goes at once, whichever entry of that computer
    /// it came through, so the next one never moves up into its place.
    fn owner_security_end_phone_ask(&mut self, request_id: &str, cx: &mut gpui::Context<Self>) {
        if !phone_check::end(request_id) {
            return;
        }
        let cards: Vec<String> = self
            .app_notices
            .queue
            .iter()
            .chain(self.app_toasts.iter())
            .map(|toast| toast.id.clone())
            .filter(|id| id.starts_with("security-approval-") && id.ends_with(request_id))
            .collect();
        for card in cards {
            self.remove_gpui_app_toast(&card, cx);
        }
    }

    /// Why a phone's ask has no card in this app. It goes when the ask ends.
    fn owner_security_say_about_phone(
        &mut self,
        machine_id: Option<&str>,
        request: &ApprovalRequest,
        why: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let phone = request
            .mesh_change
            .as_ref()
            .map(|asked| ghostex_gx_protocol::plain_ask::one_line(&asked.phone))
            .unwrap_or_default();
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id: card_id(machine_id, &request.id),
                level: GpuiAppToastLevel::Info,
                title: ghostex_i18n::tr_args(
                    "{phone} asks to use all your computers",
                    &[("phone", &phone)],
                ),
                description: Some(why),
                copy_text: None,
                action: None,
                loading: false,
                persistent: true,
                duration_ms: 0,
                epoch: 0,
            },
            cx,
        );
    }

    fn owner_security_show_approvable_card(
        &mut self,
        machine_id: Option<String>,
        request: ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        if phone_check::needs_pin(&request) {
            self.owner_security_show_phone_ask(machine_id, request, cx);
            return;
        }
        let id = card_id(machine_id.as_deref(), &request.id);
        // The notice modal draws the request's own words with who asked and on which computer
        // (app/notice_modal_host.rs `notice_item`); the description is that line for any other
        // reader of the toast.
        let mut description = request.summary.clone();
        if let Some(detail) = request
            .detail
            .as_deref()
            .filter(|detail| !detail.is_empty())
        {
            description.push_str(". ");
            description.push_str(detail);
        }
        let computer = machine_id.as_deref().map(|machine| {
            crate::app::helpers::gpui_remote_machine_name_from_settings(machine)
                .unwrap_or_else(|| machine.to_string())
        });
        let require_presence = request.action.is_executor_setup()
            || match machine_id.as_deref() {
                None => super::plain::asks_presence_first(&Transport::Local),
                Some(machine) => self
                    .gpui_remote_gxserver_request_target(machine)
                    .is_none_or(|target| {
                        super::plain::asks_presence_first(&Transport::Remote(target))
                    }),
            };
        self.upsert_gpui_app_toast(
            GpuiAppToast {
                id,
                level: GpuiAppToastLevel::Warning,
                title: approval_title(&request).to_string(),
                description: Some(description),
                copy_text: None,
                action: Some(GpuiAppToastAction::SecurityApproval {
                    request: Box::new(request),
                    deny: false,
                    machine_id,
                    computer,
                    require_presence,
                }),
                loading: false,
                persistent: true,
                duration_ms: 0,
                epoch: 0,
            },
            cx,
        );
    }

    /// Approve (the system prompt, then the signature) or Deny on an approval card.
    pub(crate) fn owner_security_decide(
        &mut self,
        request: &ApprovalRequest,
        deny: bool,
        machine_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) {
        self.owner_security_decision_on_card(request, deny, machine_id, cx)
            .detach();
    }

    /// The same, done once that computer has answered: true when it took the answer, which else
    /// said why. The card's other way to say yes is picked in the request's `decided_choice`.
    pub(crate) fn owner_security_decision(
        &mut self,
        request: &ApprovalRequest,
        deny: bool,
        machine_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<bool> {
        // An Inbox row has the words of the gxserver that lists it, so it can't stand for a change
        // of the user's computers: the ask's own card comes up, worded by this app.
        if !deny && request.action == SensitiveAction::MeshChange {
            let id = card_id(machine_id, &request.id);
            if phone_check::waits(request) {
                let why = ghostex_i18n::tr("Open Ghostex on the phone to go on.").to_owned();
                self.owner_security_say_about_phone(machine_id, request, why, cx);
            } else {
                self.app_notice_bring_back(&id, cx);
                let machine_id = machine_id.map(str::to_owned);
                self.owner_security_show_card(machine_id, request.clone(), cx);
            }
            return gpui::Task::ready(false);
        }
        self.owner_security_decision_on_card(request, deny, machine_id, cx)
    }

    fn owner_security_decision_on_card(
        &mut self,
        request: &ApprovalRequest,
        deny: bool,
        machine_id: Option<&str>,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Task<bool> {
        if deny {
            self.owner_security_end_phone_ask(&request.id, cx);
        }
        let transport = match machine_id {
            None => Transport::Local,
            Some(machine) => match self.gpui_remote_gxserver_request_target(machine) {
                Some(target) => Transport::Remote(target),
                None => {
                    self.dispatch_gpui_workspace_action_toast(
                        "warning",
                        "Computer not connected",
                        "Connect to that computer again, then approve.",
                        cx,
                    );
                    return gpui::Task::ready(false);
                }
            },
        };
        let request = request.clone();
        let card = card_id(machine_id, &request.id);
        let request_id = request.id.clone();
        let computer = machine_id.map(|machine| {
            crate::app::helpers::gpui_remote_machine_name_from_settings(machine)
                .unwrap_or_else(|| machine.to_string())
        });
        let lets_computer_in = matches!(
            request.action,
            ghostex_gx_protocol::approval::SensitiveAction::ComputerGrant
                | ghostex_gx_protocol::approval::SensitiveAction::ComputerRegister
        );
        // Where a server link's first card may have come from, for its link back with the same
        // click (CDXC:ServerLinks 2026-12-05 in owner_security/server_link_back.rs): this computer
        // and every other connected one.
        let link_back_candidates: Vec<Transport> = if !deny
            && ghostex_gx_protocol::plain_ask::server_link_asking_server_id(&request).is_some()
        {
            std::iter::once(Transport::Local)
                .filter(|_| machine_id.is_some())
                .chain(
                    self.remote_gxserver_connections
                        .iter()
                        .filter(|(id, _)| Some(id.as_str()) != machine_id)
                        .map(|(_, connection)| Transport::Remote(connection.request_target())),
                )
                .collect()
        } else {
            Vec::new()
        };
        // Its notices say what to do before approving, so the card comes back while it waits.
        let again = (!deny && request.action == SensitiveAction::MeshChange)
            .then(|| (transport.clone(), request.clone()));
        // A phone's ask to change the mesh: this app signs the change itself.
        let decided = if !deny && request.action == SensitiveAction::MeshChange {
            let machine = match &transport {
                Transport::Local => None,
                Transport::Remote(target) => Some(target.clone()),
            };
            let presence = super::plain::this_computer_requires_presence()
                || super::plain::asks_presence_first(&transport);
            let prompt = presence.then(|| super::plain::prompt_reason(&transport, &request));
            let change = self.asked_mesh_change(&request, machine, prompt);
            let executor = cx.background_executor().clone();
            let waits = executor.spawn(async move { super::card_request(&transport, &request.id) });
            cx.spawn(async move |_, _| {
                match waits.await {
                    super::CardRequest::Waiting => {}
                    super::CardRequest::Moved(newer) => return Err(Decided::Moved(newer)),
                    super::CardRequest::Gone(why) => return Err(Decided::Gone(why)),
                }
                let done = change.approve(&executor).await;
                done.map(|()| !UNLOCKED).map_err(Decided::Failed)
            })
        } else {
            let pressed = std::time::Instant::now();
            cx.background_executor().spawn(async move {
                // The unlock card ("Let this Mac in on …?"): a click after a lost answer finds its
                // request approved, and the key already in there; it still finishes (third review,
                // finding 1), so it skips the "no longer waiting" check.
                if !deny && super::asks_for_this_app(&request) {
                    return super::unlock_with_old_key(&transport, &request)
                        .map(|()| UNLOCKED)
                        .map_err(Decided::Failed);
                }
                match super::card_request(&transport, &request.id) {
                    super::CardRequest::Waiting => {}
                    super::CardRequest::Moved(newer) => return Err(Decided::Moved(newer)),
                    super::CardRequest::Gone(why) => return Err(Decided::Gone(why)),
                }
                if deny && request.action.is_made_on_approval() {
                    // Only the owner's click answers these, a no included: right after a restart
                    // the app isn't signed in as the owner yet, so its token file would be refused.
                    super::door_call(&transport, || super::deny_request(&transport, &request.id))
                } else if deny {
                    super::deny_request(&transport, &request.id)
                } else {
                    super::approve_request(&transport, &request, pressed).map(|()| {
                        // One approval links both ways where this app owns the asking computer too.
                        super::server_link_back::approve_link_back_too_in_background(
                            transport.clone(),
                            request.clone(),
                            link_back_candidates,
                        );
                    })
                }
                .map(|()| !UNLOCKED)
                .map_err(Decided::Failed)
            })
        };
        let machine_id = machine_id.map(str::to_string);
        cx.spawn(async move |this, cx| {
            let outcome = decided.await;
            let taken = outcome.is_ok();
            let _ = this.update(cx, |this, cx| {
                // Its event may never come, and an open ask holds back the next one.
                if !matches!(outcome, Err(Decided::Failed(_))) {
                    this.owner_security_end_phone_ask(&request_id, cx);
                }
                // The unlock card's request may have been asked again: this card goes now.
                if matches!(outcome, Ok(UNLOCKED)) {
                    this.remove_gpui_app_toast(&card, cx);
                }
                // A connected computer waits on this request: send its call now instead of on
                // its next renewal, well inside the approval's two minutes.
                if outcome.is_ok() && lets_computer_in && !deny {
                    this.renew_connected_computers(true, cx);
                }
                if let Err(Decided::Moved(newer)) = outcome {
                    // The newer request's words may differ (a phone's new PIN): its card
                    // shows to be read and approved, never approved for the user.
                    this.remove_gpui_app_toast(&card, cx);
                    this.owner_security_show_card(machine_id.clone(), newer, cx);
                    this.dispatch_gpui_workspace_action_toast(
                        "info",
                        "A newer request",
                        "This request was replaced by a newer one for the same thing. Its card shows now: check it, then approve.",
                        cx,
                    );
                } else if let Err(Decided::Gone(why)) = outcome {
                    this.remove_gpui_app_toast(&card, cx);
                    this.dispatch_gpui_workspace_action_toast("info", "No longer waiting", &why, cx);
                } else if matches!(&outcome, Err(Decided::Failed(error)) if error == ON_THE_CARD) {
                    this.main_card_due(cx);
                } else if let Err(Decided::Failed(error)) = outcome {
                    // Another owner there: name both computers and the card that lets this app in.
                    let error = match computer.as_deref() {
                        Some(computer) if error == super::OWNER_WAITING_ERROR => {
                            super::owner_waiting_message(computer)
                        }
                        _ => error,
                    };
                    this.dispatch_gpui_workspace_action_toast(
                        "warning",
                        if deny {
                            "Couldn't deny it"
                        } else {
                            "Not approved"
                        },
                        &error,
                        cx,
                    );
                    if let Some((transport, request)) = again {
                        this.owner_security_show_card_again(machine_id, transport, request, cx);
                    }
                }
            });
            taken
        })
    }

    fn owner_security_show_card_again(
        &mut self,
        machine_id: Option<String>,
        transport: Transport,
        request: ApprovalRequest,
        cx: &mut gpui::Context<Self>,
    ) {
        let id = request.id.clone();
        let waits = cx
            .background_executor()
            .spawn(async move { super::card_request(&transport, &id) });
        cx.spawn(async move |this, cx| {
            if matches!(waits.await, super::CardRequest::Waiting) {
                let _ = this.update(cx, |this, cx| {
                    this.owner_security_show_card(machine_id, request, cx);
                });
            }
        })
        .detach();
    }
}
