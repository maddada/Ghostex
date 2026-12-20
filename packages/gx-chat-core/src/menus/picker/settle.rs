//! What family e2 has to do before a document can be assembled.
//!
//! [`crate::menus::picker::document`] and [`crate::menus::context::document`] are pure, the way
//! `crate::document::assemble` needs them to be, but three things are carried rather than derived:
//! the fork branch
//! family is read once and kept, the starred model list and the context preferences arrive from
//! storage, and the agent model catalog is pushed in. All of that is the mutating half of the
//! TypeScript's `publish` and of its timer queue, so it runs here, once per event.

use serde_json::Value;

use crate::effect::Effect;
use crate::event::Event;
use crate::menus::catalog::parse_agent_model_catalog;
use crate::menus::context::preferences::{context_preferences_key, parse_preferences};
use crate::menus::context::status::ContextDetailsAgent;
use crate::menus::picker::favorites::{parse_model_favorites, MODEL_FAVORITES_STORE};
use crate::menus::picker::fork_branches::ForkBranch;
use crate::menus::picker::model_picker::{
    ModelPickerProvider, ModelPickerSelection, ModelSelectionScope,
};
use crate::menus::picker::selection::{model_selection_unchanged, MODEL_OUTBOX_RETRY_MS};
use crate::state::{ChatContext, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The model outbox's retry key.
pub const MODEL_OUTBOX_TIMER: &str = "menus.picker.outbox";

/// Settles family e2's carried state for this event and returns whatever it has to ask the host
/// for.
///
/// Called from family e's own uniform hook (`crate::menus::settle`), with ids from the core's one
/// allocator.
pub fn settle(
    state: &mut ChatState,
    event: &Event,
    context: &ChatContext,
    mut next_request_id: impl FnMut() -> u64,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    // The snapshot bundled with the build seeds the lineup (as the deleted TypeScript catalog
    // store's `currentAgentModelCatalog()` did), so every pill, menu and context row already has a
    // full lineup before any push arrives. `MenusState::model_catalog` starts empty, which would
    // draw every agent as "outside the catalog".
    if state.menus.model_catalog.agents.is_empty() {
        if let Some(bundled) = bundled_agent_model_catalog() {
            *state.menus.model_catalog = bundled;
        }
    }
    // Family e1's `observe` has already rebuilt the option store this turn, so the scoped key is
    // current before the outbox is read against it.
    adopt_scoped_outbox(state);
    if let Some((session, agent, intent)) = state.pickers.early_model_pick.take() {
        let same_agent =
            session == state.identity.session_key && agent == state.session.session_agent_id;
        let supported = !state.session.pending_model_selection.is_absent();
        if same_agent && (supported || state.messages.snapshot.is_none()) {
            state.pickers.model_selection.outbox = Some(intent.clone());
            if supported {
                effects.extend(store_pick(state, intent));
            } else {
                state.pickers.early_model_pick = Some((session, agent, intent));
            }
        } else {
            // A different draft agent or a daemon without queue support must not inherit it.
            state.pickers.model_outbox_key = None;
            adopt_scoped_outbox(state);
        }
    }
    // CDXC:SessionChat 2026-09-22 WHY:
    // `PickersState::model_menu_context` and `catalogs` had NO writer, so every arm that reads
    // them (the model menu's pick and its scope line) bailed on `None` and the model menu could
    // not pick at all. The TypeScript
    // reads `chat.modelProvider` and `chat.sessionOptions` off `controller.current()`, a fresh
    // computation, so recomputing them once per event here is the same read.
    let inputs = crate::menus::picker::inputs::menu_inputs(state, context);
    state.pickers.model_menu_context = inputs.menu;
    state.pickers.catalogs = inputs.catalogs;
    state.pickers.catalogs_key = Some(inputs.catalogs_key);
    match event {
        // The boot read's own copies (`native-host.ts:647`): `adoptAgentModelCatalog(
        // result.modelCatalog)` then `adoptNativeContextPreferences(result.contextPreferences)`,
        // both before the controller starts. The catalog the host has cached is what every pill
        // and menu draws from until a push arrives, and it can be newer than the bundled one.
        Event::ComposerBootRead(read) => {
            // CDXC:SessionChat 2026-09-26 WHY:
            // The host's copy is the last push it adopted, which an update can leave older than
            // the catalog this build bundles; adopting it outright hid the bundled Opus 5.5 200K
            // twin until GitHub caught up. The later `updatedAt` wins, as for every other copy.
            if !state.menus.live_catalog_adopted {
                if let Some(parsed) = parse_agent_model_catalog(&read.model_catalog) {
                    *state.menus.model_catalog = match bundled_agent_model_catalog() {
                        Some(bundled) => bundled.newer(parsed),
                        None => parsed,
                    };
                    state.menus.model_catalog_generation =
                        state.menus.model_catalog_generation.wrapping_add(1);
                    crate::menus::lifecycle::adopt_session_lineup(state);
                }
            }
            for agent in ContextDetailsAgent::ALL {
                let value = read.context_preferences.get(agent.as_str());
                *state.pickers.context.preferences.get_mut(agent) =
                    crate::menus::context::preferences::normalize_preferences(value, agent);
            }
        }
        // To fold into family e1: `menus.model_catalog` is e1's field and this adoption belongs
        // in an e1 settle. Nothing routed `ModelCatalogChanged` anywhere, so the option catalog
        // stayed empty and every menu, pill and context row drew as "no catalog"; adopting it
        // here is what made the replay comparable at all.
        Event::ModelCatalogChanged { catalog } => {
            // The broker's `catalog` message is `adoptAgentModelCatalog(message.catalog)` too.
            if let Some(parsed) = parse_agent_model_catalog(catalog) {
                state.menus.live_catalog_adopted = true;
                *state.menus.model_catalog = parsed;
                // `adoptAgentModelCatalog` parses into a fresh object and `replaceCatalog` swaps
                // it in unconditionally, so the option store rebuilds even on an identical push.
                state.menus.model_catalog_generation =
                    state.menus.model_catalog_generation.wrapping_add(1);
                crate::menus::lifecycle::adopt_session_lineup(state);
            }
        }
        Event::ContextPreferencesChanged {
            provider,
            preferences,
        } => {
            // The host names a record by its agent's `as_str` (`basic` has no icon of its own).
            let agent = ContextDetailsAgent::ALL
                .into_iter()
                .find(|agent| agent.as_str() == provider.as_str())
                .unwrap_or_else(|| ContextDetailsAgent::from_icon(Some(provider.as_str())));
            *state.pickers.context.preferences.get_mut(agent) =
                crate::menus::context::preferences::normalize_preferences(Some(preferences), agent);
        }
        Event::StorageLoaded { key, value } => {
            if key.store == MODEL_FAVORITES_STORE {
                state.pickers.model_favorites = parse_model_favorites(value.as_deref());
                state.pickers.model_favorites_loaded = true;
            }
            for agent in ContextDetailsAgent::ALL {
                if *key == context_preferences_key(agent) {
                    *state.pickers.context.preferences.get_mut(agent) =
                        parse_preferences(value.as_deref(), agent);
                }
            }
        }
        Event::StorageWritten { key, error } => {
            // `contextSave` closes the dialog when the write landed and keeps it open with the
            // message when it did not, which is the TypeScript's try/catch/finally exactly.
            if let Some(editor) = state.pickers.context.editor.as_mut() {
                if *key == context_preferences_key(editor.agent) && editor.saving {
                    editor.saving = false;
                    match error {
                        None => {
                            let agent = editor.agent;
                            let draft = editor.draft.clone();
                            *state.pickers.context.preferences.get_mut(agent) = draft;
                            state.pickers.context.editor = None;
                        }
                        Some(message) => editor.error = Some(message.clone()),
                    }
                }
            }
        }
        Event::RpcSettled {
            request_id,
            outcome,
        } => {
            if let Some(round) = settle_outbox_answer(state, context, *request_id, outcome) {
                effects.extend(round);
            } else if let Some(toast) = settle_fork_bring_back(state, *request_id, outcome) {
                effects.push(toast);
            } else if !crate::menus::picker::refresh::settle_rpc(state, *request_id) {
                settle_fork_branches(state, *request_id, outcome);
            }
        }
        _ => {}
    }

    // `pendingModelSelection` is family a's fold; the outbox reads it on every frame.
    state
        .pickers
        .model_selection
        .adopt_pending(&state.session.pending_model_selection);
    crate::menus::picker::hold_card::remember_model_hold(state);
    settle_desired_receipt(state, context);

    // `forkBranches.ensure()` at the top of `publish`: once per chat, never again.
    if !state.pickers.fork_branches.asked {
        state.pickers.fork_branches.asked = true;
        state.pickers.fork_branches.request_id = Some(next_request_id());
        effects.push(Effect::SendRpc {
            request_id: state.pickers.fork_branches.request_id.unwrap_or_default(),
            method: ChatRpcMethod::SessionForkBranches,
            params: Box::new(Value::Object(Default::default())),
        });
    }

    // A due retry clears the wait, and the delivery below picks the intent up again.
    if state.core.timer_fired(MODEL_OUTBOX_TIMER) {
        state.pickers.model_selection.retry_at_ms = None;
    }
    effects.extend(deliver_draft_handoff_model(state, context));
    effects.extend(settle_outbox_delivery(state, context));
    effects.extend(arm_timers(state, context));
    effects
}

/// How long a model picked in a draft waits for the switch to its agent to land.
pub const DRAFT_HANDOFF_MODEL_MS: i64 = 60_000;

/// CDXC:AgentProviders 2026-11-30 WHY:
/// A model picked in a draft for OpenCode, dsh, Kiro, fx or Command Code cannot ride the draft switch (gxserver refuses OpenCode's launch model outside a coordinator, and dsh, Kiro, fx and Command Code take none; every other agent's pick rides the switch, CDXC:Drafts 2026-11-30 in `picker::actions`). It waits until the session runs the exact agent it was picked for, then goes into the durable outbox, and gxserver keeps it pending until that agent's own Native host is connected (`acp::channel::set_model`). OpenCode takes it for this session only, so the pick saves no default; dsh's and Command Code's pickers take the default scope only. This narrows the 2026-11-02 OpenCode-only version.
fn deliver_draft_handoff_model(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let Some(pending) = state.pickers.draft_handoff_model.clone() else {
        return Vec::new();
    };
    if context.now_millis() > pending.until_ms {
        state.pickers.draft_handoff_model = None;
        return Vec::new();
    }
    if state.menus.draft_agent_switch.is_some() {
        return Vec::new();
    }
    let ready = state.session.session_agent_id.as_deref() == Some(pending.agent_id.as_str())
        && state
            .pickers
            .model_menu_context
            .as_ref()
            .is_some_and(|menu| menu.provider == Some(pending.provider) && !menu.disabled);
    if !ready {
        return Vec::new();
    }
    state.pickers.draft_handoff_model = None;
    let scope = if pending.provider == ModelPickerProvider::OpenCode {
        ModelSelectionScope::Session
    } else {
        ModelSelectionScope::Default
    };
    queue_model_selection(
        state,
        pending.selection,
        Some(pending.provider),
        scope,
        context.random_id(0),
    )
}

/// The one read of the branch family. An empty answer, an error, or a daemon that predates the
/// route all leave the strip unrendered rather than showing an empty menu.
fn settle_fork_branches(state: &mut ChatState, request_id: u64, outcome: &RpcOutcome) {
    if state.pickers.fork_branches.request_id != Some(request_id) {
        return;
    }
    state.pickers.fork_branches.request_id = None;
    let RpcOutcome::Ok { result } = outcome else {
        return;
    };
    state.pickers.fork_branches.forked_from =
        crate::transcript::forked_from::parse_forked_from(result);
    state.pickers.fork_branches.worktree_ready =
        crate::transcript::worktree_ready::parse_worktree_ready(result);
    if state.pickers.fork_branches.worktree_ready.is_some() {
        state.core.request_publish();
    }
    let branches: Vec<ForkBranch> = result
        .get("branches")
        .and_then(|branches| serde_json::from_value(branches.clone()).ok())
        .unwrap_or_default();
    if branches.is_empty() {
        return;
    }
    state.pickers.fork_branches.branches = branches;
    // `this.republish()`: unconditional, even for a family of one that draws no strip.
    state.core.request_publish();
}

/// Settles `/api/bringBackFork` triggered from the Branches menu (Q5394): reports success or
/// failure with a toast matching side chat Bring back.
fn settle_fork_bring_back(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Effect> {
    if state.pickers.fork_branches.bring_back_request_id != Some(request_id) {
        return None;
    }
    state.pickers.fork_branches.bring_back_request_id = None;
    Some(match outcome {
        RpcOutcome::Ok { .. } => Effect::Toast {
            level: "info".to_string(),
            message: "Brought back. Its new messages are in the chat it came from now.".to_string(),
        },
        RpcOutcome::Err { message, .. } => Effect::Toast {
            level: "error".to_string(),
            message: crate::session::error_card::failure_toast_message("Not brought back", message),
        },
    })
}

/// Puts a model and effort choice into the durable outbox, unless it would change nothing: the
/// model menu's pick when it carries a reasoning level. While a change has failed, every
/// pick goes in ([`crate::menus::picker::hold_card::model_change_failed`]).
pub(crate) fn queue_model_selection(
    state: &mut ChatState,
    selection: ModelPickerSelection,
    provider: Option<ModelPickerProvider>,
    scope: ModelSelectionScope,
    id: String,
) -> Vec<Effect> {
    let current_model = state
        .pickers
        .model_menu_context
        .as_ref()
        .and_then(|menu| menu.model_value.clone());
    let current_effort = state
        .pickers
        .model_menu_context
        .as_ref()
        .and_then(|menu| menu.effort_value.clone());
    // A model the catalog lists without reasoning levels matches whatever effort the agent shows.
    let effortless = provider
        .and_then(|provider| state.menus.model_catalog.agents.get(provider.as_str()))
        .and_then(|agent| {
            agent
                .models
                .iter()
                .find(|model| model.value == selection.model)
        })
        .is_some_and(|model| model.efforts.is_empty());
    if !crate::menus::picker::hold_card::model_change_failed(state)
        && model_selection_unchanged(
            &selection,
            state.pickers.desired_selection(),
            current_model.as_deref(),
            current_effort.as_deref(),
            provider,
            effortless,
            Some(scope),
        )
    {
        return Vec::new();
    }
    // `modelSelection.select(selection, undefined, scope)`: the picker's choice goes into the
    // durable outbox, the same lane a queued option pick uses. The intent's id is the host's, so
    // the core takes it from the turn's own draw rather than inventing one.
    //
    // CDXC:SessionChat 2026-09-22 WHY:
    // This was an `Effect::HostAction { action: "selectModel" }` no host performed, so a pick made
    // in the model picker reached neither the outbox nor gxserver. Found by the desktop host agent
    // on 2026-09-22.
    let intent = state
        .pickers
        .model_selection
        .persist(selection, None, Some(scope), id);
    store_pick(state, intent)
}

// Before the first read the draft may still latch from <session> to <session>#<agent>.
// A durable write under the temporary key would survive acknowledgement under the final one.
pub(crate) fn store_pick(
    state: &mut ChatState,
    intent: super::ModelSelectionIntent,
) -> Vec<Effect> {
    if state.session.pending_model_selection.is_absent() && state.messages.snapshot.is_none() {
        state.pickers.early_model_pick = Some((
            state.identity.session_key.clone(),
            state.session.session_agent_id.clone(),
            intent,
        ));
        return Vec::new();
    }
    remember_outbox(state, Some(&intent));
    vec![Effect::WriteStorage {
        key: crate::menus::picker::selection::scoped_model_outbox_key(state),
        value: Some(crate::menus::picker::selection::serialize_model_selection_intent(&intent)),
        durable: true,
    }]
}

/// `computeModelSelectionOutbox`'s delivery `useEffect`.
///
/// While an intent sits in the outbox and the daemon can queue a model at all, it is delivered
/// with `selectSessionChatModel { defer: true }`. A refusal waits [`MODEL_OUTBOX_RETRY_MS`] and is
/// tried again; an acceptance deletes the record, which is `persistence.acknowledge`.
fn settle_outbox_delivery(state: &mut ChatState, _context: &ChatContext) -> Vec<Effect> {
    let selection = &state.pickers.model_selection;
    if selection.delivering || selection.retry_at_ms.is_some() {
        return Vec::new();
    }
    let Some(intent) = selection.outbox.clone() else {
        return Vec::new();
    };
    // `canQueue`: the daemon carries `pendingModelSelection`.
    if state.session.pending_model_selection.is_absent() {
        return Vec::new();
    }
    // `select({ ...params, defer: true })`: the WHOLE intent, `options` nested and `id` included.
    // gxserver reads `params.options` (`session_chat_model_selection::read_options`); spreading
    // `mode` and `fastMode` to the top level made an options-only pick (Mode, Fast) read as a pick
    // with no model and no options, which gxserver refuses as `invalidParams`, so the pick was
    // retried every five seconds and never reached the agent.
    let mut params = match serde_json::to_value(&intent) {
        Ok(Value::Object(params)) => params,
        _ => serde_json::Map::new(),
    };
    params.insert("defer".to_string(), Value::Bool(true));
    let request_id = state.core.allocate_request_id();
    state.pickers.model_selection.delivering = true;
    state.pickers.model_selection_request = Some((request_id, intent.id.clone()));
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SelectSessionChatModel,
        params: Box::new(Value::Object(params)),
    }]
}

/// The delivery answered: accepted deletes the record, refused waits and tries again.
fn settle_outbox_answer(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    let (pending_id, intent_id) = state.pickers.model_selection_request.clone()?;
    if pending_id != request_id {
        return None;
    }
    state.pickers.model_selection_request = None;
    let intent = state.pickers.model_selection.outbox.clone();
    let requested_options = intent
        .as_ref()
        .map(|intent| intent.options.clone())
        .unwrap_or_default();
    let requested_scope = intent.as_ref().and_then(|intent| intent.scope);
    let accepted = match outcome {
        RpcOutcome::Ok { result } => {
            crate::menus::picker::selection::accept_queued_model_selection(
                result,
                &requested_options,
                requested_scope,
            )
        }
        RpcOutcome::Err { message, .. } => Err(message.clone()),
    };
    match accepted {
        Ok(_) => {
            if state.pickers.model_selection.acknowledge(&intent_id) {
                remember_outbox(state, None);
                return Some(vec![Effect::WriteStorage {
                    key: crate::menus::picker::selection::scoped_model_outbox_key(state),
                    value: None,
                    durable: true,
                }]);
            }
            Some(Vec::new())
        }
        Err(_) => {
            state.pickers.model_selection.defer(context.now_ms);
            Some(Vec::new())
        }
    }
}

/// `computeModelSelectionOutbox`'s second `useEffect`: the pills show where the session is HEADING.
///
/// While a selection is on its way (in the outbox, or pending on the server) the option controls
/// read it rather than the agent's last confirmed values, so a pick does not snap back for the
/// round trip. The receipt completes when the selection is acknowledged, replaced by another, or
/// cleared.
fn settle_desired_receipt(state: &mut ChatState, context: &ChatContext) {
    let desired = state.pickers.model_selection.desired().cloned();
    let current = state
        .pickers
        .model_selection
        .dispatch_receipt
        .as_ref()
        .map(|(id, _)| id.clone());
    match desired {
        Some(desired) if current.as_deref() != Some(desired.id.as_str()) => {
            if let Some((_, receipt)) = state.pickers.model_selection.dispatch_receipt.take() {
                state.menus.options.complete(receipt, context.now_millis());
            }
            let mut values: Vec<(String, String)> = Vec::new();
            if !desired.model.is_empty() {
                let model_id = crate::menus::option_catalog::session_option_catalog(
                    &state.menus.model_catalog,
                    state.session.agent.as_deref(),
                )
                .map(|catalog| catalog.model.id.clone())
                .unwrap_or_else(|| "model".to_string());
                values.push((model_id, desired.model.clone()));
            }
            if !desired.effort.is_empty() {
                values.push(("effort".to_string(), desired.effort.clone()));
            }
            // A Native Codex chat's Plan mode row sends `mode` like a terminal's, but keeps its
            // value under its own id (`NATIVE_PLAN_MODE_ID`), apart from the approval level.
            let native_codex = state.session.non_cli_mode
                && crate::menus::option_catalog::session_option_catalog(
                    &state.menus.model_catalog,
                    state.session.agent.as_deref(),
                )
                .is_some_and(|catalog| catalog.model_icon == "codex");
            for (key, value) in &desired.options {
                if let Some(value) = value.as_str() {
                    let key =
                        if native_codex && key == "mode" && matches!(value, "plan" | "default") {
                            crate::menus::option_menu::NATIVE_PLAN_MODE_ID.to_string()
                        } else {
                            key.clone()
                        };
                    values.push((key, value.to_string()));
                }
            }
            let receipt = state
                .menus
                .options
                .begin_dispatch(values, context.now_millis());
            state.pickers.model_selection.dispatch_receipt = Some((desired.id, receipt));
        }
        None => {
            if let Some((_, receipt)) = state.pickers.model_selection.dispatch_receipt.take() {
                // CDXC:SessionChat 2026-09-25 WHY:
                // A selection gxserver marks `failed` (a model the CLI does not list for this
                // account) never reached the agent, and the terminal's status line does not
                // change, so completing the receipt left the pill on the refused model for good.
                // Rolling back returns it to what the agent last showed; the menu carries the
                // reason as its "Not applied" row.
                if state.pickers.model_selection.selection_error.is_some() {
                    state.menus.options.rollback(receipt);
                } else {
                    state.menus.options.complete(receipt, context.now_millis());
                }
            }
        }
        _ => {}
    }
}

/// Arms the outbox retry timer.
fn arm_timers(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    match state.pickers.model_selection.retry_at_ms {
        Some(deadline) => state.core.timers.arm(
            MODEL_OUTBOX_TIMER,
            context.now_ms,
            deadline - context.now_ms,
        ),
        None => {
            state.core.timers.cancel(MODEL_OUTBOX_TIMER);
        }
    }
    Vec::new()
}

/// The selection an outbox retry would deliver again, after [`MODEL_OUTBOX_RETRY_MS`].
pub fn outbox_retry_selection(state: &ChatState) -> Option<ModelPickerSelection> {
    let _ = MODEL_OUTBOX_RETRY_MS;
    state
        .pickers
        .model_selection
        .outbox
        .as_ref()
        .map(|intent| intent.selection())
}

/// The `agent-model-catalog.json` snapshot bundled with the build.
///
/// SEAM.md section 4: the JSON tables are already platform neutral and must not be ported; the
/// crate includes the same file gxserver bundles.
fn bundled_agent_model_catalog() -> Option<crate::menus::catalog::AgentModelCatalog> {
    crate::menus::catalog::bundled_agent_model_catalog()
}

/// The half of the composer boot read that is family e2's: the context preferences for both
/// agents, and the model-selection outbox records for this session's keys.
pub fn adopt_boot_read(state: &mut ChatState, read: &crate::event::ComposerBootRead) {
    for agent in ContextDetailsAgent::ALL {
        let stored = read.context_preferences.get(agent.as_str());
        if stored.is_some() {
            *state.pickers.context.preferences.get_mut(agent) =
                crate::menus::context::preferences::normalize_preferences(stored, agent);
        }
    }
    // `seed.modelOutboxes` is kept whole, because the key the outbox is read under is the SCOPED
    // option key and a draft session's latches to `<sessionKey>#<agentId>` a frame or two later.
    // `adopt_scoped_outbox` re-reads it whenever that key moves, which is
    // `useEffect(..., [key, persistence])` in `computeModelSelectionOutbox`.
    state.pickers.model_outboxes = read.model_outboxes.clone();
    state.pickers.model_outbox_key = None;
}

/// `seed.modelOutboxes[key] = value`: the in-memory map the scoped read is answered from, kept in
/// step with every durable write so a key that moves away and back reads what was stored.
fn remember_outbox(
    state: &mut ChatState,
    intent: Option<&crate::menus::picker::selection::ModelSelectionIntent>,
) {
    let key = crate::menus::picker::selection::scoped_outbox_key(state);
    let value = match intent {
        Some(intent) => serde_json::to_value(intent).unwrap_or(serde_json::Value::Null),
        None => serde_json::Value::Null,
    };
    match state.pickers.model_outboxes.as_object_mut() {
        Some(object) => {
            object.insert(key, value);
        }
        None => {
            let mut object = serde_json::Map::new();
            object.insert(key, value);
            state.pickers.model_outboxes = serde_json::Value::Object(object);
        }
    }
}

/// `useEffect(() => { latest.current = persistence.read(key); setOutbox(...); receipt.current =
/// null; }, [key, persistence])`.
///
/// CDXC:SessionChat 2026-09-22 WHY:
/// The outbox record is keyed by the SCOPED option key (`<sessionKey>#<draftAgentId>` while a
/// draft session still offers an agent switcher), not by the session key: `native-options.ts`
/// passes `sessionOptions.sessionKey` into `computeModelSelectionOutbox`, and that is
/// `session-options.ts`'s latching `storageKey`. Reading and writing the plain key made a draft
/// session's queued model land in a record neither brain reads back. Found by the desktop host
/// agent on 2026-09-22.
pub fn adopt_scoped_outbox(state: &mut ChatState) {
    if !state.menus.options_seeded {
        return;
    }
    let key = crate::menus::picker::selection::scoped_outbox_key(state);
    if state.pickers.model_outbox_key.as_deref() == Some(key.as_str()) {
        return;
    }
    state.pickers.model_outbox_key = Some(key.clone());
    state.pickers.model_selection.outbox = state
        .pickers
        .model_outboxes
        .get(&key)
        .and_then(|record| record.get("selection").or(Some(record)))
        .filter(|record| record.is_object())
        .and_then(|record| serde_json::from_value(record.clone()).ok());
    // `receipt.current = null`: the pills stop showing the previous key's intent as dispatched.
    state.pickers.model_selection.dispatch_receipt = None;
}
