//! The running script extensions: their engines, the slots each rendered per session, the page
//! tokens of those slots, the folders `ghostex extensions dev` runs in place, and the
//! `chatExtensions` map clients draw.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use ghostex_gx_protocol::chat_extension::{
    ChatExtensionAction, ChatExtensionEntry, ChatExtensionSlot, ChatExtensions,
};
use serde_json::Value;

use super::{
    engine::{self, Command, EngineHandle, EngineSpec, Outgoing, RenderOutcome, SlotRender},
    logs::LogRing,
    manifest::{DEFAULT_SLOT_HEIGHT, SLOT_HEIGHT_RANGE},
};
use crate::extensions::{
    new_extension_token, read_manifest, read_store, tokens_equal, ExtensionKind, ExtensionManifest,
    ExtensionPermission, ExtensionRegistry, ExtensionRuntimeState, ExtensionRuntimeStatus,
};

/// How long a render waits for its engine (busy with another call's code).
const RENDER_WAIT: Duration = Duration::from_secs(2);

pub(crate) const SLOT_ROUTE: &str = "/api/ext/v1/chat/slot";

#[derive(Clone)]
pub(crate) struct ScriptHost {
    inner: Arc<Mutex<HostInner>>,
    pub(crate) logs: LogRing,
    outgoing_tx: tokio::sync::mpsc::UnboundedSender<Outgoing>,
    outgoing_rx: Arc<Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<Outgoing>>>>,
    /// Woken whenever `chatExtensions` changed; the service publishes it.
    pub(crate) changed: Arc<tokio::sync::Notify>,
    generation: Arc<AtomicU64>,
    revision: Arc<AtomicU64>,
}

#[derive(Default)]
struct HostInner {
    running: HashMap<String, Running>,
    /// `ghostex extensions dev` folders by extension id.
    dev: HashMap<String, PathBuf>,
    /// Why an extension's engine is not running, for its runtime status.
    errors: HashMap<String, String>,
}

struct Running {
    manifest: ExtensionManifest,
    folder: PathBuf,
    dev: bool,
    engine: EngineHandle,
    /// The slot pages' token (`?token=` of their path); scoped to this extension's slot page.
    token: String,
    /// By session ref, by slot id.
    slots: BTreeMap<String, BTreeMap<String, SlotState>>,
    /// What each session's slots were last rendered for (title, agent, project), to re-render on a
    /// change.
    inputs: HashMap<String, String>,
}

#[derive(Clone)]
pub(crate) struct SlotState {
    pub(crate) height: u32,
    pub(crate) revision: u64,
    pub(crate) html: String,
}

/// Who an action or slot message goes to.
pub(crate) struct Target {
    pub(crate) manifest: ExtensionManifest,
    pub(crate) engine: EngineHandle,
    pub(crate) grants: Vec<ExtensionPermission>,
}

impl ScriptHost {
    pub(crate) fn new() -> Self {
        let (outgoing_tx, outgoing_rx) = tokio::sync::mpsc::unbounded_channel();
        let seed = chrono::Utc::now().timestamp_millis().max(1) as u64;
        Self {
            inner: Arc::default(),
            logs: LogRing::default(),
            outgoing_tx,
            outgoing_rx: Arc::new(Mutex::new(Some(outgoing_rx))),
            changed: Arc::default(),
            generation: Arc::new(AtomicU64::new(1)),
            revision: Arc::new(AtomicU64::new(seed)),
        }
    }

    pub(crate) fn take_outgoing(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<Outgoing>> {
        self.outgoing_rx.lock().ok()?.take()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HostInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn any_running(&self) -> bool {
        !self.lock().running.is_empty()
    }

    pub(crate) fn running_ids(&self) -> Vec<String> {
        self.lock().running.keys().cloned().collect()
    }

    pub(crate) fn has_slots(&self, id: &str) -> bool {
        self.lock().running.get(id).is_some_and(|running| {
            running
                .manifest
                .contributes
                .as_ref()
                .is_some_and(|contributes| !contributes.slots.is_empty())
        })
    }

    pub(crate) fn is_dev(&self, id: &str) -> bool {
        self.lock().dev.contains_key(id)
    }

    pub(crate) fn dev_folder(&self, id: &str) -> Option<PathBuf> {
        self.lock().dev.get(id).cloned()
    }

    /// The permissions this extension has now: a dev folder has all it declares (the owner runs
    /// their own code); an installed one has what the user granted.
    pub(crate) fn grants(
        &self,
        registry: &ExtensionRegistry,
        id: &str,
    ) -> Vec<ExtensionPermission> {
        let inner = self.lock();
        match inner.running.get(id) {
            Some(running) if running.dev => running.manifest.permissions.clone(),
            Some(_) => read_store(&registry.store_file)
                .ok()
                .and_then(|store| store.get(id).map(|entry| entry.granted_permissions.clone()))
                .unwrap_or_default(),
            None => Vec::new(),
        }
    }

    pub(crate) fn target(&self, registry: &ExtensionRegistry, id: &str) -> Option<Target> {
        let (manifest, engine) = {
            let inner = self.lock();
            let running = inner.running.get(id)?;
            (running.manifest.clone(), running.engine.clone())
        };
        Some(Target {
            grants: self.grants(registry, id),
            manifest,
            engine,
        })
    }

    /// The engine of `id` while it is still `generation` (a dev reload makes a new one).
    pub(crate) fn engine_of(&self, id: &str, generation: u64) -> Option<EngineHandle> {
        self.lock()
            .running
            .get(id)
            .filter(|running| running.engine.generation == generation)
            .map(|running| running.engine.clone())
    }

    /// Starts every enabled installed script extension and every dev folder that isn't running,
    /// and stops the ones that should not run. Returns the ids it started.
    pub(crate) fn sync(&self, registry: &ExtensionRegistry) -> Vec<String> {
        let mut wanted: HashMap<String, (ExtensionManifest, PathBuf, bool)> = HashMap::new();
        if let Ok(installed) = registry.scan_installed() {
            for extension in installed {
                if extension.manifest.kind == Some(ExtensionKind::Script) && extension.state.enabled
                {
                    let folder = registry.installed_dir().join(&extension.id);
                    wanted.insert(extension.id.clone(), (extension.manifest, folder, false));
                }
            }
        }
        let dev: Vec<(String, PathBuf)> = self
            .lock()
            .dev
            .iter()
            .map(|(id, folder)| (id.clone(), folder.clone()))
            .collect();
        for (id, folder) in dev {
            match read_manifest(&folder, Some(&id)) {
                Ok(manifest) => {
                    wanted.insert(id, (manifest, folder, true));
                }
                Err(error) => self.logs.push(&id, "error", &error.message),
            }
        }
        let stale: Vec<String> = {
            let inner = self.lock();
            inner
                .running
                .iter()
                .filter(|(id, running)| {
                    wanted.get(*id).is_none_or(|(_, folder, dev)| {
                        *folder != running.folder || *dev != running.dev
                    })
                })
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in stale {
            self.stop(&id);
        }
        let mut started = Vec::new();
        for (id, (manifest, folder, dev)) in wanted {
            if self.lock().running.contains_key(&id) {
                continue;
            }
            if self.start(registry, &id, manifest, folder, dev).is_ok() {
                started.push(id);
            }
        }
        started
    }

    /// Starts (or, for a running one, replaces) the engine of `id`. On an error the running engine
    /// stays: a dev reload that fails keeps the last good version.
    pub(crate) fn start(
        &self,
        registry: &ExtensionRegistry,
        id: &str,
        manifest: ExtensionManifest,
        folder: PathBuf,
        dev: bool,
    ) -> Result<(), String> {
        let root = std::fs::canonicalize(&folder)
            .map_err(|error| format!("Could not open {}: {error}", folder.display()))?;
        let contributes = manifest.contributes.clone().unwrap_or_default();
        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        let storage = if dev {
            engine::Storage::Memory(Arc::default())
        } else {
            engine::Storage::Store(registry.clone())
        };
        let spec = EngineSpec {
            id: id.to_string(),
            root,
            main: manifest.main.clone().unwrap_or_default(),
            actions: contributes
                .actions
                .iter()
                .map(|action| action.id.clone())
                .collect(),
            slots: contributes
                .slots
                .iter()
                .map(|slot| slot.id.clone())
                .collect(),
            logs: self.logs.clone(),
            outgoing: self.outgoing_tx.clone(),
            storage,
            generation,
        };
        match engine::spawn(spec) {
            Ok(engine) => {
                self.logs.push(
                    id,
                    "info",
                    &format!(
                        "Started {} {}{}.",
                        manifest.title,
                        manifest.version,
                        if dev { " (Dev)" } else { "" }
                    ),
                );
                let mut inner = self.lock();
                inner.errors.remove(id);
                let token = inner
                    .running
                    .get(id)
                    .map(|running| running.token.clone())
                    .unwrap_or_else(new_extension_token);
                if let Some(old) = inner.running.insert(
                    id.to_string(),
                    Running {
                        manifest,
                        folder,
                        dev,
                        engine,
                        token,
                        slots: BTreeMap::new(),
                        inputs: HashMap::new(),
                    },
                ) {
                    old.engine.stop();
                }
                drop(inner);
                self.changed.notify_one();
                Ok(())
            }
            Err(error) => {
                self.logs
                    .push(id, "error", &format!("Could not start: {error}"));
                self.lock().errors.insert(id.to_string(), error.clone());
                Err(error)
            }
        }
    }

    pub(crate) fn stop(&self, id: &str) {
        let removed = self.lock().running.remove(id);
        if let Some(running) = removed {
            running.engine.stop();
            self.logs.push(id, "info", "Stopped.");
            self.changed.notify_one();
        }
    }

    pub(crate) fn stop_all(&self) {
        let running: Vec<Running> = self
            .lock()
            .running
            .drain()
            .map(|(_, running)| running)
            .collect();
        for running in running {
            running.engine.stop();
        }
    }

    /// Notes why an engine stopped on its own, and takes it out.
    pub(crate) fn note_failed(&self, id: &str, reason: &str) {
        self.stop(id);
        self.lock()
            .errors
            .insert(id.to_string(), reason.to_string());
    }

    pub(crate) fn register_dev(&self, id: &str, folder: PathBuf) {
        self.lock().dev.insert(id.to_string(), folder);
    }

    pub(crate) fn unregister_dev(&self, id: &str) -> bool {
        let removed = self.lock().dev.remove(id).is_some();
        if removed {
            self.stop(id);
        }
        removed
    }

    pub(crate) fn status(&self, id: &str) -> ExtensionRuntimeStatus {
        let inner = self.lock();
        if inner.running.contains_key(id) {
            return ExtensionRuntimeStatus {
                state: ExtensionRuntimeState::Ready,
                url: None,
                pid: None,
                error: None,
            };
        }
        match inner.errors.get(id) {
            Some(error) => ExtensionRuntimeStatus {
                state: ExtensionRuntimeState::Failed,
                url: None,
                pid: None,
                error: Some(error.clone()),
            },
            None => ExtensionRuntimeStatus::stopped(),
        }
    }

    /// Renders every slot of `id` for one session. `input` is what the session looked like (its
    /// title and agent); `None` renders whatever it was. Returns whether `chatExtensions` changed.
    pub(crate) fn render_session(&self, id: &str, session: &str, input: Option<String>) -> bool {
        let (engine, slot_ids) = {
            let mut inner = self.lock();
            let Some(running) = inner.running.get_mut(id) else {
                return false;
            };
            let slot_ids: Vec<String> = running
                .manifest
                .contributes
                .as_ref()
                .map(|contributes| {
                    contributes
                        .slots
                        .iter()
                        .map(|slot| slot.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            if slot_ids.is_empty() {
                return false;
            }
            if let Some(input) = input {
                running.inputs.insert(session.to_string(), input);
            }
            (running.engine.clone(), slot_ids)
        };
        let mut changed = false;
        for slot in slot_ids {
            let (reply_tx, reply_rx) = std::sync::mpsc::channel();
            if !engine.send(Command::Render {
                slot: slot.clone(),
                session: session.to_string(),
                reply: reply_tx,
            }) {
                break;
            }
            let Ok(outcome) = reply_rx.recv_timeout(RENDER_WAIT) else {
                continue;
            };
            changed |= self.apply_render(id, engine.generation, &slot, session, outcome);
        }
        changed
    }

    /// Whether this session's slots were rendered for a different look (or never).
    pub(crate) fn needs_render(&self, id: &str, session: &str, input: &str) -> bool {
        self.lock()
            .running
            .get(id)
            .is_some_and(|running| running.inputs.get(session).map(String::as_str) != Some(input))
    }

    /// Stores what a render answered; returns whether `chatExtensions` changed.
    pub(crate) fn apply_render(
        &self,
        id: &str,
        generation: u64,
        slot: &str,
        session: &str,
        outcome: RenderOutcome,
    ) -> bool {
        let mut inner = self.lock();
        let Some(running) = inner
            .running
            .get_mut(id)
            .filter(|running| running.engine.generation == generation)
        else {
            return false;
        };
        let declared_height = running
            .manifest
            .contributes
            .as_ref()
            .and_then(|contributes| contributes.slots.iter().find(|entry| entry.id == slot))
            .map(|entry| entry.height.unwrap_or(DEFAULT_SLOT_HEIGHT));
        let Some(declared_height) = declared_height else {
            return false;
        };
        let render = match outcome {
            RenderOutcome::Pending => return false,
            // A failed render keeps what the slot showed before.
            RenderOutcome::Failed(_) => return false,
            RenderOutcome::Ready(render) => render,
        };
        let sessions = &mut running.slots;
        match render {
            None => {
                let removed = sessions
                    .get_mut(session)
                    .is_some_and(|slots| slots.remove(slot).is_some());
                if sessions.get(session).is_some_and(BTreeMap::is_empty) {
                    sessions.remove(session);
                }
                removed
            }
            Some(SlotRender { html, height }) => {
                let height = height
                    .unwrap_or(declared_height)
                    .clamp(*SLOT_HEIGHT_RANGE.start(), *SLOT_HEIGHT_RANGE.end());
                let slots = sessions.entry(session.to_string()).or_default();
                if slots
                    .get(slot)
                    .is_some_and(|state| state.html == html && state.height == height)
                {
                    return false;
                }
                slots.insert(
                    slot.to_string(),
                    SlotState {
                        height,
                        revision: self.revision.fetch_add(1, Ordering::Relaxed),
                        html,
                    },
                );
                true
            }
        }
    }

    /// Drops a session's slots everywhere (the session is gone).
    pub(crate) fn forget_session(&self, session: &str) -> bool {
        let mut changed = false;
        for running in self.lock().running.values_mut() {
            changed |= running.slots.remove(session).is_some();
            running.inputs.remove(session);
        }
        changed
    }

    /// A dev folder's icon (`/ext/<id>/<icon>` serves installed payloads only otherwise).
    pub(crate) fn dev_icon_path(&self, id: &str, relative: &std::path::Path) -> Option<PathBuf> {
        let inner = self.lock();
        let running = inner.running.get(id).filter(|running| running.dev)?;
        if std::path::Path::new(&running.manifest.icon) != relative {
            return None;
        }
        let root = std::fs::canonicalize(&running.folder).ok()?;
        std::fs::canonicalize(root.join(relative))
            .ok()
            .filter(|path| path.starts_with(&root) && path.is_file())
    }

    /// The slot page token of a running extension (for the owner's own RPC door).
    pub(crate) fn slot_token(&self, id: &str) -> Option<String> {
        self.lock()
            .running
            .get(id)
            .map(|running| running.token.clone())
    }

    /// A slot page's HTML, when `token` is that extension's slot token.
    pub(crate) fn slot_page(
        &self,
        id: &str,
        session: &str,
        slot: &str,
        token: &str,
    ) -> Result<SlotState, &'static str> {
        let inner = self.lock();
        let running = inner.running.get(id).ok_or("notFound")?;
        if !tokens_equal(token, &running.token) {
            return Err("unauthorized");
        }
        running
            .slots
            .get(session)
            .and_then(|slots| slots.get(slot))
            .cloned()
            .ok_or("notFound")
    }

    /// The `chatExtensions` snapshot field.
    pub(crate) fn chat_extensions(&self) -> ChatExtensions {
        let inner = self.lock();
        let mut map = ChatExtensions::default();
        for (id, running) in &inner.running {
            let manifest = &running.manifest;
            let contributes = manifest.contributes.clone().unwrap_or_default();
            let titles: HashMap<&str, &str> = contributes
                .slots
                .iter()
                .map(|slot| (slot.id.as_str(), slot.title.as_str()))
                .collect();
            let encode = |value: &str| {
                url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
            };
            let slots = running
                .slots
                .iter()
                .map(|(session, slots)| {
                    (
                        session.clone(),
                        slots
                            .iter()
                            .map(|(slot, state)| ChatExtensionSlot {
                                id: slot.clone(),
                                title: titles.get(slot.as_str()).unwrap_or(&slot.as_str()).to_string(),
                                height: state.height,
                                revision: state.revision,
                                path: format!(
                                    "{SLOT_ROUTE}?extension={}&session={}&slot={}&revision={}&token={}",
                                    encode(id),
                                    encode(session),
                                    encode(slot),
                                    state.revision,
                                    running.token
                                ),
                            })
                            .collect(),
                    )
                })
                .collect();
            let title = if running.dev {
                format!("{} (Dev)", manifest.title)
            } else {
                manifest.title.clone()
            };
            map.0.insert(
                id.clone(),
                ChatExtensionEntry {
                    title,
                    icon: Some(format!("/ext/{id}/{}", manifest.icon)),
                    actions: contributes
                        .actions
                        .iter()
                        .map(|action| ChatExtensionAction {
                            id: action.id.clone(),
                            title: action.title.clone(),
                            icon: action.icon.clone(),
                            key: action.key.clone(),
                            needs_draft: action.needs_draft,
                        })
                        .collect(),
                    slots,
                },
            );
        }
        map
    }

    pub(crate) fn chat_extensions_value(&self) -> Value {
        serde_json::to_value(self.chat_extensions()).unwrap_or(Value::Null)
    }
}
