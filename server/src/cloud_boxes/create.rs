//! Create, reuse and resume. The request returns at once with the box `creating`; the steps run in
//! the background, each one a line on the progress card (Q1009) and a `cloudBoxesChanged` push,
//! and the row in the registry follows them so a restart of this gxserver keeps the outcome.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use ghostex_gx_cloud::metadata::BoxMetadata;
use ghostex_gx_protocol::cloud_box::{
    error_codes, BoxBootTicket, CloudBox, CloudBoxBootStep as Step, CloudBoxCreatedBy,
    CloudBoxDraftRef, CloudBoxSessionRow, CloudBoxSize, CloudBoxState,
    CloudBoxStepState as StepState, CloudProviderConnectionState, CloudProviderId, CloudSnapshot,
    CreateParams, CreateResult, ProjectCloudBoxSettings,
};
use rand::Rng;

use super::ops::{Ops, Target};
use super::project::HomeProject;
use super::store::{self, StoredBox};
use super::{boot_steps, events, params, project, registry, runs, snapshots, spend};
use crate::domain::DomainStateError;
use crate::server::AppState;

/// One create at a time decides "is there already a box for this idempotency key", so two
/// retried Sends never make two boxes.
fn create_gate() -> &'static tokio::sync::Mutex<()> {
    static GATE: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn new_id() -> String {
    let mut entropy = [0u8; 16];
    rand::rng().fill_bytes(&mut entropy);
    ghostex_gx_cloud::ids::gx_id_from_entropy(&entropy)
}

/// What the session steps need from the home project and the draft.
#[derive(Clone, Default)]
struct SessionContext {
    draft: Option<CloudBoxDraftRef>,
    repo_url: Option<String>,
    project_name: String,
    project_path: Option<String>,
    settings: ProjectCloudBoxSettings,
    snapshot_id: Option<String>,
    /// A second session on a reused box works in its own worktree.
    worktree: bool,
}

/// The provider a create uses: the one asked for, the snapshot's, the project's, the first
/// connected one, else `local` when it is listed.
fn pick_provider(
    state: &AppState,
    requested: Option<&CloudProviderId>,
    snapshot: Option<&CloudSnapshot>,
    settings: &ProjectCloudBoxSettings,
) -> Result<CloudProviderId, DomainStateError> {
    if let (Some(requested), Some(snapshot)) = (requested, snapshot) {
        if *requested != snapshot.provider {
            return Err(DomainStateError::bad_request(format!(
                "Snapshot {} is on {}, not {}.",
                snapshot.name,
                snapshot.provider.label(),
                requested.label()
            )));
        }
    }
    if let Some(provider) = requested
        .cloned()
        .or_else(|| snapshot.map(|snapshot| snapshot.provider.clone()))
        .or_else(|| settings.provider.clone())
    {
        return Ok(provider);
    }
    for provider in [
        CloudProviderId::Instabox,
        CloudProviderId::Boat,
        CloudProviderId::Agent37,
    ] {
        if super::connect::provider_key(&state.paths, &provider).is_ok() {
            return Ok(provider);
        }
    }
    if super::providers::local_provider_listed(state) {
        return Ok(CloudProviderId::Local);
    }
    Err(params::not_connected(
        "Connect Instabox, Boat or Agent 37 in Settings › Cloud Boxes to start a Cloud Box.",
    ))
}

/// D10: free plans and trials still work; at the plan's box limit the create is refused with a
/// reason and, when there is one, a box of the project the chat can use instead.
fn check_plan_limit(
    state: &AppState,
    provider: &CloudProviderId,
    home_project_id: &str,
) -> Result<(), DomainStateError> {
    let Some(limit) = store::read_provider(&state.paths, provider)?
        .and_then(|stored| stored.row.limits)
        .and_then(|limits| limits.max_boxes)
    else {
        return Ok(());
    };
    let boxes = store::list_boxes(&state.paths)?;
    let rows: Vec<&CloudBox> = boxes.iter().map(|stored| &stored.row).collect();
    match plan_limit_refusal(provider, limit, &rows, home_project_id, |row| {
        registry::is_starting(&row.box_id)
    }) {
        Some(message) => Err(DomainStateError {
            code: error_codes::PLAN_LIMIT,
            message,
        }),
        None => Ok(()),
    }
}

/// Whether a box takes one of the provider's machine slots: it has a machine there, or a create
/// is making one. A box whose create failed before the provider made a machine holds nothing.
fn holds_slot(row: &CloudBox, starting: bool) -> bool {
    match row.state {
        CloudBoxState::Deleted => false,
        _ if row.provider_box_id.is_some() => true,
        CloudBoxState::Failed => false,
        _ => starting || row.state.is_starting(),
    }
}

/// A box the chat's Cloud Box menu offers under Running boxes (`reusable_boxes` in gx-chat-core):
/// not failed, deleting or pending, and with a machine to join.
fn pickable(row: &CloudBox) -> bool {
    row.provider_box_id.is_some()
        && !matches!(
            row.state,
            CloudBoxState::Deleted
                | CloudBoxState::Deleting
                | CloudBoxState::Failed
                | CloudBoxState::Pending
        )
}

/// The refusal at the plan's limit, or `None` while a slot is free. It names a box to use only
/// when the chat can pick it; otherwise it names the box to delete, or says to wait for one that
/// is still being made or deleted.
fn plan_limit_refusal(
    provider: &CloudProviderId,
    limit: u64,
    rows: &[&CloudBox],
    home_project_id: &str,
    starting: impl Fn(&CloudBox) -> bool,
) -> Option<String> {
    let held: Vec<&CloudBox> = rows
        .iter()
        .copied()
        .filter(|row| row.provider == *provider && holds_slot(row, starting(row)))
        .collect();
    if (held.len() as u64) < limit {
        return None;
    }
    let plan = format!(
        "Your {} plan allows {limit} box{} at a time",
        provider.label(),
        if limit == 1 { "" } else { "es" }
    );
    if let Some(row) = held
        .iter()
        .find(|row| row.home_project_id.as_deref() == Some(home_project_id) && pickable(row))
    {
        return Some(format!(
            "{plan}. Use {} for this chat instead (Cloud Box menu › Running boxes), or delete it in Settings › Cloud Boxes first.",
            row.name
        ));
    }
    let names = |rows: &[&&CloudBox]| {
        rows.iter()
            .map(|row| row.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let busy: Vec<&&CloudBox> = held
        .iter()
        .filter(|row| row.state.is_starting() || row.state == CloudBoxState::Deleting)
        .collect();
    let settled: Vec<&&CloudBox> = held
        .iter()
        .filter(|row| !(row.state.is_starting() || row.state == CloudBoxState::Deleting))
        .collect();
    if settled.is_empty() {
        return Some(format!(
            "{plan}, and {} is still starting or being deleted. Try again once it is done.",
            names(&busy)
        ));
    }
    Some(format!(
        "{plan}, and {} holds it. Delete it in Settings › Cloud Boxes first.",
        names(&settled)
    ))
}

/// Where and what a new box is.
struct Chosen {
    home_project: HomeProject,
    snapshot: Option<CloudSnapshot>,
    provider: CloudProviderId,
    size: CloudBoxSize,
}

/// Refuses a box for a project whose folder never goes to one (`runs/keep_here.rs`).
fn check_keep_here(state: &AppState, project: &HomeProject) -> Result<(), DomainStateError> {
    match project.path.as_deref() {
        Some(path) => {
            let db = crate::storage::open_gxserver_database(&state.paths)
                .map_err(|error| params::internal(error.to_string()))?;
            runs::check_chat(&db, path).map_err(DomainStateError::bad_request)
        }
        None => Ok(()),
    }
}

fn choose(state: &AppState, request: &CreateParams) -> Result<Chosen, DomainStateError> {
    let home_project = project::read_home_project(state, &request.project_id)?;
    check_keep_here(state, &home_project)?;
    let snapshot = if request.blank == Some(true) {
        None
    } else {
        snapshots::resolve_for_create(
            &state.paths,
            &home_project.project_key,
            request.snapshot_id.as_deref(),
            request
                .provider
                .as_ref()
                .or(home_project.settings.provider.as_ref()),
            home_project.settings.snapshot_id.as_deref(),
        )?
    };
    let provider = pick_provider(
        state,
        request.provider.as_ref(),
        snapshot.as_ref(),
        &home_project.settings,
    )?;
    if provider == CloudProviderId::Local && !super::providers::local_provider_listed(state) {
        return Err(params::provider_unavailable(
            "The Local (Docker) provider is for development: turn on Show debug UI controls to use it.",
        ));
    }
    if let Some(refusal) = request
        .size
        .as_deref()
        .and_then(|id| ghostex_gx_cloud::prices::refused_size(&provider, id))
    {
        return Err(DomainStateError::bad_request(refusal));
    }
    let size = ghostex_gx_cloud::prices::size_or_default(
        &provider,
        request
            .size
            .as_deref()
            .or(snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.size.as_deref()))
            .or(home_project.settings.size.as_deref()),
    )
    .ok_or_else(|| DomainStateError::bad_request("That provider offers no box sizes."))?;
    Ok(Chosen {
        home_project,
        snapshot,
        provider,
        size,
    })
}

/// The box `request` would make now; `None` when it makes none, or is refused for another reason.
pub(super) fn planned(
    state: &AppState,
    request: &CreateParams,
) -> Result<Option<runs::Start>, DomainStateError> {
    let chosen = choose(state, request)?;
    Ops::for_provider(&state.paths, &chosen.provider)?;
    spend::check_cap(state)?;
    check_plan_limit(state, &chosen.provider, &chosen.home_project.project_id)?;
    let key = request
        .idempotency_key
        .as_deref()
        .filter(|key| !key.is_empty());
    if let Some(key) = key {
        if store::find_box_by_idempotency_key(&state.paths, key)?.is_some() {
            return Ok(None);
        }
    }
    Ok(Some(chosen.start()))
}

impl Chosen {
    fn start(&self) -> runs::Start {
        runs::Start::making(&self.provider, &self.size.id, &self.home_project.name())
    }
}

/// `create`.
pub(super) async fn create(
    state: Arc<AppState>,
    request: CreateParams,
    starter: runs::Starter,
) -> Result<CreateResult, DomainStateError> {
    if let Some(reuse_box_id) = request.reuse_box_id.clone() {
        return reuse(state, request, reuse_box_id, starter).await;
    }
    let chosen = choose(&state, &request)?;
    let start = chosen.start();
    let Chosen {
        home_project,
        snapshot,
        provider,
        size,
    } = chosen;
    let ops = Ops::for_provider(&state.paths, &provider)?;
    spend::check_cap(&state)?;
    check_plan_limit(&state, &provider, &home_project.project_id)?;

    let _gate = create_gate().lock().await;
    let idempotency_key = request
        .idempotency_key
        .clone()
        .filter(|key| !key.is_empty());
    if let Some(key) = idempotency_key.as_deref() {
        if let Some(existing) = store::find_box_by_idempotency_key(&state.paths, key)? {
            return Ok(CreateResult {
                cloud_box: registry::with_overlay_applied(existing.row),
                reused: true,
            });
        }
    }

    let package = if provider == CloudProviderId::Local {
        let home = state.paths.home_dir.clone();
        Some(
            params::blocking(move || -> Result<PathBuf, String> {
                let docker_arch = super::local_provider::docker_arch(&home)?;
                let arch =
                    ghostex_gx_cloud::local::package_arch(&docker_arch).ok_or_else(|| {
                        format!("Docker runs {docker_arch}, which has no Linux gxserver package.")
                    })?;
                super::local_provider::package_dir(arch)
            })
            .await?
            .map_err(params::provider_unavailable)?,
        )
    } else {
        None
    };

    let box_id = new_id();
    runs::begin_chat_box(&state.paths, starter, &box_id, &start)?;
    let meta = BoxMetadata {
        box_id: box_id.clone(),
        project_key: home_project.project_key.clone(),
        home_project_id: Some(home_project.project_id.clone()),
        home_machine_id: Some(state.metadata.server_id.clone()),
        snapshot_id: snapshot
            .as_ref()
            .map(|snapshot| snapshot.snapshot_id.clone()),
        size: Some(size.id.clone()),
        idempotency_key: idempotency_key.clone(),
        created_by: Some(CloudBoxCreatedBy::Computer),
        created_at: Some(super::time::now_iso()),
    };
    let mut row = registry::new_row(
        &box_id,
        provider.clone(),
        &meta.project_key,
        meta.home_project_id.clone(),
    );
    row.snapshot_id = meta.snapshot_id.clone();
    row.size = Some(size.id.clone());
    row.usd_per_hour = size.usd_per_hour;
    row.created_by = meta.created_by.clone();
    row.created_at = meta.created_at.clone();
    store::save_box(
        &state.paths,
        &StoredBox {
            row,
            idempotency_key: idempotency_key.clone(),
            token_sealed: None,
        },
    )?;
    registry::start_progress(&box_id, "create", request.draft.clone());
    registry::set_step(&box_id, Step::CheckCap, StepState::Done, None);
    let first = registry::row(&state.paths, &box_id)?;
    events::broadcast_box(&state, &first);

    let base_image = std::env::var(ghostex_gx_cloud::local::BASE_IMAGE_ENV)
        .ok()
        .filter(|image| !image.trim().is_empty())
        .unwrap_or_else(|| ghostex_gx_cloud::local::BASE_IMAGE.to_string());
    let context = SessionContext {
        draft: request.draft.clone(),
        repo_url: home_project.origin_url(),
        project_name: home_project.name(),
        project_path: home_project.path.clone(),
        settings: home_project.settings.clone(),
        snapshot_id: meta.snapshot_id.clone(),
        worktree: false,
    };
    let provider_snapshot = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.provider_snapshot_id.clone());
    let ticket = boot_steps::ticket(&state, &box_id, &provider, meta.home_project_id.clone());
    // Instabox's free plan refuses any idle pause but its own 30 minutes, so none is sent there;
    // the box's own idle stop (box mode) still follows the setting.
    let idle_minutes = (provider != CloudProviderId::Instabox
        || ghostex_gx_cloud::instabox::plan_sets_idle_pause(
            store::read_provider(&state.paths, &provider)?
                .and_then(|stored| stored.row.plan)
                .as_deref(),
        ))
    .then_some(ticket.idle_stop_minutes);
    let provider_key = idempotency_key.unwrap_or_else(|| format!("ghostex-{box_id}-create"));
    let task_state = state.clone();
    tokio::spawn(async move {
        let target_box = meta.box_id.clone();
        let created = step(&task_state, &target_box, Step::Create, {
            let ops = ops.clone();
            let paths = task_state.paths.clone();
            move || {
                // Kept at once, so a create that fails later still deletes its machine and
                // counts it toward the plan's limit.
                let remember = |provider_box_id: &str| {
                    let _ = registry::update(&paths, &meta.box_id, |stored| {
                        stored.row.provider_box_id = Some(provider_box_id.to_string());
                    });
                };
                ops.create(
                    &meta,
                    provider_snapshot.as_deref(),
                    &size.id,
                    size.vcpus,
                    size.mem_mib,
                    idle_minutes,
                    &provider_key,
                    package.as_deref(),
                    &base_image,
                    &remember,
                )
            }
        })
        .await;
        let Some(provider_box_id) = created else {
            if ops.provider() == CloudProviderId::Agent37 {
                remove_incomplete(&task_state, &target_box, ops).await;
                return;
            }
            // A Ghostex machine the provider still counts (one this computer lost track of)
            // shows in Your boxes, where Delete frees it.
            let reconcile_state = task_state.clone();
            let _ = params::blocking(move || {
                super::reconcile::reconcile(&reconcile_state, &ops).map(|_| ())
            })
            .await;
            return;
        };
        let _ = registry::update(&task_state.paths, &target_box, |stored| {
            stored.row.provider_box_id = Some(provider_box_id.clone());
            stored.row.state = CloudBoxState::Booting;
        });
        let target = Target {
            box_id: target_box,
            provider_box_id,
        };
        finish_boot(
            &task_state,
            ops.clone(),
            target.clone(),
            ticket,
            context,
            true,
        )
        .await;
        if ops.provider() == CloudProviderId::Agent37 {
            remove_incomplete(&task_state, &target.box_id, ops).await;
        }
    });
    Ok(CreateResult {
        cloud_box: first,
        reused: false,
    })
}

// A stopped Agent 37 instance still bills for disk. Only the fresh-create path owns
// this rollback. A failed resume or a second chat must never remove an existing box.
async fn remove_incomplete(state: &Arc<AppState>, box_id: &str, ops: Ops) {
    let Ok(row) = registry::row(&state.paths, box_id) else {
        return;
    };
    let Some(error) = row.progress.and_then(|p| p.error) else {
        return;
    };
    let Some(provider_box_id) = row.provider_box_id else {
        return;
    };
    if !row.sessions.is_empty() {
        return;
    }
    let target = Target {
        box_id: box_id.into(),
        provider_box_id,
    };
    let removed =
        params::blocking(move || ops.delete(&target).or_else(|_| ops.delete(&target))).await;
    let deleted = matches!(removed, Ok(Ok(())));
    let detail = if deleted {
        error
    } else {
        format!(
            "{error} Agent 37 may still charge for this box. Delete it in Settings > Cloud Boxes."
        )
    };
    if deleted {
        super::box_link::drop_link(box_id);
    }
    let _ = registry::update(&state.paths, box_id, |stored| {
        if deleted {
            stored.row.provider_box_id = None;
            stored.token_sealed = None;
            stored.row.tailcat_address = None;
        }
        stored.row.state = CloudBoxState::Failed;
        stored.row.state_detail = Some(detail);
    });
    push(state, box_id).await;
}

/// `create` with `reuseBoxId`: the draft's session starts on an existing box, in its own worktree.
async fn reuse(
    state: Arc<AppState>,
    request: CreateParams,
    box_id: String,
    starter: runs::Starter,
) -> Result<CreateResult, DomainStateError> {
    let row = registry::row(&state.paths, &box_id)?;
    if matches!(row.state, CloudBoxState::Deleted | CloudBoxState::Deleting)
        || row.provider_box_id.is_none()
    {
        return Err(params::wrong_state(format!(
            "{} can't take another session.",
            row.name
        )));
    }
    let home_project = project::read_home_project(&state, &request.project_id)?;
    check_keep_here(&state, &home_project)?;
    let ops = Ops::for_provider(&state.paths, &row.provider)?;
    let target = Target {
        box_id: box_id.clone(),
        provider_box_id: row.provider_box_id.clone().unwrap_or_default(),
    };
    let context = SessionContext {
        draft: request.draft.clone(),
        repo_url: home_project.origin_url(),
        project_name: home_project.name(),
        project_path: home_project.path.clone(),
        settings: home_project.settings.clone(),
        snapshot_id: row.snapshot_id.clone(),
        worktree: true,
    };
    let ticket = boot_steps::ticket(&state, &box_id, &row.provider, row.home_project_id.clone());
    let wake = row.state.wakes_on_send() || row.state == CloudBoxState::Failed;
    if wake {
        runs::begin_chat_box(&state.paths, starter, &box_id, &runs::Start::waking(&row))?;
    }
    registry::start_progress(
        &box_id,
        if wake { "resume" } else { "create" },
        request.draft.clone(),
    );
    registry::set_step(&box_id, Step::CheckCap, StepState::Skipped, None);
    let task_state = state.clone();
    let current = row.state.clone();
    tokio::spawn(async move {
        if wake {
            let resume_ops = ops.clone();
            let resume_target = target.clone();
            let Some(woke) = step(&task_state, &box_id, Step::Create, move || {
                wake_machine(&resume_ops, &resume_target, &current)
            })
            .await
            else {
                return;
            };
            finish_boot(&task_state, ops, target, ticket, context, woke).await;
        } else {
            registry::set_step(&box_id, Step::Create, StepState::Skipped, None);
            registry::set_step(&box_id, Step::Boot, StepState::Skipped, None);
            session_steps(&task_state, &ops, &target, &context).await;
        }
    });
    let row = registry::row(&state.paths, &request.reuse_box_id.unwrap_or_default())?;
    events::broadcast_box(&state, &row);
    Ok(CreateResult {
        cloud_box: row,
        reused: true,
    })
}

async fn push(state: &Arc<AppState>, box_id: &str) {
    if let Ok(row) = registry::row(&state.paths, box_id) {
        events::broadcast_box(state, &row);
    }
}

/// Runs one blocking step as a progress line; a failure also marks the stored row `failed`.
async fn step<T: Send + 'static>(
    state: &Arc<AppState>,
    box_id: &str,
    step: Step,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Option<T> {
    registry::set_step(box_id, step.clone(), StepState::Running, None);
    push(state, box_id).await;
    let result = params::blocking(work)
        .await
        .unwrap_or_else(|error| Err(error.message));
    match result {
        Ok(value) => {
            registry::set_step(box_id, step, StepState::Done, None);
            push(state, box_id).await;
            Some(value)
        }
        Err(message) => {
            // Only bringing the box up fails it; a session's own step keeps its error on the
            // progress card (`registry::step_fails_the_box`).
            if registry::step_fails_the_box(&step) {
                let _ = registry::update(&state.paths, box_id, |stored| {
                    stored.row.state = CloudBoxState::Failed;
                    stored.row.state_detail = Some(message.clone());
                });
            }
            registry::set_step(box_id, step, StepState::Failed, Some(message));
            push(state, box_id).await;
            None
        }
    }
}

/// Wakes a box's machine for a resume. Returns whether this wake started it: `false` when the
/// provider already runs it (a box marked failed by a later step, its sessions still live; no
/// wake is sent, since a provider may refuse to start a running machine) or its state couldn't be
/// read, so a failed boot after it leaves the machine running.
fn wake_machine(ops: &Ops, target: &Target, current: &CloudBoxState) -> Result<bool, String> {
    match ops.get(target) {
        Ok(Some(machine)) if machine.state == CloudBoxState::Running => Ok(false),
        Ok(_) => ops.resume(target, current).map(|()| true),
        Err(_) => ops.resume(target, current).map(|()| false),
    }
}

/// Boot, then the session steps. Used by create and resume. `started_here`: this attempt made or
/// woke the machine, so a failed boot stops it again.
async fn finish_boot(
    state: &Arc<AppState>,
    ops: Ops,
    target: Target,
    ticket: BoxBootTicket,
    context: SessionContext,
    started_here: bool,
) {
    let box_id = target.box_id.clone();
    let boot_ops = ops.clone();
    let boot_target = target.clone();
    let boot_paths = state.paths.clone();
    let Some(result) = step(state, &box_id, Step::Boot, move || {
        boot_steps::install_package(&boot_ops, &boot_target)
            .and_then(|()| boot_steps::boot(&boot_ops, &boot_target, &ticket))
            // The address is saved and later handed to tailcat as an argument: only a real Easy
            // Connect address is kept (review of c1d1a8a3a, finding 3).
            .and_then(|result| match result.tailcat_address.as_deref() {
                Some(address)
                    if !crate::remote_access::server_link_dialer::is_easy_connect_address(
                        address.trim(),
                    ) =>
                {
                    Err("The box answered with an Easy Connect address Ghostex can't use.".to_string())
                }
                _ => Ok(result),
            })
            // A device unpaired while the box was starting goes now (device_removal.rs).
            .inspect(|_| {
                super::device_removal::catch_up_after_boot(
                    &boot_paths,
                    &boot_ops,
                    &boot_target,
                    &ticket,
                )
            })
            // Inside the step, so the box still counts as starting while it is stopped: a send
            // can't wake it under the stop, and the row is written once, with the whole reason.
            .map_err(|error| {
                if started_here {
                    stopped_after_failed_boot(&boot_ops, &boot_target, &error)
                } else {
                    format!(
                        "{error} The box was already running before this start, so it was left running for the sessions on it: stop or delete it in Settings › Cloud Boxes."
                    )
                }
            })
    })
    .await
    else {
        return;
    };
    // A `local` box's token is read from the box itself when a client attaches; the others keep
    // it sealed, since their gxserver is reachable only through tailcat with this token.
    let token_sealed = if ops.provider() == CloudProviderId::Local {
        None
    } else {
        let seal_state = state.clone();
        let token = result.gxserver_token.clone();
        params::blocking(move || store::seal(&seal_state.paths, &token).ok())
            .await
            .ok()
            .flatten()
    };
    let _ = registry::update(&state.paths, &box_id, |stored| {
        stored.row.state = CloudBoxState::Running;
        stored.row.state_detail = None;
        stored.row.started_at = Some(super::time::now_iso());
        stored.row.stopped_at = None;
        stored.row.tailcat_address = result.tailcat_address.clone();
        stored.row.gxserver_version = Some(result.gxserver_version.clone());
        stored.row.private_dir = result.private_dir.clone();
        if token_sealed.is_some() {
            stored.token_sealed = token_sealed;
        }
    });
    session_steps(state, &ops, &target, &context).await;
}

/*
CDXC:CloudBoxes 2026-11-21 FIX:
GitHub #698: a box whose boot failed was marked failed here and left running at its provider,
billing, with nothing on it a client could reach (all three of the reporter's tries left an
Instabox machine running). A failed boot now stops the machine: its programs end (gxserver, and
tailcat if it got that far), the disk is kept, the row stays `failed` with the boot's error, and a
send boots it again from the start (`resume` takes a failed box); Delete frees it. When the stop
itself fails, the error says so and points at Delete. Only a machine this attempt made or woke is
stopped: a box marked failed by a later step can still run live sessions (`wake_machine`).
*/
/// Stops a box whose boot failed, so it doesn't keep running at its provider, and returns the
/// boot's error with what happened to the machine.
fn stopped_after_failed_boot(ops: &Ops, target: &Target, error: &str) -> String {
    let provider = ops.provider();
    match ops.stop(target) {
        Ok(()) => format!(
            "{error} The box was stopped so it doesn't keep running at {}. Send a message to try again, or delete it.",
            provider.label()
        ),
        Err(stop) => format!(
            "{error} Ghostex couldn't stop it at {} ({stop}), so it may still be running: delete it in Settings › Cloud Boxes.",
            provider.label()
        ),
    }
}

/// Secrets, then prepare-session for a draft, then the card closes (clients attach themselves).
async fn session_steps(
    state: &Arc<AppState>,
    ops: &Ops,
    target: &Target,
    context: &SessionContext,
) {
    let box_id = target.box_id.clone();
    // The folder the box's boot made (a running box that gets a new session isn't booted again).
    let private_dir = boot_steps::private_dir(
        ops,
        registry::row(&state.paths, &box_id)
            .ok()
            .and_then(|row| row.private_dir)
            .as_deref(),
    );
    let secrets =
        boot_steps::secrets_file(state, context.project_path.as_deref(), &context.settings);
    let secret_ops = ops.clone();
    let secret_target = target.clone();
    let secret_dir = private_dir.clone();
    let sent = step(state, &box_id, Step::Secrets, move || {
        boot_steps::send_secrets(&secret_ops, &secret_target, &secret_dir, &secrets)
    })
    .await;
    match sent {
        None => return,
        Some(false) => registry::set_step(&box_id, Step::Secrets, StepState::Skipped, None),
        Some(true) => {}
    }
    if let Some(draft) = context.draft.clone() {
        let prepare_state = state.clone();
        let prepare_ops = ops.clone();
        let prepare_target = target.clone();
        let context = context.clone();
        let provider = ops.provider();
        let prepared = step(state, &box_id, Step::PrepareSession, move || {
            let mut request = boot_steps::prepare_request(
                &prepare_state,
                &prepare_target.box_id,
                &draft,
                context.repo_url.clone(),
                &context.project_name,
                context.snapshot_id.clone(),
                context.worktree,
                provider,
            )?;
            // The first message's pictures, from this computer onto the box.
            request.image_paths = boot_steps::send_images(
                &prepare_ops,
                &prepare_target,
                &private_dir,
                &request.image_paths,
            )?;
            let result =
                boot_steps::prepare_session(&prepare_ops, &prepare_target, &private_dir, &request)?;
            Ok((request, result))
        })
        .await;
        let Some((request, result)) = prepared else {
            return;
        };
        let _ = registry::update(&state.paths, &box_id, |stored| {
            stored
                .row
                .sessions
                .retain(|row| row.session_id != result.session_id);
            stored.row.sessions.push(CloudBoxSessionRow {
                project_id: result.project_id.clone(),
                session_id: result.session_id.clone(),
                title: request.title.clone().unwrap_or_default(),
                agent_id: Some(request.agent_id.clone()),
                branch: result.branch.clone(),
                agent_session_id: result.agent_session_id.clone(),
                last_active_at: Some(super::time::now_iso()),
                home_session_id: request.home_session_id.clone(),
                archived: false,
            });
            // The box is in use again: no delete date, and new work nobody checked.
            stored.row.delete_after = None;
            stored.row.has_unpushed_work = None;
            stored.row.last_active_at = Some(super::time::now_iso());
        });
    } else {
        registry::set_step(&box_id, Step::PrepareSession, StepState::Skipped, None);
    }
    registry::set_step(&box_id, Step::Connect, StepState::Skipped, None);
    registry::finish_progress(&box_id);
    push(state, &box_id).await;
}

/// `resume`: wakes a paused or stopped box (Q1013: the send path calls it, never an open), boots
/// box mode again and returns at once with the box `creating`.
pub(super) async fn resume(
    state: Arc<AppState>,
    box_id: String,
    starter: runs::Starter,
) -> Result<CloudBox, DomainStateError> {
    let row = registry::row(&state.paths, &box_id)?;
    if row.state.is_reachable() || registry::is_starting(&box_id) {
        return Ok(row);
    }
    if !(row.state.wakes_on_send() || row.state == CloudBoxState::Failed)
        || row.provider_box_id.is_none()
    {
        return Err(params::wrong_state(format!(
            "{} can't be resumed while it is {}.",
            row.name,
            row.state.as_str()
        )));
    }
    let provider_row = store::read_provider(&state.paths, &row.provider)?;
    if row.provider != CloudProviderId::Local
        && provider_row.map(|stored| stored.row.state)
            != Some(CloudProviderConnectionState::Connected)
    {
        return Err(params::not_connected(format!(
            "{} isn't connected. Run `ghostex cloud connect {}` (or `ghostex settings open --tab cloudBoxes`) and let the user finish signing in to wake {}.",
            row.provider.label(),
            row.provider.as_str(),
            row.name
        )));
    }
    let ops = Ops::for_provider(&state.paths, &row.provider)?;
    let target = Target {
        box_id: box_id.clone(),
        provider_box_id: row.provider_box_id.clone().unwrap_or_default(),
    };
    let ticket = boot_steps::ticket(&state, &box_id, &row.provider, row.home_project_id.clone());
    runs::begin_chat_box(&state.paths, starter, &box_id, &runs::Start::waking(&row))?;
    registry::start_progress(&box_id, "resume", None);
    registry::set_step(&box_id, Step::CheckCap, StepState::Skipped, None);
    let current = row.state.clone();
    let task_state = state.clone();
    // A stopped box lost its private folder (tmpfs), so the logins and ticked secrets go again.
    let home_project = row
        .home_project_id
        .as_deref()
        .and_then(|project_id| project::read_home_project(&state, project_id).ok());
    let context = SessionContext {
        snapshot_id: row.snapshot_id.clone(),
        project_path: home_project.as_ref().and_then(|home| home.path.clone()),
        settings: home_project.map(|home| home.settings).unwrap_or_default(),
        ..Default::default()
    };
    let _ = registry::update(&state.paths, &box_id, |stored| {
        stored.row.state = CloudBoxState::Creating;
        stored.row.state_detail = None;
        stored.row.has_unpushed_work = None;
    });
    tokio::spawn(async move {
        let resume_ops = ops.clone();
        let resume_target = target.clone();
        if let Some(woke) = step(&task_state, &box_id, Step::Create, move || {
            wake_machine(&resume_ops, &resume_target, &current)
        })
        .await
        {
            let _ = registry::update(&task_state.paths, &box_id, |stored| {
                stored.row.state = CloudBoxState::Booting;
            });
            finish_boot(&task_state, ops, target, ticket, context, woke).await;
        }
    });
    let row = registry::row(&state.paths, &row.box_id)?;
    events::broadcast_box(&state, &row);
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, state: CloudBoxState, machine: bool, project: &str) -> CloudBox {
        let mut row = registry::new_row(
            &format!("gx_{name}aaaaaaaa"),
            CloudProviderId::Instabox,
            "github.com/o/r",
            Some(project.to_string()),
        );
        row.name = name.to_string();
        row.state = state;
        row.provider_box_id = machine.then(|| format!("m_{name}"));
        row
    }

    fn refusal(rows: &[CloudBox]) -> Option<String> {
        let rows: Vec<&CloudBox> = rows.iter().collect();
        plan_limit_refusal(&CloudProviderId::Instabox, 1, &rows, "P1", |_| false)
    }

    #[test]
    fn a_box_whose_create_failed_before_a_machine_holds_no_slot() {
        // The Discord report: box-dxj failed at Instabox's create, yet blocked every later create
        // and was offered as "use box-dxj instead", which the chat's menu can't pick.
        let failed = row("box-dxj", CloudBoxState::Failed, false, "P1");
        assert_eq!(refusal(&[failed]), None);
        let deleted = row("box-old", CloudBoxState::Deleted, true, "P1");
        assert_eq!(refusal(&[deleted]), None);
    }

    #[test]
    fn a_running_box_of_the_project_is_offered_to_use() {
        let running = row("box-abc", CloudBoxState::Running, true, "P1");
        let message = refusal(&[running]).unwrap();
        assert!(
            message.contains("Use box-abc for this chat instead"),
            "{message}"
        );
        let paused = row("box-abc", CloudBoxState::Paused, true, "P1");
        assert!(refusal(&[paused]).unwrap().contains("Use box-abc"));
    }

    #[test]
    fn a_box_the_chat_cannot_pick_is_named_to_delete_not_to_use() {
        let failed_machine = row("box-err", CloudBoxState::Failed, true, "P1");
        let message = refusal(&[failed_machine]).unwrap();
        assert!(!message.contains("Use "), "{message}");
        assert!(
            message.contains("box-err holds it. Delete it in Settings › Cloud Boxes"),
            "{message}"
        );

        let other_project = row("box-xyz", CloudBoxState::Running, true, "P2");
        let message = refusal(&[other_project]).unwrap();
        assert!(!message.contains("Use "), "{message}");
        assert!(message.contains("box-xyz holds it"), "{message}");
    }

    #[test]
    fn a_box_still_being_made_or_deleted_says_wait() {
        let starting = row("box-new", CloudBoxState::Creating, false, "P1");
        let message = refusal(&[starting]).unwrap();
        assert!(
            message.contains("box-new is still starting or being deleted"),
            "{message}"
        );
        let deleting = row("box-del", CloudBoxState::Deleting, true, "P1");
        assert!(refusal(&[deleting])
            .unwrap()
            .contains("Try again once it is done"));
    }
}
