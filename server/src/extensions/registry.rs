use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::paths::GxserverPaths;

use super::{
    activate_staged_payload, apply_state_patch, catalog_zip_url, check_install_approval,
    default_store_entry, fetch_catalog, read_manifest, read_store, read_zip_store_content,
    stage_local_payload, stage_zip_payload, store_entry_for_install, validate_extension_id,
    write_store, ExtensionBadge, ExtensionCatalogSnapshot, ExtensionError,
    ExtensionInstallApproval, ExtensionLaunchContext, ExtensionResult, ExtensionRuntime,
    ExtensionRuntimeStatus, ExtensionStatePatch, ExtensionStoreEntry, InstalledExtension,
    StoreEntryContent,
};

/// How long after the user's tap on a thread's panel the extension may message that thread.
const SESSION_TAP_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);
/// Where gxserver posts an agent's message on the extension's own server.
pub(crate) const AGENT_MESSAGE_SERVER_PATH: &str = "/ghostex/agent-message";
const AGENT_MESSAGE_ANSWER_MAX_BYTES: u64 = 64 * 1024;

#[derive(Clone)]
pub(crate) struct ExtensionRegistry {
    pub(super) extensions_dir: PathBuf,
    pub(super) store_file: PathBuf,
    gate: Arc<Mutex<()>>,
    pub(super) runtime: ExtensionRuntime,
    /// Sidebar and side panel documents (panel.rs).
    pub(super) panels: super::PanelStore,
    /// The home folder whose agents get an extension's skill (skills.rs).
    agent_home: PathBuf,
    /// By `(extension, <projectId>:<sessionId>)`: when the user last tapped that thread's panel,
    /// which lets the extension send that thread one message (ext_api.rs `sessionMessage`).
    taps: Arc<Mutex<std::collections::HashMap<(String, String), std::time::Instant>>>,
    /// Store README, changelog and icon by zip SHA-256: a published zip never changes under its hash.
    store_content: Arc<Mutex<HashMap<String, StoreEntryContent>>>,
    /// The last catalog read and when, for [`Self::store_entry_content`]. Its own lock, held
    /// while a fetch runs, so Store requests that arrive together wait for one fetch and share it
    /// instead of queueing behind an install on `gate`.
    recent_catalog: Arc<Mutex<Option<(Instant, ExtensionCatalogSnapshot)>>>,
    /// Script extensions' engines, slots and dev folders (script/).
    scripts: super::script::ScriptHost,
    /// Monotonic generation per extension bumped on install, re-enable, or live reload so open
    /// sidebar web pages reload cleanly without restarting Ghostex.
    page_generations: Arc<Mutex<HashMap<String, u64>>>,
    /// `ghostex extensions dev` folders of sidebar extensions by id (sidebar_dev.rs).
    dev_sidebars: Arc<Mutex<HashMap<String, PathBuf>>>,
}

/*
CDXC:Extensions 2026-11-14 WHY:
The Store asks gxserver once per extension that is not installed (README, changelog, icon). Each
request fetched catalog.json again, one at a time under the registry lock, so the icons appeared
one after another. They reuse a catalog read in the last few minutes instead. Installing still
reads the catalog fresh, so a zip is always checked against the current hash.
*/
const RECENT_CATALOG_TTL: Duration = Duration::from_secs(5 * 60);

/// The extensions already reported as skipped, by id and message: the listing runs on every panel
/// change and sidebar read, so each one is reported once per run (again only if its error changes).
fn log_skipped_extension_once(id: &str, message: &str) {
    static LOGGED: std::sync::Mutex<Option<std::collections::HashSet<(String, String)>>> =
        std::sync::Mutex::new(None);
    let mut logged = LOGGED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let first = logged
        .get_or_insert_with(Default::default)
        .insert((id.to_string(), message.to_string()));
    if first {
        eprintln!("[gxserver] Skipping installed extension {id}: {message}");
    }
}

impl ExtensionRegistry {
    pub(crate) fn new_with_api_url(paths: &GxserverPaths, api_url: String) -> Self {
        let records = super::server_record::ServerRecords::new(&paths.extensions_dir);
        // Servers an earlier gxserver started and left running (server_record.rs).
        records.stop_left_over_in_background();
        let registry = Self {
            extensions_dir: paths.extensions_dir.clone(),
            store_file: paths.extensions_store_file.clone(),
            gate: Arc::new(Mutex::new(())),
            runtime: ExtensionRuntime::new(api_url, records),
            store_content: Arc::new(Mutex::new(HashMap::new())),
            recent_catalog: Arc::new(Mutex::new(None)),
            panels: super::PanelStore::new(&paths.extensions_dir),
            agent_home: paths.agent_config_home_dir().to_path_buf(),
            taps: Arc::default(),
            scripts: super::script::ScriptHost::new(),
            page_generations: Arc::new(Mutex::new(HashMap::new())),
            dev_sidebars: Arc::default(),
        };
        for id in super::RETIRED_OFFICIAL_EXTENSIONS {
            let payload_dir = registry.installed_dir().join(id);
            let retired = id == "storybook" && payload_dir.exists()
                || read_manifest(&payload_dir, Some(id)).is_ok_and(|manifest| {
                    super::is_retired_official_extension(id, &manifest.author)
                });
            if retired {
                if let Err(error) = registry.uninstall(id) {
                    eprintln!("Could not retire the {id} extension: {error}");
                }
            }
        }
        // The skills follow the switches as they stand at start (`follow_skill`): an extension
        // turned off before skills followed the switch (or while this gxserver was not running)
        // still had its skill in place, and one that is on may have lost its folder (removed by
        // hand, or by an older settings sync on another computer).
        if let Ok(store) = read_store(&registry.store_file) {
            for (id, state) in &store {
                let Some(name) = state.skill_installed.as_deref() else {
                    continue;
                };
                if !state.enabled {
                    super::skills::remove_skill(&registry.agent_home, id, name);
                    continue;
                }
                let folder = registry
                    .agent_home
                    .join(crate::agent_skills::CANONICAL_AGENT_SKILLS_DIR)
                    .join(name);
                if !folder.exists() {
                    if let Ok(manifest) =
                        read_manifest(&registry.installed_dir().join(id), Some(id))
                    {
                        let _ = registry.follow_skill(id, &manifest, state);
                    }
                }
            }
        }
        registry
    }

    pub(crate) fn list(&self) -> ExtensionResult<Vec<InstalledExtension>> {
        self.scan_installed()
    }

    pub(crate) fn catalog(&self) -> ExtensionResult<ExtensionCatalogSnapshot> {
        let mut recent = self
            .recent_catalog
            .lock()
            .map_err(|_| ExtensionError::internal("Extension catalog cache lock is poisoned."))?;
        let snapshot = fetch_catalog(&self.extensions_dir)?;
        *recent = Some((Instant::now(), snapshot.clone()));
        Ok(snapshot)
    }

    /// The catalog of the last read that worked, at once and without the network.
    pub(crate) fn cached_catalog(&self) -> ExtensionResult<ExtensionCatalogSnapshot> {
        super::catalog::cached_catalog(&self.extensions_dir)
    }

    /// The catalog read in the last [`RECENT_CATALOG_TTL`], or a fresh read that the next Store
    /// requests reuse.
    fn recent_catalog(&self) -> ExtensionResult<ExtensionCatalogSnapshot> {
        let mut recent = self
            .recent_catalog
            .lock()
            .map_err(|_| ExtensionError::internal("Extension catalog cache lock is poisoned."))?;
        if let Some((read_at, snapshot)) = recent.as_ref() {
            if read_at.elapsed() < RECENT_CATALOG_TTL {
                return Ok(snapshot.clone());
            }
        }
        let snapshot = fetch_catalog(&self.extensions_dir)?;
        *recent = Some((Instant::now(), snapshot.clone()));
        Ok(snapshot)
    }

    /// The README, changelog and icon of a Store entry, read from its hash-verified zip, so the
    /// Store shows them before the extension is installed.
    pub(crate) fn store_entry_content(&self, id: &str) -> ExtensionResult<StoreEntryContent> {
        validate_extension_id(id)?;
        let (zip_url, sha256, icon) = {
            let snapshot = self.recent_catalog()?;
            let entry = snapshot
                .catalog
                .extensions
                .iter()
                .find(|entry| entry.manifest.name == id)
                .ok_or_else(|| {
                    ExtensionError::not_found(format!(
                        "Extension {id:?} was not found in the configured catalog."
                    ))
                })?;
            (
                catalog_zip_url(&snapshot.url, &entry.zip)?,
                entry.sha256.to_ascii_lowercase(),
                entry.manifest.icon.clone(),
            )
        };
        if let Some(content) = self
            .store_content
            .lock()
            .ok()
            .and_then(|cache| cache.get(&sha256).cloned())
        {
            return Ok(content);
        }
        let content = read_zip_store_content(&self.extensions_dir, &zip_url, &sha256, &icon)?;
        if let Ok(mut cache) = self.store_content.lock() {
            cache.insert(sha256, content.clone());
        }
        Ok(content)
    }

    pub(crate) fn install_local(
        &self,
        source: &Path,
        approval: Option<&ExtensionInstallApproval>,
    ) -> ExtensionResult<InstalledExtension> {
        let (work_dir, staged_payload, manifest) =
            stage_local_payload(&self.extensions_dir, source)?;
        let result = (|| {
            let _guard = self.lock()?;
            self.activate_install(&staged_payload, manifest, approval)
        })();
        let _ = fs::remove_dir_all(work_dir);
        result
    }

    /// Puts a changed folder over the sidebar extension `id`, without an approval (sidebar_dev.rs).
    /// Whether it is still installed is looked up under the lock, so a save never brings back one
    /// that was just uninstalled.
    pub(super) fn reinstall_sidebar(
        &self,
        id: &str,
        source: &Path,
    ) -> ExtensionResult<InstalledExtension> {
        let _guard = self.lock()?;
        self.sidebar_extension(id)?;
        let (work_dir, staged_payload, manifest) =
            stage_local_payload(&self.extensions_dir, source)?;
        let result = if manifest.name == id {
            self.activate_install(&staged_payload, manifest, None)
        } else {
            Err(ExtensionError::bad_request(format!(
                "The folder's extension is now called {:?}, not {id:?}.",
                manifest.name
            )))
        };
        let _ = fs::remove_dir_all(work_dir);
        result
    }

    pub(crate) fn install_from_catalog(
        &self,
        id: &str,
        approval: Option<&ExtensionInstallApproval>,
    ) -> ExtensionResult<InstalledExtension> {
        validate_extension_id(id)?;
        let snapshot = self.catalog()?;
        let entry = snapshot
            .catalog
            .extensions
            .iter()
            .find(|entry| entry.manifest.name == id)
            .ok_or_else(|| {
                ExtensionError::not_found(format!(
                    "Extension {id:?} was not found in the configured catalog."
                ))
            })?;
        let zip_url = catalog_zip_url(&snapshot.url, &entry.zip)?;
        self.install_zip(id, &zip_url, &entry.sha256, approval)
    }

    pub(crate) fn install_zip(
        &self,
        id: &str,
        url: &str,
        expected_sha256: &str,
        approval: Option<&ExtensionInstallApproval>,
    ) -> ExtensionResult<InstalledExtension> {
        let (work_dir, staged_payload, manifest) =
            stage_zip_payload(&self.extensions_dir, id, url, expected_sha256)?;
        let result = (|| {
            let _guard = self.lock()?;
            self.activate_install(&staged_payload, manifest, approval)
        })();
        let _ = fs::remove_dir_all(work_dir);
        result
    }

    pub(crate) fn uninstall(&self, id: &str) -> ExtensionResult<()> {
        validate_extension_id(id)?;
        let _guard = self.lock()?;
        self.stop_servers(id)?;
        self.runtime.forget_page_token(id);
        let destination = self.installed_dir().join(id);
        let metadata = fs::symlink_metadata(&destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ExtensionError::not_found(format!("Extension {id:?} is not installed."))
            } else {
                ExtensionError::internal(format!(
                    "Could not inspect installed extension {id}: {error}"
                ))
            }
        })?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(ExtensionError::internal(format!(
                "Installed extension path is not a normal directory: {}",
                destination.display()
            )));
        }
        let previous_store = read_store(&self.store_file)?;
        if let Some(name) = previous_store
            .get(id)
            .and_then(|state| state.skill_installed.as_deref())
        {
            super::skills::remove_skill(&self.agent_home, id, name);
        }
        let mut updated_store = previous_store.clone();
        updated_store.remove(id);
        write_store(&self.store_file, &updated_store)?;
        fs::remove_dir_all(&destination).map_err(|error| {
            let restore_error = write_store(&self.store_file, &previous_store).err();
            ExtensionError::internal(match restore_error {
                Some(restore_error) => format!(
                    "Could not uninstall extension {id}: {error}. Restoring its state also failed: {restore_error}"
                ),
                None => format!("Could not uninstall extension {id}: {error}"),
            })
        })?;
        self.panels.remove_extension(id)?;
        // Its own data folder (GHOSTEX_EXTENSION_DATA_DIR) goes with it.
        let _ = fs::remove_dir_all(self.extensions_dir.join("data").join(id));
        Ok(())
    }

    /// Notes the user's tap on a thread's panel of this extension.
    pub(crate) fn note_session_panel_tap(&self, id: &str, session: &str) {
        if let Ok(mut taps) = self.taps.lock() {
            taps.retain(|_, at| at.elapsed() < SESSION_TAP_WINDOW);
            taps.insert(
                (id.to_string(), session.to_string()),
                std::time::Instant::now(),
            );
        }
    }

    /// Uses up a tap the user made on this thread's panel in the last minute, if there is one.
    pub(crate) fn take_session_panel_tap(&self, id: &str, session: &str) -> bool {
        self.taps.lock().is_ok_and(|mut taps| {
            taps.remove(&(id.to_string(), session.to_string()))
                .is_some_and(|at| at.elapsed() < SESSION_TAP_WINDOW)
        })
    }

    /// Posts an agent's message to the extension's server and returns its JSON answer.
    pub(crate) fn send_agent_message(
        &self,
        id: &str,
        event: &serde_json::Value,
    ) -> ExtensionResult<serde_json::Value> {
        let (url, token) = self
            .runtime
            .server_and_token(id)
            .ok_or_else(|| ExtensionError {
                code: "conflict",
                message: format!("{id} isn't running right now. Try again in a moment."),
            })?;
        let response = crate::http_agent::agent()
            .post(format!(
                "{}{AGENT_MESSAGE_SERVER_PATH}",
                url.trim_end_matches('/')
            ))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(15)))
            .build()
            .send(event.to_string().as_str())
            .map_err(|error| ExtensionError::internal(format!("{id} didn't answer: {error}")))?;
        let status = response.status().as_u16();
        let text = response
            .into_body()
            .with_config()
            .limit(AGENT_MESSAGE_ANSWER_MAX_BYTES)
            .read_to_string()
            .map_err(|error| {
                ExtensionError::internal(format!("{id}'s answer was unreadable: {error}"))
            })?;
        let answer: serde_json::Value =
            serde_json::from_str(&text).unwrap_or(serde_json::json!({ "text": text }));
        if (200..300).contains(&status) {
            Ok(answer)
        } else {
            Err(ExtensionError {
                code: if status == 409 {
                    "conflict"
                } else {
                    "badRequest"
                },
                message: answer
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("The extension refused the message.")
                    .to_string(),
            })
        }
    }

    pub(crate) fn update_state(
        &self,
        id: &str,
        patch: ExtensionStatePatch,
    ) -> ExtensionResult<InstalledExtension> {
        validate_extension_id(id)?;
        let _guard = self.lock()?;
        let manifest =
            read_manifest(&self.installed_dir().join(id), Some(id)).map_err(|error| {
                if !self.installed_dir().join(id).exists() {
                    ExtensionError::not_found(format!("Extension {id:?} is not installed."))
                } else {
                    error
                }
            })?;
        let mut store = read_store(&self.store_file)?;
        // A payload that was never installed through Ghostex gets no store entry here either, so
        // it can't be turned into one `start` would run (see `start`).
        let state = store.get_mut(id).ok_or_else(|| {
            ExtensionError::bad_request(format!(
                "Extension {id:?} wasn't installed through Ghostex. Install it in Settings > Extensions."
            ))
        })?;
        let was_enabled = state.enabled;
        apply_state_patch(&manifest, state, patch)?;
        let skill_install = if state.enabled != was_enabled {
            self.follow_skill(id, &manifest, state)
        } else {
            None
        };
        if !state.enabled {
            self.stop_servers(id)?;
            self.runtime.forget_page_token(id);
        } else if !was_enabled {
            self.bump_page_generation(id);
        }
        let installed = InstalledExtension {
            runtime: self.runtime_status(id, &manifest, state),
            badge: self.runtime.badge(id),
            id: id.to_string(),
            manifest,
            state: state.clone(),
            skill_install,
        };
        write_store(&self.store_file, &store)?;
        Ok(installed)
    }

    /// The skill the user installed with the extension is in place exactly while the extension
    /// is on: turning it on puts it back, turning it off takes it out. `skill_installed` keeps
    /// the user's yes either way, and an uninstall removes it for good.
    ///
    /// CDXC:Extensions 2026-11-18 DECISION:
    /// User, of Work items (the Thread brief extension): "extension still needs to be enabled so
    /// the skill gets loaded automatically when it's on only". Before, a skill stayed installed
    /// until the extension was uninstalled, so agents kept reading it while it was off.
    /// Returns what turning it on did with the skill, for the extension's answer
    /// (`skillInstall`, which Settings > Extensions shows), when it could not go in.
    fn follow_skill(
        &self,
        id: &str,
        manifest: &super::ExtensionManifest,
        state: &ExtensionStoreEntry,
    ) -> Option<serde_json::Value> {
        let name = state.skill_installed.as_deref()?;
        if !state.enabled {
            super::skills::remove_skill(&self.agent_home, id, name);
            return None;
        }
        let skill = manifest.skill.as_ref().filter(|skill| skill.name == name)?;
        let payload_dir = self.installed_dir().join(id);
        let outcome = super::skills::install_skill(&self.agent_home, id, &payload_dir, skill);
        if let Err(reason) = &outcome {
            eprintln!("[gxserver] Extension {id}: its skill {name} was not put back: {reason}");
        }
        Some(super::skills::skill_report(name, &outcome.map(|()| true)))
    }

    /// The skill side of an install: a first install puts the skill in when the user asked for
    /// it, an update refreshes the one the user installed (removing it if the new version ships
    /// none or renamed it), and nothing replaces a skill this extension didn't put there.
    /// Returns what happened, for the install card.
    fn settle_install_skill(
        &self,
        id: &str,
        manifest: &super::ExtensionManifest,
        state: &mut ExtensionStoreEntry,
        approval: Option<&ExtensionInstallApproval>,
    ) -> Option<serde_json::Value> {
        let previous = state.skill_installed.take();
        let asked = approval.is_some_and(|approval| approval.skill);
        let Some(skill) = &manifest.skill else {
            if let Some(previous) = previous {
                super::skills::remove_skill(&self.agent_home, id, &previous);
            }
            return None;
        };
        if let Some(previous) = previous
            .as_deref()
            .filter(|previous| *previous != skill.name)
        {
            super::skills::remove_skill(&self.agent_home, id, previous);
        }
        if previous.is_none() && !asked {
            return None;
        }
        let payload_dir = self.installed_dir().join(id);
        let outcome = super::skills::install_skill(&self.agent_home, id, &payload_dir, skill);
        if outcome.is_ok() {
            state.skill_installed = Some(skill.name.clone());
        }
        Some(super::skills::skill_report(
            &skill.name,
            &outcome.map(|()| true),
        ))
    }

    fn activate_install(
        &self,
        staged_payload: &Path,
        manifest: super::ExtensionManifest,
        approval: Option<&ExtensionInstallApproval>,
    ) -> ExtensionResult<InstalledExtension> {
        let id = manifest.name.clone();
        if id == "storybook" {
            return Err(ExtensionError::bad_request(
                "Storybook is now a built-in view. Open it from the project view picker.",
            ));
        }
        if super::canvas_migration::is_canvas_extension(&id, &manifest.author) {
            return Err(ExtensionError::bad_request(
                "Canvas is built into Ghostex now. Open it from Open a view.",
            ));
        }
        if super::is_retired_official_extension(&id, &manifest.author) {
            return Err(ExtensionError::bad_request(format!(
                "The {id} extension was retired and can no longer be installed."
            )));
        }
        let previous_manifest = read_manifest(&self.installed_dir().join(&id), Some(&id)).ok();
        check_install_approval(&manifest, previous_manifest.as_ref(), approval)?;
        self.stop_servers(&id)?;
        self.runtime.forget_page_token(&id);
        let mut store = read_store(&self.store_file)?;
        let mut state = store_entry_for_install(&manifest, store.get(&id), approval);
        activate_staged_payload(&self.installed_dir(), &id, staged_payload)?;
        let skill_install = self.settle_install_skill(&id, &manifest, &mut state, approval);
        // An update while the extension is off leaves its skill out until it is turned on.
        if !state.enabled {
            let _ = self.follow_skill(&id, &manifest, &state);
        }
        store.insert(id.clone(), state.clone());
        write_store(&self.store_file, &store)?;
        self.bump_page_generation(&id);
        Ok(InstalledExtension {
            runtime: self.runtime_status(&id, &manifest, &state),
            badge: self.runtime.badge(&id),
            skill_install,
            id,
            manifest,
            state,
        })
    }

    /// The listing itself. Reads without `gate` so listing never waits behind an install or
    /// update: every write it could see is an atomic rename.
    pub(super) fn scan_installed(&self) -> ExtensionResult<Vec<InstalledExtension>> {
        let installed_dir = self.installed_dir();
        match fs::create_dir_all(&installed_dir) {
            Ok(()) => {}
            Err(error) => {
                return Err(ExtensionError::internal(format!(
                    "Could not create installed extensions directory {}: {error}",
                    installed_dir.display()
                )));
            }
        }
        let store = read_store(&self.store_file)?;
        let mut entries = fs::read_dir(&installed_dir)
            .map_err(|error| {
                ExtensionError::internal(format!(
                    "Could not scan installed extensions directory {}: {error}",
                    installed_dir.display()
                ))
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                ExtensionError::internal(format!("Could not scan installed extensions: {error}"))
            })?;
        entries.sort_by_key(|entry| entry.file_name());
        let mut installed = Vec::new();
        for entry in entries {
            let metadata = fs::symlink_metadata(entry.path()).map_err(|error| {
                ExtensionError::internal(format!(
                    "Could not inspect installed extension {}: {error}",
                    entry.path().display()
                ))
            })?;
            if metadata.file_type().is_symlink() {
                return Err(ExtensionError::internal(format!(
                    "Installed extension path may not be a symlink: {}",
                    entry.path().display()
                )));
            }
            if !metadata.is_dir() {
                continue;
            }
            let id = entry
                .file_name()
                .into_string()
                .map_err(|_| ExtensionError::internal("Installed extension id is not UTF-8."))?;
            validate_extension_id(&id)?;
            if id == "storybook" {
                continue;
            }
            // CDXC:Extensions 2026-11-19 WHY:
            // An installed manifest this gxserver cannot read or validate (a newer extension's shape after going back to an older Ghostex, a damaged file) is left out of the listing, not allowed to fail it: one such extension must not hide every other, nor stop the sidebar panels.
            let manifest = match read_manifest(&entry.path(), Some(&id)) {
                Ok(manifest) => manifest,
                Err(error) => {
                    log_skipped_extension_once(&id, &error.to_string());
                    continue;
                }
            };
            if super::is_retired_official_extension(&id, &manifest.author) {
                continue;
            }
            // A payload never installed through Ghostex lists as off: it can't start or be
            // served (see `start`), only uninstalled.
            let state = store
                .get(&id)
                .cloned()
                .unwrap_or_else(|| ExtensionStoreEntry {
                    enabled: false,
                    ..default_store_entry(&manifest)
                });
            installed.push(InstalledExtension {
                runtime: self.runtime_status(&id, &manifest, &state),
                badge: self.runtime.badge(&id),
                skill_install: None,
                id,
                manifest,
                state,
            });
        }
        Ok(installed)
    }

    pub(crate) fn extensions_dir(&self) -> &Path {
        &self.extensions_dir
    }

    pub(crate) fn page_generation(&self, id: &str) -> u64 {
        self.page_generations
            .lock()
            .ok()
            .and_then(|generations| generations.get(id).copied())
            .unwrap_or(0)
    }

    pub(super) fn dev_sidebar(&self, id: &str) -> Option<PathBuf> {
        self.dev_sidebars.lock().ok()?.get(id).cloned()
    }

    /// Sets or, with `None`, ends the folder a sidebar reloads from. Returns the one it had.
    pub(super) fn set_dev_sidebar(&self, id: &str, folder: Option<PathBuf>) -> Option<PathBuf> {
        let mut folders = self.dev_sidebars.lock().ok()?;
        match folder {
            Some(folder) => folders.insert(id.to_string(), folder),
            None => folders.remove(id),
        }
    }

    pub(crate) fn bump_page_generation(&self, id: &str) -> u64 {
        let Ok(mut generations) = self.page_generations.lock() else {
            return 0;
        };
        let entry = generations.entry(id.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    pub(super) fn installed_dir(&self) -> PathBuf {
        self.extensions_dir.join("installed")
    }

    pub(crate) fn static_root(&self, id: &str) -> ExtensionResult<PathBuf> {
        validate_extension_id(id)?;
        let payload_dir = self.installed_dir().join(id);
        let manifest = read_manifest(&payload_dir, Some(id)).map_err(|error| {
            if payload_dir.exists() {
                error
            } else {
                ExtensionError::not_found(format!("Extension {id:?} is not installed."))
            }
        })?;
        // Never served for a payload that wasn't installed through Ghostex (see `start`).
        let state = read_store(&self.store_file)?
            .get(id)
            .cloned()
            .ok_or_else(|| {
                ExtensionError::not_found(format!(
                    "Extension {id:?} wasn't installed through Ghostex."
                ))
            })?;
        if !state.enabled {
            return Err(ExtensionError::not_found(format!(
                "Extension {id:?} is disabled."
            )));
        }
        let static_dir = manifest
            .server
            .and_then(|server| server.static_dir)
            .ok_or_else(|| {
                ExtensionError::not_found(format!("Extension {id:?} is not a static extension."))
            })?;
        let canonical_payload = fs::canonicalize(&payload_dir).map_err(|error| {
            ExtensionError::internal(format!(
                "Could not resolve installed extension {id}: {error}"
            ))
        })?;
        let canonical_static = fs::canonicalize(payload_dir.join(static_dir)).map_err(|error| {
            ExtensionError::internal(format!(
                "Could not resolve static files for extension {id}: {error}"
            ))
        })?;
        if !canonical_static.starts_with(&canonical_payload) || !canonical_static.is_dir() {
            return Err(ExtensionError::bad_request(format!(
                "Static files for extension {id:?} must stay inside its installed payload."
            )));
        }
        Ok(canonical_static)
    }

    pub(crate) fn static_icon_path(
        &self,
        id: &str,
        requested_relative: &Path,
    ) -> ExtensionResult<Option<PathBuf>> {
        validate_extension_id(id)?;
        let payload_dir = self.installed_dir().join(id);
        let manifest = read_manifest(&payload_dir, Some(id)).map_err(|error| {
            if payload_dir.exists() {
                error
            } else {
                ExtensionError::not_found(format!("Extension {id:?} is not installed."))
            }
        })?;
        // The extension's icon, and a sidebar extension's mode and side panel icons.
        let icons = std::iter::once(manifest.icon.clone())
            .chain(
                manifest
                    .sidebar
                    .as_ref()
                    .and_then(|sidebar| sidebar.mode.as_ref())
                    .and_then(|mode| mode.icon.clone()),
            )
            .chain(
                manifest
                    .side_panel
                    .as_ref()
                    .and_then(|panel| panel.icon.clone()),
            )
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        let Some(manifest_icon) = icons.into_iter().find(|icon| requested_relative == icon) else {
            return Ok(None);
        };
        let canonical_payload = fs::canonicalize(&payload_dir).map_err(|error| {
            ExtensionError::internal(format!(
                "Could not resolve installed extension {id}: {error}"
            ))
        })?;
        let canonical_icon =
            fs::canonicalize(payload_dir.join(manifest_icon)).map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    ExtensionError::not_found(format!("Extension {id:?} icon was not found."))
                } else {
                    ExtensionError::internal(format!(
                        "Could not resolve installed extension {id} icon: {error}"
                    ))
                }
            })?;
        if !canonical_icon.starts_with(&canonical_payload) || !canonical_icon.is_file() {
            return Err(ExtensionError::bad_request(format!(
                "Icon for extension {id:?} must stay inside its installed payload."
            )));
        }
        Ok(Some(canonical_icon))
    }

    pub(crate) fn start(
        &self,
        id: &str,
        context: ExtensionLaunchContext,
    ) -> ExtensionResult<ExtensionRuntimeStatus> {
        validate_extension_id(id)?;
        if id == "storybook" {
            return Err(ExtensionError::bad_request(
                "Storybook is now a built-in view.",
            ));
        }
        let handle = {
            let _guard = self.lock()?;
            let payload_dir = self.installed_dir().join(id);
            let manifest = read_manifest(&payload_dir, Some(id)).map_err(|error| {
                if payload_dir.exists() {
                    error
                } else {
                    ExtensionError::not_found(format!("Extension {id:?} is not installed."))
                }
            })?;
            if super::is_retired_official_extension(id, &manifest.author) {
                return Err(ExtensionError::bad_request(format!(
                    "The {id} extension was retired."
                )));
            }
            // CDXC:Extensions 2026-11-08 DECISION:
            // GitHub #495 follow-up (Q1860, "settings only"): only an extension installed through
            // Ghostex has a store entry, so a payload put into the extensions folder some other way is
            // never started, whoever asks. The owner installs it from Settings > Extensions.
            let state = read_store(&self.store_file)?.get(id).cloned().ok_or_else(|| {
                ExtensionError::bad_request(format!(
                    "Extension {id:?} wasn't installed through Ghostex, so it can't start. Install it in Settings > Extensions."
                ))
            })?;
            if !state.enabled {
                return Err(ExtensionError::bad_request(format!(
                    "Extension {id:?} is disabled."
                )));
            }
            // The badge belongs to the run that set it (`panel_entry` in sidebar.rs).
            if super::sidebar::runs_command_server(&manifest)
                && manifest.sidebar.is_some()
                && !self.runtime.is_running(id)?
            {
                if let Err(error) = self.panels.drop_badge(&manifest, &payload_dir) {
                    eprintln!("Could not clear the old badge of extension {id}: {error}");
                }
            }
            // Register the process under `registry.gate` so a concurrent disable, uninstall or
            // update sees it in `stop_servers`, then release `registry.gate` before waiting on
            // readiness so one slow extension boot does not block every other extension.
            self.runtime.begin_start(&payload_dir, &manifest, context)?
        };
        self.runtime.wait_started(handle)
    }

    pub(crate) fn stop(&self, id: &str) -> ExtensionResult<ExtensionRuntimeStatus> {
        validate_extension_id(id)?;
        self.runtime.stop(id)
    }

    /// Stops the extension's server, and any an earlier gxserver started for it and left running,
    /// before its folder is replaced or removed or it is turned off.
    fn stop_servers(&self, id: &str) -> ExtensionResult<()> {
        self.runtime.stop(id)?;
        self.runtime.records().stop_left_over(Some(id));
        Ok(())
    }

    pub(crate) fn status(&self, id: &str) -> ExtensionResult<ExtensionRuntimeStatus> {
        validate_extension_id(id)?;
        let payload_dir = self.installed_dir().join(id);
        let manifest = read_manifest(&payload_dir, Some(id)).map_err(|error| {
            if payload_dir.exists() {
                error
            } else {
                ExtensionError::not_found(format!("Extension {id:?} is not installed."))
            }
        })?;
        let state = read_store(&self.store_file)?
            .get(id)
            .cloned()
            .unwrap_or_else(|| default_store_entry(&manifest));
        Ok(self.runtime_status(id, &manifest, &state))
    }

    pub(crate) fn set_badge(
        &self,
        id: &str,
        lines: Vec<String>,
    ) -> ExtensionResult<ExtensionBadge> {
        validate_extension_id(id)?;
        if !self.installed_dir().join(id).is_dir() {
            return Err(ExtensionError::not_found(format!(
                "Extension {id:?} is not installed."
            )));
        }
        self.runtime.set_badge(id, lines)
    }

    pub(crate) fn authorize_api_token(
        &self,
        headers: &axum::http::HeaderMap,
        endpoint: &str,
    ) -> Option<String> {
        self.runtime.authorize(headers, endpoint)
    }

    pub(crate) fn stop_all(&self) {
        self.runtime.stop_all();
        self.scripts.stop_all();
    }

    /// The running script extensions (script/host.rs).
    pub(crate) fn scripts(&self) -> &super::script::ScriptHost {
        &self.scripts
    }

    fn runtime_status(
        &self,
        id: &str,
        manifest: &super::ExtensionManifest,
        state: &super::ExtensionStoreEntry,
    ) -> ExtensionRuntimeStatus {
        if state.enabled && manifest.kind == Some(super::ExtensionKind::Script) {
            self.scripts.status(id)
        } else if state.enabled {
            self.runtime.status(id, manifest)
        } else {
            ExtensionRuntimeStatus::stopped()
        }
    }

    pub(super) fn lock(&self) -> ExtensionResult<std::sync::MutexGuard<'_, ()>> {
        self.gate
            .lock()
            .map_err(|_| ExtensionError::internal("Extension registry lock was poisoned."))
    }
}
