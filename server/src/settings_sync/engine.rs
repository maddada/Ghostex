//! One sync step on this computer: take its own edits into the entries, merge another computer's
//! entries, and write back what the entries now say.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use ghostex_gx_core::settings_sync::{
    apply_spaces_entries, checkouts_kept_out, derive_spaces_edits, describe_list_key,
    describe_setting_key, describe_spaces_key, entries_digest, entry_taking_out, is_seed_hlc,
    key_category, local_edit, member_key, merge_entries, merge_spaces_by_name, next_hlc,
    places_kept_over_null, removed_key, repair_folded_spaces, spaces_moves, spaces_named_apart,
    LocalSpaces, SpacesMove, SyncEntry, ALWAYS_CATEGORY, GROUP_CATEGORY, PRIMARY_CATEGORY,
    SYNC_CATEGORIES,
};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::spaces_bridge::{read_local_spaces, write_local_spaces, LocalSpacesRead};
use super::store::{SpacesBaseline, SyncNote, SyncStore};

/// The category a phone neither gets nor keeps.
pub(super) const PHONE_LEFT_OUT: &str = "skills";

pub(super) struct Engine<'a> {
    pub(super) state: &'a AppState,
    pub(super) db: &'a Connection,
    pub(super) store: SyncStore,
    pub(super) settings: Option<Value>,
    pub(super) server_id: String,
    pub(super) name: String,
    /// A first sync in this step found Spaces named differently on the two computers.
    pub(super) spaces_named_apart: bool,
    /// Settings-file values the entries call for, for the app to save (`send_settings_patch`).
    pub(super) settings_patch: serde_json::Map<String, Value>,
    /// The keys of `settings_patch` that only retry a held value (`held_settings::undelivered`),
    /// with no new value from this step.
    pub(super) retry_keys: std::collections::BTreeSet<String>,
    /// This step shows the report (own_report.rs), so it reads everything again.
    pub(super) fresh_report: bool,
}

/// Runs `step` on this computer's entries, one step at a time, and saves them after it.
///
/// CDXC:SettingsSync 2026-11-06 WHY:
/// The periodic exchange, an exchange another computer starts and a Settings action all read, change and save the one stored row; one at a time, so none of them writes back entries another just changed. Nothing waits on the network while holding it.
pub(super) fn with_engine<T>(
    state: &AppState,
    step: impl FnOnce(&mut Engine<'_>) -> Result<T, DomainStateError>,
) -> Result<T, DomainStateError> {
    let _guard = lock();
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
    // The sign-ins choice and the outside-chats switch as gxserver holds them, so a settings file
    // the app hasn't updated yet (or copied back over, on Windows with WSL) never reads as an edit
    // made here (held_settings.rs). Held values locked by another process: this step waits.
    // A settings file the system refuses to read waits too: read as missing, every synced setting
    // would go out as its default.
    let settings = crate::shared_settings_file::read_shared_settings_checked(&state.paths)
        .and_then(|settings| crate::held_settings::with_held(&state.paths, settings))
        .map_err(|error| {
            // Sync asks every few seconds: one line per start is enough.
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| eprintln!("Settings sync waits: {error}"));
            DomainStateError {
                code: "unavailable",
                message: "Couldn't read this computer's settings file, so sync has to wait. Check that you can open the file, then try again.".to_string(),
            }
        })?;
    let existed = SyncStore::exists(&db)?;
    let mut loaded = SyncStore::load(&db)?;
    let loaded_text = loaded.saved_text().ok();
    use super::categories::WORK_KINDS;
    if let (Some(baseline), Some(work)) = (
        loaded.value_baselines.get_mut("coordinator"),
        loaded.work_kinds_baseline.take(),
    ) {
        baseline.insert(WORK_KINDS.into(), work);
    }
    // Forget old values and undo actions together. Leaving a baseline would export a deletion.
    use super::categories::is_permission_setting;
    loaded.entries.retain(|key, _| !is_permission_setting(key));
    for baseline in loaded.value_baselines.values_mut() {
        baseline.retain(|key, _| !is_permission_setting(key));
    }
    loaded
        .notes
        .retain(|note| !is_permission_setting(&note.conflict.lost.key));
    let mut engine = Engine {
        state,
        db: &db,
        store: loaded,
        settings,
        server_id: state.metadata.server_id.clone(),
        name: crate::connected_computers::this_computer_name(),
        spaces_named_apart: false,
        settings_patch: serde_json::Map::new(),
        retry_keys: std::collections::BTreeSet::new(),
        fresh_report: false,
    };
    engine.meet_settings_file();
    engine.start_with_unsend();
    engine.keep_going_back();
    engine.decide_starting_switches(existed);
    let result = step(&mut engine)?;
    // Skills make the stored row a few megabytes; a step that changed nothing doesn't rewrite it.
    let told = [engine.what_to_tell(), engine.not_seen_to_tell()];
    engine.store.work_kinds_baseline = engine
        .store
        .value_baselines
        .get_mut("coordinator")
        .and_then(|baseline| baseline.remove(WORK_KINDS));
    if engine.store.saved_text().ok() != loaded_text {
        engine.store.save(&db)?;
    }
    super::main_computer::note_main_computer(state, &db, &engine.store.entries);
    send_settings_patch(
        state,
        std::mem::take(&mut engine.settings_patch),
        &engine.retry_keys,
    );
    for note in told.into_iter().flatten() {
        state.event_hub.broadcast(note);
    }
    Ok(result)
}

/// Hands settings-file values sync brought to the running desktop app, which saves them as a
/// Settings edit would (CDXC:SettingsSync 2026-11-06 in categories.rs). Without the app nothing is
/// saved; the next round asks again. The settings gxserver applies itself ([`GXSERVER_APPLIES`]) are
/// saved or held here first, still under [`with_engine`]'s lock.
///
/// CDXC:ScreenshotMode 2026-12-16 WHY: they used to be held by the task that hands the patch to
/// the app, after the lock was let go and only once the app turned out to be closed. Two rounds
/// close together (Broadcast mode on from the phone, then off) could then finish in the wrong
/// order: the late hold of the first value was read by the next round as a new edit made here
/// and sent out everywhere. Held under the lock, the next round sees it; one queue hands the
/// patches to the app in the order the rounds made them; a hold an open app took ends once the
/// file gxserver reads says it, or after a few seconds when it never does (held_settings.rs).
fn send_settings_patch(
    state: &AppState,
    patch: serde_json::Map<String, Value>,
    retry_keys: &std::collections::BTreeSet<String>,
) {
    if patch.is_empty() {
        return;
    }
    // CDXC:SettingsSync 2026-11-12 WHY: a desktop app older than the sidebar's list settings
    // refuses a whole patch that carries one, so the lists travel in patches of their own and the
    // rest still lands there. The two data-access settings travel alone for the same reason.
    let (own, patch): (Vec<(String, Value)>, Vec<(String, Value)>) = patch
        .into_iter()
        .partition(|(key, _)| GXSERVER_APPLIES.contains(&key.as_str()));
    let (lists, values): (Vec<(String, Value)>, Vec<(String, Value)>) =
        patch.into_iter().partition(|(_, value)| value.is_array());
    // A value only retried (held already, no new value this step) travels apart, flagged, so the
    // queue drops it once it is no longer held (`app_patch_queue`).
    let (retry, own): (
        serde_json::Map<String, Value>,
        serde_json::Map<String, Value>,
    ) = own
        .into_iter()
        .partition(|(key, _)| retry_keys.contains(key));
    if !own.is_empty() {
        // Saved to the file where gxserver owns it, else held until the app's file says it.
        if let Err(error) = crate::headless_settings::save_synced_data_access(&state.paths, &own) {
            crate::shared_settings_file::log_problems(&state.paths, &[error]);
        }
    }
    let patches: Vec<(serde_json::Map<String, Value>, bool)> = values
        .chunks(ghostex_gx_core::SETTINGS_PATCH_MAX_KEYS)
        .chain(lists.chunks(1))
        .map(|chunk| (chunk.iter().cloned().collect(), false))
        .chain((!own.is_empty()).then_some((own, false)))
        .chain((!retry.is_empty()).then_some((retry, true)))
        .collect();
    let _ = app_patch_queue(state).send(ForTheApp::Patches(patches));
}

/// How long a hold an open app took waits for the file gxserver reads to say its value.
const HOLD_SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

/// Patches in order, each flagged when it only retries a held value.
type PatchBatch = Vec<(serde_json::Map<String, Value>, bool)>;

/// What the queue takes.
pub(crate) enum ForTheApp {
    Patches(PatchBatch),
    /// Told once the app has had everything before it.
    Had(tokio::sync::oneshot::Sender<()>),
}

/// The queue of one gxserver ([`app_patch_queue`]), made with its first patch.
pub(crate) type AppPatchQueue = OnceLock<tokio::sync::mpsc::UnboundedSender<ForTheApp>>;

/// How long a call waits for the app to have every patch: less than the app waits for the call.
const APP_HAS_ALL: std::time::Duration = std::time::Duration::from_secs(8);

/// Waits until the app has had every patch made so far; `false` when that takes too long. Without
/// an app there is nothing to wait for.
pub(super) async fn app_has_had_all(state: &AppState) -> bool {
    let (had, told) = tokio::sync::oneshot::channel();
    let _ = app_patch_queue(state).send(ForTheApp::Had(had));
    tokio::time::timeout(APP_HAS_ALL, told)
        .await
        .is_ok_and(|told| told.is_ok())
}

/// One task hands the patches to the app, in the order they were made.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: while a hold waits for the file (up to `HOLD_SETTLE`),
/// every sync round retries the held value, and those retries queue up behind it. Once the wait
/// ended the hold (the value was changed in the open app meanwhile, which wins), a queued retry
/// would hand the old value to the app again and undo that change. So a retry hands over only the
/// values still held when its turn comes, and is dropped when none is; new values from sync always
/// go. The queue lives on [`AppState`]: a process-wide one handed every patch to the app of the
/// first state that sent any, so a second gxserver state in the process (the tests) reached none.
fn app_patch_queue(state: &AppState) -> &tokio::sync::mpsc::UnboundedSender<ForTheApp> {
    state.settings_patch_queue.get_or_init(|| {
        let (send, mut receive) = tokio::sync::mpsc::unbounded_channel::<ForTheApp>();
        let hub = state.event_hub.clone();
        let paths = state.paths.clone();
        tokio::spawn(async move {
            while let Some(next) = receive.recv().await {
                let patches = match next {
                    ForTheApp::Patches(patches) => patches,
                    ForTheApp::Had(had) => {
                        let _ = had.send(());
                        continue;
                    }
                };
                for (patch, retry) in patches {
                    // A retry hands over only the values still held (`held_part`).
                    let patch = if retry {
                        let paths = paths.clone();
                        let held = tokio::task::spawn_blocking(move || {
                            crate::held_settings::held_part(&paths, &patch)
                        })
                        .await
                        .unwrap_or_default();
                        if held.is_empty() {
                            continue;
                        }
                        held
                    } else {
                        patch
                    };
                    let mut payload = serde_json::Map::new();
                    payload.insert("patch".to_string(), Value::Object(patch.clone()));
                    payload.insert("source".to_string(), json!("settingsSync"));
                    let taken = hub
                        .dispatch_renderer_command(
                            "updateSettingsPatch".to_string(),
                            payload,
                            10_000,
                        )
                        .await
                        .is_ok_and(|result| {
                            result.get("ok").and_then(Value::as_bool) != Some(false)
                        });
                    // The open app took it: the hold ends once the file gxserver reads says it (on
                    // Windows with WSL the app's copy arrives a moment later), or, when it never
                    // does, after a few seconds, as the app's own file counts (held_settings.rs).
                    if taken
                        && patch
                            .keys()
                            .any(|key| GXSERVER_APPLIES.contains(&key.as_str()))
                    {
                        let paths = paths.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            let deadline = std::time::Instant::now() + HOLD_SETTLE;
                            loop {
                                // Ends every hold the file has caught up with.
                                let _ = crate::held_settings::read_with_held(&paths);
                                if !crate::held_settings::still_held(&paths, &patch) {
                                    return;
                                }
                                if std::time::Instant::now() >= deadline {
                                    let _ = crate::held_settings::release(&paths, &patch);
                                    return;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(100));
                            }
                        })
                        .await;
                    }
                }
            }
        });
        send
    })
}

/// Settings gxserver holds itself when no desktop app is open to take them (held_settings.rs), so
/// the sign-ins choice and the outside-chats switch reach a computer whose app is closed or that
/// has none.
///
/// CDXC:AgentDataAccess 2026-11-29 DECISION: Coordinator, on the user's behalf (review of #841,
/// M3): Allow / Don't allow and Read chats from outside Ghostex must reach every computer on this
/// version, also one without the desktop app running, since gxserver itself is what reads the
/// sign-ins and the outside chats there. Other synced settings still wait for the app.
/// Broadcast mode and its marker too (CDXC:ScreenshotMode 2026-12-16 in held_settings.rs).
pub(super) const GXSERVER_APPLIES: [&str; 4] = [
    crate::agent_data_access::SIGN_INS_SETTING,
    crate::agent_data_access::OUTSIDE_CHATS_SETTING,
    crate::session_chat_notice::BROADCAST_MODE_SETTING,
    crate::session_chat_notice::BROADCAST_MODE_AUTO_SETTING,
];

fn lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

impl Engine<'_> {
    /// This computer's settings file, as read for this step.
    pub(super) fn settings(&self) -> Option<&Value> {
        self.settings.as_ref()
    }

    /// A key of this category syncs here (the group's own keys always do; while a primary is set,
    /// the shared switches decide, primary.rs).
    pub(super) fn enabled(&self, key: &str) -> bool {
        super::primary::syncs_with(
            key_category(key),
            &self.store.entries,
            self.settings.as_ref(),
        )
    }

    /// Writes `value` (`None` deletes) as an edit made on this computer, when it differs.
    pub(super) fn edit(&mut self, key: &str, value: Option<Value>) -> bool {
        let stamp = next_hlc(self.store.clock.as_deref(), now_ms(), &self.server_id);
        let Some(entry) = local_edit(
            &self.store.entries,
            key,
            value,
            stamp.clone(),
            &self.server_id,
            &self.name,
        ) else {
            return false;
        };
        self.store.clock = Some(stamp);
        self.store.entries.insert(entry.key.clone(), entry);
        true
    }

    /// The user removed `server_id` from the group (and didn't add it back).
    pub(super) fn removed(&self, server_id: &str) -> bool {
        self.store
            .entries
            .get(&removed_key(server_id))
            .is_some_and(|entry| entry.value.is_some())
    }

    /// Adds `server_id` to the group the first time it syncs here.
    pub(super) fn welcome(&mut self, server_id: &str, name: &str) {
        let key = member_key(server_id);
        let known = self
            .store
            .entries
            .get(&key)
            .and_then(|entry| entry.value.as_ref())
            .and_then(|value| value.get("name"))
            .and_then(Value::as_str);
        if known != Some(name) {
            self.edit(&key, Some(json!({ "name": name })));
        }
    }

    /// Takes what changed on this computer since the last sync into the entries.
    pub(super) fn export(&mut self) -> Result<(), DomainStateError> {
        // Values gxserver holds go to the app every round until its file says them.
        for (key, value) in crate::held_settings::undelivered(&self.state.paths) {
            if !self.settings_patch.contains_key(&key) {
                self.retry_keys.insert(key.clone());
                self.settings_patch.insert(key, value);
            }
        }
        let (server_id, name) = (self.server_id.clone(), self.name.clone());
        self.welcome(&server_id, &name);
        self.take_over_when_picked();
        self.export_values()?;
        self.say_how_unsend_started();
        self.say_unsend_is_on();
        self.report_own_values()?;
        self.offer_everything_else();
        self.sync_flow_lanes()?;
        if !self.enabled("spaces/") {
            return Ok(());
        }
        if !self.store.spaces_keyed_by_folder {
            self.repair_folded_spaces()?;
        }
        if self.store.spaces_keyed_by_folder {
            self.keep_places_over_null();
        }
        let read = read_local_spaces(self.db, &self.server_id, &self.store.entries)?;
        // CDXC:SettingsSync 2026-11-08 WHY:
        // Until every project's git origin and repository root are probed (a moment after gxserver starts) its key falls back to its folder name (`dir:trading`), and once they are its real key looked new next to that baseline: every start wrote each project's place again with a fresh stamp, so a computer with nothing filed undid the other computers' Spaces each time it started (found proving #488's follow-up on two throwaway gxservers). Spaces wait for the probe.
        if !read.remotes_probed {
            return Ok(());
        }
        let baseline = self.store.spaces_baseline.clone();
        let projects_added = baseline.as_ref().is_some_and(|baseline| {
            read.repos
                .iter()
                .any(|(project, _)| !baseline.repos.iter().any(|(known, _)| known == project))
        });
        let edits = derive_spaces_edits(
            local(&read),
            baseline.as_ref().map(local_baseline),
            &self.store.entries,
        );
        // This computer's first Spaces sync: what it has goes in as seeds (CDXC:SettingsSync
        // 2026-11-08 in gx-core hlc.rs), filling only what no computer synced yet.
        let first = baseline.is_none();
        let seed = ghostex_gx_core::settings_sync::seed_hlc_since(&self.server_id, now_ms());
        for (key, value) in edits {
            match value {
                Some(value) if first => {
                    if !self.store.entries.contains_key(&key) {
                        self.store.entries.insert(
                            key.clone(),
                            SyncEntry {
                                key,
                                value: Some(value),
                                hlc: seed.clone(),
                                parent: None,
                                origin: self.server_id.clone(),
                                origin_name: self.name.clone(),
                            },
                        );
                    }
                }
                value => {
                    self.edit(&key, value);
                }
            }
        }
        self.store.checkouts_kept_out = checkouts_kept_out(
            local(&read),
            baseline.as_ref().map(local_baseline),
            &self.store.entries,
            &self.store.checkouts_kept_out,
        );
        self.store.spaces_baseline = Some(baseline_of(read));
        if projects_added {
            self.apply_spaces()?;
        }
        Ok(())
    }

    /// Writes back the places this computer kept over a null (gx-core `places_kept_over_null`). It
    /// reads the baseline, whose keys were final when it was saved, so it runs before the origins
    /// are probed and so before this computer merges a removal made now.
    fn keep_places_over_null(&mut self) {
        let settled = std::mem::replace(&mut self.store.ignored_places_settled, true);
        let kept = self
            .store
            .spaces_baseline
            .as_ref()
            .map(|baseline| {
                places_kept_over_null(local_baseline(baseline), &self.store.entries, settled)
            })
            .unwrap_or_default();
        for (key, place) in kept {
            self.edit(&key, place);
        }
    }

    /// Once, when Spaces sync starts keying projects by repository and folder here: puts the
    /// projects of a repository that 11.0.0's sync folded into one Space back where the backup
    /// taken before sync first wrote this computer's Spaces had them (#488). It waits until every
    /// project's repository root is known, since until then the keys carry no folders.
    fn repair_folded_spaces(&mut self) -> Result<(), DomainStateError> {
        let read = read_local_spaces(self.db, &self.server_id, &self.store.entries)?;
        if !read.remotes_probed {
            return Ok(());
        }
        self.store.spaces_keyed_by_folder = true;
        if !self.store.spaces_backed_up {
            return Ok(());
        }
        let Some((path, backup)) = first_spaces_backup(self.state) else {
            return Ok(());
        };
        let (Some(spaces), Some(collections)) = (
            backup.get("sidebarSpaces"),
            backup.get("sidebarProjectCollections"),
        ) else {
            return Ok(());
        };
        let Some(repaired) = repair_folded_spaces(local(&read), spaces, collections) else {
            return Ok(());
        };
        eprintln!(
            "[gxserver] settings sync: put back the Spaces of projects that share a repository from {} (#488)",
            path.display()
        );
        write_local_spaces(self.state, self.db, &repaired.spaces, &repaired.collections)?;
        crate::server::inbox_http::publish_mutes(self.state);
        let moved = self.describe_moves(spaces_moves(
            &read.spaces,
            &read.collections,
            &repaired.spaces,
            &repaired.collections,
        ))?;
        if let Some(moved) = moved {
            let file = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            self.store.add_move(
                format!("Put back where they were before Ghostex 11.0.0's sync moved them (from backups/{file}): {moved}"),
                now_ms(),
            );
        }
        Ok(())
    }

    /// These moves as one sentence (`product-x, ai and 3 more to Product; trading out of
    /// Research`), or `None` when there are none.
    fn describe_moves(&self, moves: Vec<SpacesMove>) -> Result<Option<String>, DomainStateError> {
        if moves.is_empty() {
            return Ok(None);
        }
        let names: BTreeMap<String, String> =
            crate::domain::DomainRepository::new(self.db, &self.server_id)
                .list_projects_without_session_history()?
                .iter()
                .filter_map(|project| {
                    Some((
                        project.get("projectId")?.as_str()?.to_string(),
                        project.get("name")?.as_str()?.to_string(),
                    ))
                })
                .collect();
        let mut by_place: Vec<(String, Vec<String>)> = Vec::new();
        for moved in moves {
            let name = names.get(&moved.project).cloned().unwrap_or(moved.project);
            let place = match (moved.to, moved.from) {
                (Some(to), Some(from)) if moved.taken_out => format!("out of {from} to {to}"),
                (Some(to), _) => format!("to {to}"),
                (None, Some(from)) => format!("out of {from}"),
                (None, None) => continue,
            };
            match by_place.iter_mut().find(|(known, _)| *known == place) {
                Some((_, names)) => names.push(name),
                None => by_place.push((place, vec![name])),
            }
        }
        let parts: Vec<String> = by_place
            .into_iter()
            .map(|(place, names)| {
                let listed = match names.len() {
                    1 => names[0].clone(),
                    2..=4 => format!(
                        "{} and {}",
                        names[..names.len() - 1].join(", "),
                        names[names.len() - 1]
                    ),
                    count => format!("{} and {} more", names[..3].join(", "), count - 3),
                };
                format!("{listed} {place}")
            })
            .collect();
        Ok(Some(parts.join("; ")))
    }

    /// Merges another computer's entries, returning the new notes. On the first sync with that
    /// computer (`first`), Spaces and groups with the same name become one.
    pub(super) fn merge(&mut self, incoming: Vec<SyncEntry>, first: bool) -> Vec<SyncNote> {
        let incoming = self.incoming_that_syncs(incoming);
        if let Some(newest) = incoming.iter().map(|entry| entry.hlc.clone()).max() {
            if self
                .store
                .clock
                .as_ref()
                .is_none_or(|clock| *clock < newest)
            {
                self.store.clock = Some(newest);
            }
        }
        if first && self.enabled("spaces/") {
            self.spaces_named_apart |= spaces_named_apart(&self.store.entries, &incoming);
        }
        let tag_list_key = super::sidebar_tags::tag_list_key();
        let tag_list_before = self
            .store
            .entries
            .get(&tag_list_key)
            .and_then(|entry| entry.value.clone());
        let dropped = self.settings_dropped_by(&incoming);
        let outcome = merge_entries(&mut self.store.entries, incoming);
        if outcome.changed.contains(&tag_list_key) {
            self.keep_status_entries_merged(tag_list_before);
        }
        if first && self.enabled("spaces/") {
            for (key, value) in merge_spaces_by_name(&self.store.entries) {
                self.edit(&key, value);
            }
        }
        self.take_over_late(&outcome.changed);
        let at_ms = now_ms();
        let conflicts = self.keep_dropped_settings(dropped, outcome.conflicts);
        let conflicts = self.settle_for_primary(conflicts);
        let notes = conflicts
            .into_iter()
            // A value a computer only seeded (CDXC:SettingsSync in categories.rs) was never an edit
            // there, so losing it is no news.
            .filter(|conflict| !is_seed_hlc(&conflict.lost.hlc))
            .filter_map(|conflict| {
                let text = describe_spaces_key(&conflict, &self.store.entries)
                    .or_else(|| describe_setting_key(&conflict))
                    .or_else(|| describe_list_key(&conflict))?;
                Some(SyncNote {
                    conflict,
                    text,
                    at_ms,
                    undone: false,
                })
            })
            .collect();
        self.store.add_notes(notes)
    }

    /// Writes this computer's documents from the entries, after taking any edit made here since
    /// the last step (so a move made a moment ago is not undone).
    pub(super) fn import(&mut self) -> Result<(), DomainStateError> {
        self.export()?;
        let patch = self.import_values()?;
        self.back_up_before_following(&patch)?;
        // A new value from this step is no retry.
        for key in patch.keys() {
            self.retry_keys.remove(key);
            self.stop_going_back(key);
        }
        self.settings_patch.extend(patch);
        self.apply_spaces()
    }

    /// Writes this computer's Spaces and groups from the entries (after an export).
    ///
    /// CDXC:SettingsSync 2026-11-12 WHY:
    /// An export runs this on its own when it finds a project added here, so a project another computer already filed lands in its Space at once, without waiting for some other computer's next edit to bring an exchange (found proving Sidebar organization sync on two throwaway gxservers).
    fn apply_spaces(&mut self) -> Result<(), DomainStateError> {
        if !self.enabled("spaces/") {
            return Ok(());
        }
        let read = read_local_spaces(self.db, &self.server_id, &self.store.entries)?;
        if !read.remotes_probed {
            return Ok(());
        }
        let applied = apply_spaces_entries(
            &self.store.entries,
            local(&read),
            &self.store.checkouts_kept_out,
        );
        if applied.spaces != read.spaces || applied.collections != read.collections {
            if !self.store.spaces_backed_up {
                back_up_spaces(self.state, &read)?;
                self.store.spaces_backed_up = true;
            }
            write_local_spaces(self.state, self.db, &applied.spaces, &applied.collections)?;
            // Another computer muted a Space, or moved a project into or out of a muted one.
            crate::server::inbox_http::publish_mutes(self.state);
            // CDXC:SettingsSync 2026-11-08 WHY:
            // #488: a sync that moved 14 projects at once left no trace but the backup file. One sync step moving several projects now leaves a line in Settings > Sync saying which went where, and when.
            let moves = spaces_moves(
                &read.spaces,
                &read.collections,
                &applied.spaces,
                &applied.collections,
            );
            self.note_moves(moves, &read.repos)?;
            let written = read_local_spaces(self.db, &self.server_id, &self.store.entries)?;
            self.store.spaces_baseline = Some(baseline_of(written));
        }
        Ok(())
    }

    /// Lists what one sync step moved in Settings > Sync: every move when there are several, and
    /// always a project another computer took out of its Space or group, which is logged too.
    ///
    /// CDXC:SettingsSync 2026-12-22 WHY:
    /// A single project that left its Space after an update left no trace anywhere, because only three moves at once were listed and nothing was logged; finding what took it out meant reading another computer's old database pages.
    fn note_moves(
        &mut self,
        moves: Vec<SpacesMove>,
        repos: &[(String, String)],
    ) -> Result<(), DomainStateError> {
        let mut taken_out: Vec<SpacesMove> = Vec::new();
        let mut computers: Vec<String> = Vec::new();
        for moved in moves.iter().filter(|moved| moved.taken_out) {
            let repo = repos.iter().find(|(project, _)| *project == moved.project);
            let entry = repo.and_then(|(_, repo)| entry_taking_out(&self.store.entries, repo));
            // An Ungroup or an Undo made here is no news.
            let Some(entry) = entry.filter(|entry| entry.origin != self.server_id) else {
                continue;
            };
            let _ = self
                .state
                .logger
                .log_record(crate::logging::GxserverLogInput {
                    level: crate::logging::LogLevel::Warn,
                    event: "settingsSyncProjectLeftSpace".to_string(),
                    server_id: Some(self.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(json!({
                        "projectId": moved.project,
                        "from": moved.from,
                        "to": moved.to,
                        "key": entry.key,
                        "stamp": entry.hlc,
                        "origin": entry.origin,
                        "originName": entry.origin_name,
                    })),
                });
            if !computers.contains(&entry.origin_name) {
                computers.push(entry.origin_name.clone());
            }
            taken_out.push(moved.clone());
        }
        let listed = if moves.len() >= SEVERAL_MOVES {
            moves
        } else {
            taken_out
        };
        let count = match listed.len() {
            1 => "1 project".to_string(),
            count => format!("{count} projects"),
        };
        if let Some(text) = self.describe_moves(listed)? {
            let from = match computers.is_empty() {
                true => String::new(),
                false => format!(" (from {})", computers.join(", ")),
            };
            self.store
                .add_move(format!("Sync moved {count}: {text}{from}"), now_ms());
        }
        Ok(())
    }

    /// The categories this computer syncs (the group's own keys always).
    pub(super) fn enabled_categories(&self) -> Vec<&'static str> {
        [GROUP_CATEGORY, ALWAYS_CATEGORY, PRIMARY_CATEGORY]
            .into_iter()
            .chain(SYNC_CATEGORIES.iter().map(|category| category.prefix))
            .filter(|prefix| self.enabled(&format!("{prefix}/")))
            .collect()
    }

    /// The entries this computer sends: the categories it syncs.
    pub(super) fn outgoing(&self) -> Vec<SyncEntry> {
        self.store
            .entries
            .values()
            .filter(|entry| self.enabled(&entry.key))
            .cloned()
            .collect()
    }

    /// What a phone gets: everything but Skills, whose files are too big to keep on a phone, so a
    /// phone never carries skills between computers.
    pub(super) fn outgoing_to_phone(&self) -> Vec<SyncEntry> {
        self.outgoing()
            .into_iter()
            .filter(|entry| key_category(&entry.key) != PHONE_LEFT_OUT)
            .collect()
    }

    /// The fingerprint of the entries of the categories both this computer and one that syncs
    /// `theirs` sync, so two computers that hold the same can tell without sending them.
    pub(super) fn digest_with(&self, theirs: &[String]) -> String {
        entries_digest(self.store.entries.values().filter(|entry| {
            self.enabled(&entry.key)
                && theirs
                    .iter()
                    .any(|prefix| *prefix == key_category(&entry.key))
        }))
    }

    pub(super) fn digest(&self) -> String {
        entries_digest(
            self.store
                .entries
                .values()
                .filter(|entry| self.enabled(&entry.key)),
        )
    }
}

fn local(read: &LocalSpacesRead) -> LocalSpaces<'_> {
    LocalSpaces {
        spaces: &read.spaces,
        collections: &read.collections,
        repos: &read.repos,
    }
}

fn local_baseline(baseline: &SpacesBaseline) -> LocalSpaces<'_> {
    LocalSpaces {
        spaces: &baseline.spaces,
        collections: &baseline.collections,
        repos: &baseline.repos,
    }
}

fn baseline_of(read: LocalSpacesRead) -> SpacesBaseline {
    SpacesBaseline {
        spaces: read.spaces,
        collections: read.collections,
        repos: read.repos,
    }
}

/// How many projects one sync step moves before Settings > Sync lists them all.
const SEVERAL_MOVES: usize = 3;

/// The oldest Spaces backup sync saved here (the one taken before it first wrote them), with
/// its path.
fn first_spaces_backup(state: &AppState) -> Option<(std::path::PathBuf, Value)> {
    let folder = state.paths.root_dir.join("backups");
    let path = std::fs::read_dir(&folder)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("settings-sync-spaces-") && name.ends_with(".json")
                })
        })
        .min()?;
    let backup = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
    Some((path, backup))
}

/// This computer's Spaces and groups as they were before sync first touched them, in
/// `<gxserver state>/backups/settings-sync-spaces-<time>.json`. Sync writes nothing when this fails.
fn back_up_spaces(state: &AppState, read: &LocalSpacesRead) -> Result<(), DomainStateError> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = state
        .paths
        .root_dir
        .join("backups")
        .join(format!("settings-sync-spaces-{stamp}.json"));
    let bytes = serde_json::to_vec_pretty(&json!({
        "sidebarSpaces": read.spaces,
        "sidebarProjectCollections": read.collections,
    }))
    .unwrap_or_default();
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| ghostex_paths::durable_file::write_durably(&path, &bytes))
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("Settings sync could not back up the Spaces: {error}"),
        })
}
