//! Everything both renderers draw for the model picker, from one context and one view state.
//!
//! Port of `packages/shared/session-chat-controller/model-menu.ts`. `ModelMenuContext` is family
//! e1's `computeNativeChatOptions` output; what it can be built from here is
//! [`ModelMenuContext`], which carries the same fields.

use std::borrow::Cow;

use ghostex_gx_protocol::agent_presets::NEON_HUB_AGENT_ID;
use ghostex_gx_protocol::{coordinator_effort_may_degrade, COORDINATOR_DEGRADED_TEXT};
use serde_json::{json, Value};

use crate::menus::catalog::AgentModelCatalog;
use crate::menus::effort_guide::{effort_guide, effort_intro};
use crate::menus::option_catalog::{session_option_catalog, SessionOptionCatalog};
use crate::menus::orchestrator_effort::{default_orchestrator_effort, orchestrator_may_use};
use crate::menus::picker::agent_tabs::{self, ModelMenuAgentTab, OpenTab};
use crate::menus::picker::model_menu::{
    model_menu_empty_text, model_menu_entries, model_menu_entry_for, model_menu_legacy_count,
    model_menu_pick_value, model_menu_rows_with_side_list, model_menu_search_enabled,
    ModelMenuCatalogs, ModelMenuCurrent, ModelMenuEffort, ModelMenuEntries, ModelMenuRow,
    ModelMenuTabId, ModelMenuView, MODEL_MENU_FAVORITES_TAB, MODEL_MENU_SEARCH_PLACEHOLDER,
};
use crate::menus::picker::model_picker::{
    model_picker_scope_reason, model_picker_supports_session_scope, ModelPickerProvider,
    MODEL_PICKER_DEFAULT_SCOPE_ONLY_REASON,
};
use crate::menus::picker::traits::{
    model_menu_pill_labels, model_menu_traits, taking_over_pill_labels, OptionRows,
    ResolvedOptionDescriptor,
};

/// The model menu's inputs, published as `modelMenuContext` and consumed by every pick.
///
/// Built by family e1's `computeNativeChatOptions`; only its fields are read here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelMenuContext {
    pub provider: Option<ModelPickerProvider>,
    /// The catalog's model descriptor id, which is what a pick dispatches against.
    pub model_id: Option<String>,
    /// The pill's own label when no entry matches.
    pub model_label: Option<String>,
    /// The visible option descriptors, Shift+Tab mode cycler already removed, resolved against
    /// the session's option state.
    pub descriptors: Vec<ResolvedOptionDescriptor>,
    /// `state[modelId]?.value`: the model this session is running.
    pub model_value: Option<String>,
    /// `state.effort?.value`, which a hand-off to another agent starts from.
    pub effort_value: Option<String>,
    /// The reason the last selection was abandoned.
    pub selection_error: Option<String>,
    /// Picks are refused while an option command is being typed into a working agent.
    pub disabled: bool,
    /// `sessionOptions.sessionKey`: the picker checks it again when it finishes, because the
    /// session can change under an open picker.
    pub session_key: Option<String>,
    /// A draft has no conversation yet.
    pub draft: bool,
    /// A coordinator's chat, whose picker notes a pick that may give a degraded experience.
    pub coordinator: bool,
    /// The Picking a model setting (`chatModelPickScope` set to `session`): a plain pick applies
    /// to this chat only (`pick_is_secondary` in model_picker.rs).
    pub picks_session_only: bool,
    /// A started chat that can't change its agent (`menus/chat_switch.rs`): only the models of its
    /// own agent are listed.
    pub keeps_agent: bool,
    /// Another agent's model opens the Handoff sheet (`menus/chat_switch.rs` `hands_off`).
    pub hands_off: bool,
    /// The agents the chat can start or go on with, one tab each (`picker::agent_tabs`); empty in
    /// a chat that keeps its agent.
    pub agent_tabs: Vec<ModelMenuAgentTab>,
    /// The agent the chat runs now.
    pub draft_agent_id: Option<String>,
    /// The agent a running switch gives the chat to: the pill names its pick until it has it.
    pub taking_over: Option<TakingOver>,
    /// The family tabs' order: Settings > Agents order, then the rest.
    pub provider_order: Vec<ModelPickerProvider>,
    /// [`agent_tabs::OpenCodeAgents::only_neon_hub`].
    pub only_neon_hub_runs_opencode: bool,
    /// The value `modelMenuContext` itself is published as.
    ///
    /// Its `descriptors` and `state` are family e1's own shapes, which e2 does not model, so e1
    /// hands the whole object over verbatim and e2 only reads the fields above out of it.
    pub raw: Value,
}

/// What the picked agent starts on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TakingOver {
    pub provider: Option<ModelPickerProvider>,
    pub name: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl ModelMenuContext {
    /// The `modelMenuContext` document key.
    pub fn to_json(&self) -> Value {
        self.raw.clone()
    }

    /// The models this chat's picker lists, by family.
    pub fn entries(
        &self,
        catalogs: &crate::menus::picker::model_menu::ModelMenuCatalogs,
    ) -> ModelMenuEntries {
        let mut entries = model_menu_entries(catalogs);
        if self.keeps_agent {
            let own = self.provider.map(|provider| provider.as_str());
            entries.retain(|provider, _| Some(provider.as_str()) == own);
        }
        entries
    }

    /// The family tabs' order; the picker's own order when the context carries none.
    pub fn order(&self) -> Vec<ModelPickerProvider> {
        if self.provider_order.is_empty() {
            crate::menus::picker::model_menu::MODEL_MENU_PROVIDERS.to_vec()
        } else {
            self.provider_order.clone()
        }
    }

    /// The rows the open tab's agent offers. A tab that belongs to no agent offers what the chat's
    /// own agent does, except Favorites in a chat that can go on with another agent: it holds the
    /// starred models of every agent, and a pick starts one that offers the model.
    pub fn offered<'a>(
        &self,
        view: &ModelMenuView,
        entries: &'a ModelMenuEntries,
    ) -> Cow<'a, ModelMenuEntries> {
        let tab_agent = view
            .tab
            .as_ref()
            .and_then(ModelMenuTabId::agent_id)
            .filter(|id| self.agent_tabs.iter().any(|agent| agent.agent_id == *id));
        let own_agent = self.draft_agent_id.as_deref();
        if tab_agent.is_some() {
            return agent_tabs::offered_entries(entries, tab_agent);
        }
        if self.only_neon_hub_runs_opencode {
            return agent_tabs::offered_entries(entries, Some(NEON_HUB_AGENT_ID));
        }
        if view.tab == Some(ModelMenuTabId::Favorites) && !self.agent_tabs.is_empty() {
            return agent_tabs::named_entries(entries, own_agent);
        }
        agent_tabs::offered_entries(entries, own_agent)
    }

    /// What the open tab lists, from the view's tab or the tab the picker opens on. `entries` are
    /// the ones [`Self::offered`] answers.
    pub fn open_tab<'a>(&'a self, view: &ModelMenuView, entries: &ModelMenuEntries) -> OpenTab<'a> {
        let requested = view.tab.clone().unwrap_or_else(|| {
            agent_tabs::opening_tab(
                &self.agent_tabs,
                self.draft_agent_id.as_deref(),
                entries,
                self.provider,
                &self.order(),
            )
        });
        agent_tabs::resolve(
            &requested,
            &self.agent_tabs,
            self.draft_agent_id.as_deref(),
            entries,
        )
    }
}

/// What a click on a model row means for this session.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelMenuPick {
    /// The row belongs to this session's own agent, so it is an ordinary option pick. `effort` is
    /// set when the pick carries a reasoning level (the keyboard's Left and Right); a plain click
    /// leaves it out.
    Select {
        value: String,
        effort: Option<String>,
    },
    /// Another agent's model: the chat switches to that agent.
    Handoff {
        provider: ModelPickerProvider,
        model: String,
        effort: String,
    },
}

/// `modelMenuPick`.
///
/// `effort_for` is `modelMenuEffortFor(provider, model, currentEffort)`: the effort a model from
/// another agent starts on, which family e1's catalog answers because it knows that agent's
/// options. It is only consulted on the hand-off path.
pub fn model_menu_pick(
    row: &ModelMenuRow,
    context: &ModelMenuContext,
    effort: Option<String>,
    effort_for: impl FnOnce(ModelPickerProvider, &str, Option<&str>) -> String,
) -> ModelMenuPick {
    if Some(row.entry.provider) == context.provider {
        return ModelMenuPick::Select {
            value: model_menu_pick_value(&row.entry, context.model_value.as_deref()),
            effort,
        };
    }
    let model = model_menu_pick_value(&row.entry, None);
    let effort = effort
        .unwrap_or_else(|| effort_for(row.entry.provider, &model, context.effort_value.as_deref()));
    ModelMenuPick::Handoff {
        provider: row.entry.provider,
        model,
        effort,
    }
}

/// `modelMenuRowEfforts`: the reasoning levels a row's model offers and the one its pick starts
/// on. For the session's own model the levels come from the session's live descriptor, so they
/// match what the effort slider shows today; any other row asks its agent's catalog about the
/// model the pick would run.
///
/// `provider_catalogs` holds each provider's session option catalog for the whole menu: building
/// one per row was most of the document's cost on every publish.
///
/// CDXC:SessionChat 2026-11-03 WHY:
/// Both renderers draw the session's own row's start as its current level, so falling back to the model's default or middle level would claim a level the agent has not reported (for example OMP's Auto is not an offered fixed level). When the row's catalog `agent_keeps_effort`, its own row starts on no level (`""`) while the reported level is missing or unoffered: no level is marked, a pick without choosing a level leaves it to the agent, and Left and Right on the desktop start from an end of the list. Agents whose model switch always sets a level keep the session-level, default, then middle fallback, since an unmarked row would hide the level its pick sets.
/// SEE-ALSO: `SessionOptionCatalog::agent_keeps_effort` in packages/gx-chat-core/src/menus/option_catalog.rs; `effort_for` and `reasoning_for` in apps/desktop/src/app/native_chat/option_menu/model_menu/state.rs and the phone's `modelMenuState.ts` read the row's level; Ghostex's chat extension (`thinkingLevel` in server/src/agent_hooks/chat_channel_source.rs) reports Pi's and OMP's level.
fn model_menu_row_efforts(
    row: &ModelMenuRow,
    context: &ModelMenuContext,
    catalog: &AgentModelCatalog,
    provider_catalogs: &mut std::collections::BTreeMap<String, Option<SessionOptionCatalog>>,
) -> (Vec<ModelMenuEffort>, String) {
    let session_effort = context
        .descriptors
        .iter()
        .find(|descriptor| descriptor.id == "effort");
    let (choices, default_value) = match session_effort {
        Some(descriptor) if row.selected => match &descriptor.rows {
            OptionRows::Choices { choices, .. } => (
                choices
                    .iter()
                    .map(|choice| (choice.value.clone(), choice.label.clone()))
                    .collect(),
                descriptor.default_value.clone(),
            ),
            _ => (Vec::new(), None),
        },
        _ => {
            let pick_value = match model_menu_pick(row, context, None, |_, _, _| String::new()) {
                ModelMenuPick::Select { value, .. } => value,
                ModelMenuPick::Handoff { model, .. } => model,
            };
            provider_catalogs
                .entry(row.entry.provider.as_str().to_string())
                .or_insert_with(|| {
                    session_option_catalog(catalog, Some(row.entry.provider.as_str()))
                })
                .as_ref()
                .and_then(|options| {
                    options
                        .options_for_model(&pick_value)
                        .into_iter()
                        .find(|descriptor| descriptor.id == "effort")
                })
                .map(|descriptor| {
                    (
                        descriptor
                            .choice_list()
                            .iter()
                            .map(|choice| (choice.value.clone(), choice.label.clone()))
                            .collect(),
                        descriptor.default_value.clone(),
                    )
                })
                .unwrap_or_default()
        }
    };
    let efforts: Vec<ModelMenuEffort> = choices
        .into_iter()
        .map(|(value, label)| {
            let named = catalog.effort_label(&value);
            ModelMenuEffort {
                label: if named.is_empty() { label } else { named },
                guide: effort_guide(row.entry.provider.as_str(), &value),
                value,
                degraded: false,
            }
        })
        .collect();
    if efforts.is_empty() {
        return (efforts, String::new());
    }
    let offered = |value: Option<&str>| {
        value
            .filter(|value| efforts.iter().any(|effort| effort.value == *value))
            .map(str::to_string)
    };
    let current = offered(context.effort_value.as_deref());
    if current.is_none()
        && row.selected
        && provider_catalogs
            .entry(row.entry.provider.as_str().to_string())
            .or_insert_with(|| session_option_catalog(catalog, Some(row.entry.provider.as_str())))
            .as_ref()
            .is_some_and(SessionOptionCatalog::agent_keeps_effort)
    {
        return (efforts, String::new());
    }
    let effort = current
        .or_else(|| offered(default_value.as_deref()))
        .unwrap_or_else(|| efforts[efforts.len() / 2].value.clone());
    (efforts, effort)
}

/// Dims, in a coordinator's chat, the levels a coordinator can't run on (`orchestrator_effort.rs`).
/// A model the chat isn't on never starts on one; the model in use keeps showing its real level.
fn limit_to_coordinator(row: &mut ModelMenuRow) {
    for effort in &mut row.efforts {
        effort.guide.for_coordinator(&effort.value);
    }
    if !row.selected && !orchestrator_may_use(&row.effort) {
        let levels: Vec<&str> = row
            .efforts
            .iter()
            .map(|level| level.value.as_str())
            .collect();
        row.effort = default_orchestrator_effort(&levels).unwrap_or_default();
    }
}

/// Marks, in a coordinator's chat, the row and each of its levels that may give a degraded
/// experience: Low effort or below (CDXC:Coordinators 2026-12-07 in gx-protocol
/// `coordinator_effort_may_degrade`). A row without levels is never marked.
fn mark_degraded(row: &mut ModelMenuRow) {
    for effort in &mut row.efforts {
        effort.degraded = coordinator_effort_may_degrade(Some(&effort.value));
    }
    row.degraded = coordinator_effort_may_degrade(
        Some(row.effort.as_str()).filter(|effort| !effort.is_empty()),
    );
}

/// The search text the open tab filters by: none on a tab too short to show the search field, so
/// a query typed on a long tab never hides rows on a short one.
fn search_query<'a>(
    entries: &ModelMenuEntries,
    tab: ModelMenuTabId,
    view: &'a ModelMenuView,
    favorites: &[String],
) -> &'a str {
    if model_menu_search_enabled(entries, tab, favorites) {
        &view.query
    } else {
        ""
    }
}

/// The agent whose models the open tab lists: none on the favorites tab and on a "Start with" tab.
pub fn open_provider(state: &crate::state::ChatState) -> Option<ModelPickerProvider> {
    let context = state.pickers.model_menu_context.as_ref()?;
    let entries = context.entries(&state.pickers.catalogs);
    let entries = context.offered(&state.pickers.model_menu_view, &entries);
    let requested = state
        .pickers
        .model_menu_view
        .tab
        .clone()
        .unwrap_or_else(|| {
            agent_tabs::opening_tab(
                &context.agent_tabs,
                context.draft_agent_id.as_deref(),
                &entries,
                context.provider,
                &context.order(),
            )
        });
    let open = agent_tabs::resolve(
        &requested,
        &context.agent_tabs,
        context.draft_agent_id.as_deref(),
        &entries,
    );
    match open.models_tab() {
        Some(ModelMenuTabId::Provider(provider)) => Some(provider),
        _ => None,
    }
}

/// `modelMenuProjection`: the whole `modelMenu` document key.
pub fn model_menu_projection(
    context: &ModelMenuContext,
    view: &ModelMenuView,
    catalogs: &ModelMenuCatalogs,
    favorites: &[String],
    catalog: &AgentModelCatalog,
) -> Value {
    let all_entries = context.entries(catalogs);
    let entries = context.offered(view, &all_entries);
    let order = context.order();
    let requested = view.tab.clone().unwrap_or_else(|| {
        agent_tabs::opening_tab(
            &context.agent_tabs,
            context.draft_agent_id.as_deref(),
            &entries,
            context.provider,
            &order,
        )
    });
    let open = agent_tabs::resolve(
        &requested,
        &context.agent_tabs,
        context.draft_agent_id.as_deref(),
        &entries,
    );
    let open_agent = match &open {
        OpenTab::Models { agent, .. } => agent.map(|agent| agent.agent_id.as_str()),
        OpenTab::Start(agent) => Some(agent.agent_id.as_str()),
    };
    // A "Start with" tab has no models, so it gets no search, no Legacy models and no refresh.
    let tab = open.models_tab();
    let search_enabled = tab
        .clone()
        .is_some_and(|tab| model_menu_search_enabled(&entries, tab, favorites));
    let query = match tab.clone() {
        Some(tab) => search_query(&entries, tab, view, favorites),
        None => "",
    };
    // A new chat on an agent whose models chat cannot list has no reasoning, window or Fast
    // setting to show.
    let mut traits = if context.provider.is_none() {
        Vec::new()
    } else {
        model_menu_traits(
            &all_entries,
            &context.descriptors,
            context.provider.map(|provider| provider.as_str()),
            context.model_value.as_deref(),
            context
                .raw
                .pointer("/state/fastMode/value")
                .and_then(Value::as_str),
            catalog,
        )
    };
    // CDXC:SessionChat 2026-11-29 WHY:
    // The Fast button's note says the agent keeps Fast for new sessions, which is what Codex's
    // `/fast` does in a terminal (it saves to `~/.codex/config.toml`). A Native chat sends the
    // tier with each message and saves nothing, so the note would be false there and is left out.
    if context.raw.get("nonCliMode").and_then(Value::as_bool) == Some(true) {
        for fast in traits.iter_mut().filter(|entry| entry.id == "fastMode") {
            fast.hint = None;
        }
    }
    let current = ModelMenuCurrent {
        provider: context
            .provider
            .map(|provider| provider.as_str().to_string()),
        model: context.model_value.clone(),
    };
    let mut provider_catalogs = std::collections::BTreeMap::new();
    if context.coordinator {
        for reasoning in traits.iter_mut().filter(|entry| entry.id == "effort") {
            for choice in &mut reasoning.choices {
                choice.guide.for_coordinator(&choice.value);
            }
        }
    }
    let rows: Vec<ModelMenuRow> = match &open {
        OpenTab::Models { tab, agent } => {
            // Another agent of the same family lists the same models, but none of them is what
            // this chat runs.
            let other_agent = agent.is_some_and(|agent| {
                Some(agent.agent_id.as_str()) != context.draft_agent_id.as_deref()
            });
            model_menu_rows_with_side_list(
                &entries,
                tab.clone(),
                query,
                favorites,
                &current,
                view.legacy_open,
                view.side_list_open.as_deref(),
            )
            .into_iter()
            .map(|mut row| {
                (row.efforts, row.effort) =
                    model_menu_row_efforts(&row, context, catalog, &mut provider_catalogs);
                if starts_cursor(context, other_agent, row.entry.provider) {
                    row.efforts.clear();
                    row.effort.clear();
                }
                if !row.efforts.is_empty() {
                    row.effort_intro = effort_intro(row.entry.provider.as_str());
                }
                if context.coordinator {
                    limit_to_coordinator(&mut row);
                    mark_degraded(&mut row);
                }
                if let Some(side) = &mut row.side_list {
                    for choice in &mut side.choices {
                        choice.label =
                            crate::menus::catalog::chat_model_label(&choice.label).to_owned();
                    }
                } else {
                    row.entry.label =
                        crate::menus::catalog::chat_model_label(&row.entry.label).to_owned();
                }
                if other_agent {
                    row.selected = false;
                }
                row
            })
            .collect()
        }
        OpenTab::Start(_) => Vec::new(),
    };
    let rows_json: Vec<Value> = match &open {
        OpenTab::Start(agent) => vec![agent_tabs::start_row(
            agent,
            Some(agent.agent_id.as_str()) == context.draft_agent_id.as_deref(),
            context.draft,
        )],
        OpenTab::Models { .. } => rows
            .iter()
            .map(|row| serde_json::to_value(row).unwrap_or(Value::Null))
            .collect(),
    };
    // On a new chat's tab of another agent, and on a "Start with" tab, a pick starts that agent
    // for this chat only: no pick there saves a default, so neither the default/session keys nor
    // the hint that names them apply.
    let starts_agent = match &open {
        OpenTab::Start(_) => true,
        OpenTab::Models { agent, .. } => agent.as_ref().is_some_and(|agent| {
            Some(agent.agent_id.as_str()) != context.draft_agent_id.as_deref()
        }),
    };
    // Whether the model in use belongs to this list but isn't drawn, as under the shut Legacy
    // models: no row stands for it then, and the clients' settings are still its own.
    let own_hidden = !starts_agent
        && query.is_empty()
        && !rows.iter().any(|row| row.selected)
        && model_menu_entry_for(
            &all_entries,
            current.provider.as_deref(),
            current.model.as_deref(),
        )
        .is_some_and(|entry| {
            tab.as_ref().is_some_and(|tab| {
                *tab == ModelMenuTabId::Favorites || tab.as_str() == entry.provider.as_str()
            })
        });
    let session_scope = !starts_agent
        && context
            .provider
            .is_some_and(model_picker_supports_session_scope);
    json!({
        "tab": requested.as_str(),
        "query": query,
        "searchEnabled": search_enabled,
        "placeholder": MODEL_MENU_SEARCH_PLACEHOLDER,
        // Fetch latest models at the right end of the search row (`picker/refresh.rs`).
        "refresh": tab.clone().map_or(Value::Null, |tab| {
            crate::menus::picker::refresh::projection(tab, view.refreshing)
        }),
        /*
        CDXC:AgentLauncher 2026-11-21 DECISION:
        User (Q4371 "installed tabs"): the agent tabs row shows only installed agents (gxserver sends them, agents/cli_missing.rs) and ends with a "+" at its right that opens Settings > Agents (`openAgentSettings`), where more are installed or turned on. A Hermes chat's picker is its bot's own tab alone, so it has no "+".
        */
        "addAgent": context.provider != Some(ModelPickerProvider::Hermes),
        "tabs": agent_tabs::tabs(
            &context.agent_tabs,
            &entries,
            &tab.clone().unwrap_or_else(|| requested.clone()),
            open_agent,
            &order,
        )
            .into_iter()
            .map(|mut entry| {
                entry.handoff = context.hands_off
                    && entry.id != MODEL_MENU_FAVORITES_TAB
                    && context.provider.map(|provider| provider.as_str())
                        != Some(entry.id.as_str());
                entry
            })
            .collect::<Vec<_>>(),
        "rows": rows_json,
        "ownHidden": own_hidden,
        // The tab's Legacy models list: a toggle below the current models, whose rows follow
        // them in `rows` while it is open.
        "legacy": match tab.clone().map_or(0, |tab| model_menu_legacy_count(&entries, tab, query)) {
            0 => Value::Null,
            count => json!({
                "label": crate::menus::catalog::LEGACY_GROUP_LABEL,
                "count": count,
                "open": view.legacy_open,
            }),
        },
        "emptyText": rows_json
            .is_empty()
            .then(|| model_menu_empty_text(tab.clone().unwrap_or(ModelMenuTabId::Favorites), query)),
        // A "Start with" tab starts another agent on its own settings, so the footer of the agent
        // the chat runs now would change nothing there. Another agent's tab keeps Reasoning only,
        // which follows the highlighted row and rides the pick: Context Window and Fast are this
        // chat's, and a press there changed the chat being left. Cursor's tab has no levels.
        "traits": match &open {
            OpenTab::Start(_) => Vec::new(),
            OpenTab::Models { agent: Some(agent), .. } if starts_agent => traits
                .iter()
                .filter(|row| {
                    row.id == "effort" && agent.provider != Some(ModelPickerProvider::Cursor)
                })
                .map(|row| row.to_json())
                .collect::<Vec<_>>(),
            OpenTab::Models { .. } => traits.iter().map(|row| row.to_json()).collect::<Vec<_>>(),
        },
        "pill": match &context.taking_over {
            Some(next) => taking_over_pill_labels(&all_entries, next, catalog),
            None => model_menu_pill_labels(
                &all_entries,
                context.provider.map(|provider| provider.as_str()),
                context.model_value.as_deref(),
                context.model_label.as_deref(),
                &traits,
                catalog,
            ),
        },
        "error": context.selection_error,
        // What a coordinator's picker says while the highlighted row, at the level it would be
        // picked with, is marked `degraded`; absent outside a coordinator's chat.
        "degradedNote": context.coordinator.then_some(COORDINATOR_DEGRADED_TEXT),
        "disabled": context.disabled,
        // Right-click applies to this session only where the agent can; elsewhere the hint says
        // why not.
        "sessionScope": session_scope,
        // Settings > Chat > Picking a model: where the agent tells the scopes apart, a plain pick
        // applies to this chat only and right-click (the phone's other button) saves the default.
        "pickSessionOnly": session_scope && context.picks_session_only,
        // A pick here keeps or saves a model for this chat's agent; false where it starts another.
        "scopeKeys": !starts_agent,
        "scopeHint": if starts_agent {
            ""
        } else if session_scope && context.picks_session_only {
            "Click applies to this session only · Right-click saves as default"
        } else if session_scope {
            "Click saves as default · Right-click applies to this session only"
        } else if context.provider.is_none() && context.draft {
            // A new chat on an agent whose models chat cannot list has no model to save.
            ""
        } else {
            context
                .provider
                .map_or(MODEL_PICKER_DEFAULT_SCOPE_ONLY_REASON, model_picker_scope_reason)
        },
        // A new chat's tab of another agent: a pick there starts the chat with that agent, which
        // the phone's button says ("Switch to Claude (work)") even for a model of the same family.
        "switchTo": open_agent
            .filter(|agent| Some(*agent) != context.draft_agent_id.as_deref())
            .and_then(|agent| context.agent_tabs.iter().find(|tab| tab.agent_id == agent))
            .map(|agent| agent.name.clone()),
    })
}

/// A new chat's pick of this row starts Cursor, whose launch takes a model but no level (it keeps
/// the level inside its model ids), so the row offers none: a level picked there was dropped.
fn starts_cursor(
    context: &ModelMenuContext,
    other_agent: bool,
    provider: ModelPickerProvider,
) -> bool {
    context.draft
        && provider == ModelPickerProvider::Cursor
        && (other_agent || context.provider != Some(ModelPickerProvider::Cursor))
}

/// The rows the open menu currently shows, which is what a `modelMenuPick` action looks a key up
/// in.
pub fn model_menu_visible_rows(
    context: &ModelMenuContext,
    view: &ModelMenuView,
    catalogs: &ModelMenuCatalogs,
    favorites: &[String],
) -> Vec<ModelMenuRow> {
    let entries = context.entries(catalogs);
    let entries = context.offered(view, &entries);
    let Some(tab) = context.open_tab(view, &entries).models_tab() else {
        return Vec::new();
    };
    model_menu_rows_with_side_list(
        &entries,
        tab.clone(),
        search_query(&entries, tab, view, favorites),
        favorites,
        &ModelMenuCurrent {
            provider: context
                .provider
                .map(|provider| provider.as_str().to_string()),
            model: context.model_value.clone(),
        },
        view.legacy_open,
        view.side_list_open.as_deref(),
    )
}
