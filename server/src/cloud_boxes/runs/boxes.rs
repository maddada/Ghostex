//! Making, finding and ending the boxes commands run on: one for each worktree, and one more for each
//! `--box` name. The first service that can start one is used: Instabox, Agent 37, then Boat.

use ghostex_gx_cloud::http::ProviderError;
use ghostex_gx_cloud::run_box::{
    boat_resume_request, create_request, grow_disk_request, run_sizes, size_refused,
    stay_awake_request, RunBoxSpec, RunSize, BOAT_AWAKE_SECONDS, DELETE_AFTER_SECONDS, NAP_SECONDS,
};
use ghostex_gx_cloud::{agent37, agentbox, boat, instabox};
use ghostex_gx_protocol::cloud_box::{CloudBoxState, CloudProviderId, CloudRunBoxState};

use super::super::http::call;
use super::super::ops::{Ops, Target};
use super::remote::Remote;
use super::store::{self, now_ms, Answer, Image, Run, RunBox};
use super::{limits, project};
use crate::paths::GxserverPaths;

pub(super) fn target(row: &RunBox) -> Target {
    Target {
        box_id: row.id.clone(),
        provider_box_id: row.provider_box_id.clone(),
    }
}

pub(super) fn remote(paths: &GxserverPaths, row: &RunBox) -> Answer<Remote> {
    Ok(Remote {
        ops: Ops::for_provider(paths, &row.provider).map_err(|error| error.message)?,
        target: target(row),
        root: row.root.clone(),
    })
}

/// The box `run` uses, awake and with its script: the one it had, or a new one.
pub(super) fn ready(
    paths: &GxserverPaths,
    run: &Run,
    say: &dyn Fn(String),
) -> Answer<(RunBox, Remote)> {
    let had = store::live_boxes(paths)?.into_iter().find(|row| {
        row.worktree == run.worktree
            && row.name == run.box_name
            && run
                .provider
                .as_ref()
                .map_or(!agentbox::is(&row.provider), |wanted| {
                    *wanted == row.provider
                })
    });
    if let Some(row) = had {
        if deleted_before(&row, now_ms() + run.sure_minutes() as i64 * 60_000) {
            say("The box is a day old. Starting a fresh one.".to_string());
            drop_box(paths, &row)?;
        } else if let Some(found) = wake(paths, row, say)? {
            return Ok(found);
        }
    }
    make(paths, run, say)
}

/// Until when a box is awake that just started or woke, when its service says so by time.
fn awake_from_now(provider: &CloudProviderId) -> i64 {
    match provider {
        CloudProviderId::Boat => now_ms() + BOAT_AWAKE_SECONDS as i64 * 1000,
        _ => 0,
    }
}

/// When the box goes to sleep by itself, as its service was told; `None` while something uses it, and
/// for one of AgentBox's, which stays awake until it is deleted.
pub(super) fn sleeps_at_ms(row: &RunBox) -> Option<i64> {
    let in_use = row.uses.last().is_some_and(|(_, until)| until.is_none());
    let nap = row.last_used_ms() + NAP_SECONDS as i64 * 1000;
    (!in_use && !agentbox::is(&row.provider)).then(|| nap.max(row.awake_until_ms))
}

/// What the box does at `now`; `working` when a command has it.
pub(super) fn state_at(row: &RunBox, working: bool, now: i64) -> CloudRunBoxState {
    if working {
        CloudRunBoxState::Working
    } else if sleeps_at_ms(row).is_some_and(|at| at <= now) {
        CloudRunBoxState::Asleep
    } else {
        CloudRunBoxState::Awake
    }
}

/// Whether Instabox deletes the box before `until_ms`: its day can't be made longer.
fn deleted_before(row: &RunBox, until_ms: i64) -> bool {
    row.provider == CloudProviderId::Instabox
        && row.created_ms + DELETE_AFTER_SECONDS as i64 * 1000 < until_ms
}

/// `None` when the service no longer has the box.
fn wake(
    paths: &GxserverPaths,
    row: RunBox,
    say: &dyn Fn(String),
) -> Answer<Option<(RunBox, Remote)>> {
    let remote = remote(paths, &row)?;
    let Some(machine) = remote.ops.get(&remote.target)? else {
        store::change_box(paths, &row.id, |row| row.deleted_ms = Some(now_ms()))?;
        return Ok(None);
    };
    if row.root.is_empty()
        || matches!(
            machine.state,
            CloudBoxState::Failed | CloudBoxState::Deleting | CloudBoxState::Deleted
        )
    {
        drop_box(paths, &row)?;
        return Ok(None);
    }
    let slept = machine.state != CloudBoxState::Running;
    if slept {
        say(format!("Waking the box ({}).", row.label()));
        match &remote.ops {
            Ops::Boat { key } => {
                call(
                    boat_resume_request(key, &row.provider_box_id),
                    boat::parse_sandbox,
                )
                .map_err(|error| error.message)?;
                remote.ops.wait_running(&remote.target)?;
            }
            _ => remote.ops.resume(&remote.target, &machine.state)?,
        }
    }
    let mut row = store::change_box(paths, &row.id, |row| {
        if slept {
            row.awake_since_ms = now_ms();
            row.awake_until_ms = awake_from_now(&row.provider);
        }
    })?;
    let until = awake_from_now(&row.provider);
    if !slept && until != 0 && keep_awake(paths, &row, Some(until)) {
        // It was about to stop after its last command.
        row.awake_until_ms = until;
    }
    // A newer Ghostex may bring a newer script.
    remote.push_script()?;
    Ok(Some((row, remote)))
}

/// Why a service couldn't start a box.
struct Refused {
    message: String,
    /// The plan has no such size: a smaller one may work.
    size: bool,
}

impl From<String> for Refused {
    fn from(message: String) -> Self {
        Self {
            message,
            size: false,
        }
    }
}

impl From<ProviderError> for Refused {
    fn from(error: ProviderError) -> Self {
        Self {
            size: size_refused(error.status, &error.message),
            message: error.message,
        }
    }
}

/// A box AgentBox makes in Docker. It costs nothing Ghostex knows of, so no limit holds it back.
fn make_with_agentbox(
    paths: &GxserverPaths,
    run: &Run,
    provider: &CloudProviderId,
    say: &dyn Fn(String),
) -> Answer<(RunBox, Remote)> {
    let ops = Ops::for_provider(paths, provider).map_err(|error| error.message)?;
    let (Ops::AgentBox { engine }, Some(place)) = (&ops, agentbox::place(provider)) else {
        return Err("This isn't an AgentBox box.".to_string());
    };
    engine.installed()?;
    let size = engine.size()?;
    say(format!(
        "Starting a box with {} ({}; {}).",
        place.label(),
        size.label(),
        place.price()
    ));
    if engine.needs_image() {
        say(
            "The first box there gets AgentBox's image, about 3 GB. That can take some minutes."
                .to_string(),
        );
    }
    make_at(paths, run, provider, size, None, false).map_err(|refused| refused.message)
}

fn make(paths: &GxserverPaths, run: &Run, say: &dyn Fn(String)) -> Answer<(RunBox, Remote)> {
    if let Some(provider) = run.provider.as_ref().filter(|wanted| agentbox::is(wanted)) {
        return make_with_agentbox(paths, run, provider, say);
    }
    limits::check(paths, true)?;
    let allowed = store::project(paths, &run.project_key)?.unwrap_or_default();
    let mut refusals: Vec<String> = Vec::new();
    for service in project::connected(paths) {
        let provider = service.row.id.clone();
        if run
            .provider
            .as_ref()
            .is_some_and(|wanted| *wanted != provider)
        {
            continue;
        }
        if let Some(before) = refusals.last() {
            say(format!("{before}."));
        }
        let free_plan = service.row.plan.as_deref() == Some("free");
        let mut image = allowed.images.get(provider.as_str());
        let sizes = run_sizes(&provider, free_plan);
        let mut size = 0;
        while size < sizes.len() {
            let from = if image.is_some() {
                " from the project's saved box"
            } else {
                ""
            };
            say(format!(
                "Starting a box at {} ({}, about ${:.2} an hour){from}.",
                provider.label(),
                sizes[size].label(),
                sizes[size].usd_per_hour
            ));
            match make_at(paths, run, &provider, sizes[size], image, free_plan) {
                Ok(made) => return Ok(made),
                Err(refused) if refused.size && size + 1 < sizes.len() => size += 1,
                Err(refused) if image.is_some() => {
                    say(format!(
                        "The saved box didn't start ({}).",
                        refused.message.trim_end_matches('.')
                    ));
                    image = None;
                }
                Err(refused) => {
                    let message = refused.message.trim_end_matches('.');
                    refusals.push(if message.starts_with(provider.label()) {
                        message.to_string()
                    } else {
                        format!("{} can't start one: {message}", provider.label())
                    });
                    break;
                }
            }
        }
    }
    Err(match (refusals.is_empty(), &run.provider) {
        (true, Some(wanted)) => format!("{} isn't connected.", wanted.label()),
        (true, None) => super::guide::NOT_CONNECTED.to_string(),
        _ => format!("No service could start a box. {}.", refusals.join(". ")),
    })
}

fn make_at(
    paths: &GxserverPaths,
    run: &Run,
    provider: &CloudProviderId,
    size: RunSize,
    image: Option<&Image>,
    free_plan: bool,
) -> Result<(RunBox, Remote), Refused> {
    let ops = Ops::for_provider(paths, provider).map_err(|error| error.message)?;
    let id = format!(
        "ghostex-run-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..10]
    );
    let spec = RunBoxSpec {
        name: &id,
        size,
        image: image.map(|image| image.id.as_str()),
        free_plan,
    };
    let request = |key: &str| {
        create_request(provider, key, &spec)
            .ok_or_else(|| format!("{} can't run commands this way.", provider.label()))
    };
    // The same name asked for twice gives one box, so a lost answer never leaves a second.
    let twice = |send: &dyn Fn() -> Result<String, ProviderError>| {
        send().or_else(|error| {
            if error.status == 0 || error.retryable {
                send()
            } else {
                Err(error)
            }
        })
    };
    let new_row = |provider_box_id: String| RunBox {
        id: id.clone(),
        project_key: run.project_key.clone(),
        project_name: run.project_name.clone(),
        worktree: run.worktree.clone(),
        name: run.box_name.clone(),
        provider: provider.clone(),
        provider_box_id,
        size,
        root: String::new(),
        have: Default::default(),
        created_ms: now_ms(),
        deleted_ms: None,
        uses: vec![(now_ms(), None)],
        awake_since_ms: 0,
        awake_until_ms: awake_from_now(provider),
    };
    let mut operation = None;
    let provider_box_id = match &ops {
        Ops::Instabox { key } => {
            let request = request(key)?;
            let made = call(request.clone(), instabox::parse_operation).or_else(|error| {
                if error.status == 0 || error.retryable {
                    call(request, instabox::parse_operation)
                } else {
                    Err(error)
                }
            })?;
            let machine = made
                .machine_id
                .clone()
                .ok_or("Instabox didn't say which box it made.".to_string())?;
            operation = Some((key.clone(), made));
            machine
        }
        Ops::Agent37 { key } => {
            let request = request(key)?;
            twice(&|| {
                call(request.clone(), agent37::parse_machine).map(|machine| machine.provider_box_id)
            })
            .map_err(|mut err| {
                // CDXC:CloudBoxes 2026-12-27 SAF-2: enrich `instance_limit_reached` with live
                // account-wide running box count & RAM (including `box-build` and `ghostex-run`
                // boxes) so coordinators stop idle boxes instead of requesting unnecessary top-ups.
                if err.code.as_deref() == Some("instance_limit_reached") {
                    if let Ok(all) = call(agent37::list(key), agent37::parse_account_inventory) {
                        let active: Vec<&agent37::AccountInstance> = all
                            .iter()
                            .filter(|b| matches!(b.status.as_str(), "running" | "creating" | "starting"))
                            .collect();
                        let active_ram: u64 = active.iter().map(|b| b.memory_gb).sum();
                        let total_ram: u64 = all.iter().map(|b| b.memory_gb).sum();
                        let other_active = active.iter().filter(|b| !b.is_ghostex_chat).count();
                        err.message = format!(
                            "Agent 37 hit its account limit (instance_limit_reached): {} running box{} using {} GB RAM ({} outside Ghostex chat; {} total boxes, {} GB across account). Stop or delete unused boxes in your Agent 37 account (or run `ghostex cloud drop` in folders with idle Ghostex run boxes), or pick a smaller size instead of topping up.",
                            active.len(),
                            if active.len() == 1 { "" } else { "es" },
                            active_ram,
                            other_active,
                            all.len(),
                            total_ram,
                        );
                    }
                }
                err
            })?
        }
        Ops::Boat { key } => {
            let request = request(key)?;
            twice(&|| {
                call(request.clone(), boat::parse_sandbox).map(|machine| machine.provider_box_id)
            })?
        }
        Ops::AgentBox { engine } => {
            // Saved first: AgentBox goes on by itself when Ghostex is stopped meanwhile, and a box
            // with a row is deleted later.
            store::save_box(paths, &new_row(id.clone()))?;
            if let Err(message) = engine.make(&id, &size) {
                if engine.state(&id).is_ok_and(|state| state.is_none()) {
                    store::change_box(paths, &id, |row| row.deleted_ms = Some(now_ms()))?;
                }
                return Err(message.into());
            }
            id.clone()
        }
        Ops::Local { .. } => {
            return Err("Local boxes don't run commands this way."
                .to_string()
                .into())
        }
    };
    // Saved before anything else can fail: a box nobody knows of keeps costing.
    let mut row = new_row(provider_box_id);
    if let Err(error) = store::save_box(paths, &row) {
        let _ = ops.delete(&target(&row));
        return Err(error.into());
    }
    let mut remote = Remote {
        ops,
        target: target(&row),
        root: String::new(),
    };
    let set_up = (|| -> Answer<()> {
        match (&remote.ops, operation) {
            (Ops::Instabox { .. }, Some((key, operation))) => {
                remote.ops.wait_operation(&key, operation)?;
                if !free_plan {
                    // A box works with its first disk too; it only holds less.
                    let _ = call(
                        grow_disk_request(&key, &row.provider_box_id, size.disk_gb),
                        |response| ghostex_gx_cloud::http::json_or_error(response, "Instabox"),
                    );
                }
            }
            _ => remote.ops.wait_running(&remote.target)?,
        }
        remote.set_up()
    })();
    if let Err(message) = set_up {
        drop_box(paths, &row)?;
        return Err(message.into());
    }
    row.root = remote.root.clone();
    if let Some(image) = image.filter(|image| image.root == row.root) {
        row.have = image.have.clone();
    }
    store::save_box(paths, &row)?;
    Ok((row, remote))
}

/// Deletes the box at the service. Keeps its row for the day's cost.
pub(super) fn drop_box(paths: &GxserverPaths, row: &RunBox) -> Answer<()> {
    let remote = remote(paths, row)?;
    remote.ops.delete(&remote.target)?;
    store::change_box(paths, &row.id, |row| {
        let now = now_ms();
        row.deleted_ms = Some(now);
        if let Some((_, until @ None)) = row.uses.last_mut() {
            *until = Some(now);
        }
    })?;
    Ok(())
}

/// After a run: its box is no longer in use and may sleep.
pub(super) fn rest(paths: &GxserverPaths, run: &Run) {
    for row in store::live_boxes(paths).unwrap_or_default() {
        if row.worktree != run.worktree || row.name != run.box_name {
            continue;
        }
        let ended = store::change_box(paths, &row.id, |row| {
            if let Some((_, until @ None)) = row.uses.last_mut() {
                *until = Some(now_ms());
            }
        });
        if let Ok(row) = ended {
            if row.awake_until_ms != 0 {
                keep_awake(paths, &row, None);
            }
        }
    }
}

/// Deletes every run box at `provider`, whose key is about to be forgotten: without the key nothing
/// here could end them. A key the service no longer takes can't either, so then they are left to the
/// service's own timers.
pub(in crate::cloud_boxes) fn drop_provider(
    paths: &GxserverPaths,
    provider: &CloudProviderId,
) -> Answer<()> {
    let works = project::connected(paths)
        .iter()
        .any(|stored| stored.row.id == *provider);
    for row in store::live_boxes(paths)? {
        if row.provider != *provider {
            continue;
        }
        match drop_box(paths, &row) {
            Err(error) if works => {
                return Err(format!(
                    "{0} is still connected: Ghostex couldn't delete its box {1} there ({error}). Try again, or delete that box at {0} first.",
                    provider.label(),
                    row.id
                ))
            }
            _ => {}
        }
    }
    super::chat_boxes::forget_provider(paths, provider)
}

/// Keeps the box awake until `until_ms` with or without this computer, or lets it sleep soon again
/// (`None`). Whether the service took it.
pub(super) fn keep_awake(paths: &GxserverPaths, row: &RunBox, until_ms: Option<i64>) -> bool {
    let key = match Ops::for_provider(paths, &row.provider) {
        Ok(Ops::Instabox { key } | Ops::Agent37 { key } | Ops::Boat { key }) => key,
        Ok(_) => return true,
        Err(_) => return false,
    };
    let now = now_ms();
    let minutes = |ms: i64| (ms.max(0) as u64).div_ceil(60_000);
    let Some(request) = stay_awake_request(
        &row.provider,
        &key,
        &row.provider_box_id,
        minutes(now - row.awake_since_ms.max(row.created_ms)),
        until_ms.map(|until| minutes(until - now)),
        &format!("{}-awake-{now}", row.id),
    ) else {
        return true;
    };
    let taken = call(request, |response| {
        ghostex_gx_cloud::http::json_or_error(response, row.provider.label())
    })
    .is_ok();
    if taken {
        let _ = store::change_box(paths, &row.id, |row| {
            row.awake_until_ms = until_ms.unwrap_or(0)
        });
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(provider: CloudProviderId) -> RunBox {
        RunBox {
            id: "run-1".into(),
            project_key: String::new(),
            project_name: "Cake shop".into(),
            worktree: "/tmp/cake-shop".into(),
            name: "main".into(),
            size: run_sizes(&CloudProviderId::Instabox, false)[0],
            provider,
            provider_box_id: "m-1".into(),
            root: String::new(),
            have: Default::default(),
            created_ms: 0,
            deleted_ms: None,
            uses: vec![(0, Some(60_000))],
            awake_since_ms: 0,
            awake_until_ms: 0,
        }
    }

    #[test]
    fn a_box_sleeps_five_minutes_after_its_last_command() {
        let mut row = row(CloudProviderId::Instabox);
        let sleeps = 60_000 + 300_000;
        assert_eq!(sleeps_at_ms(&row), Some(sleeps));
        assert_eq!(state_at(&row, false, sleeps - 1), CloudRunBoxState::Awake);
        assert_eq!(state_at(&row, false, sleeps), CloudRunBoxState::Asleep);
        assert_eq!(state_at(&row, true, sleeps), CloudRunBoxState::Working);
        // Its service was told to keep it awake for longer.
        row.awake_until_ms = sleeps + 1;
        assert_eq!(state_at(&row, false, sleeps), CloudRunBoxState::Awake);
        // Something uses it still.
        row.uses.push((sleeps, None));
        assert_eq!(state_at(&row, false, i64::MAX), CloudRunBoxState::Awake);
    }

    #[test]
    fn an_agentbox_box_never_sleeps_by_itself() {
        let row = row(CloudProviderId::Other(agentbox::PROVIDER.to_string()));
        assert_eq!(sleeps_at_ms(&row), None);
        assert_eq!(state_at(&row, false, i64::MAX), CloudRunBoxState::Awake);
    }
}
