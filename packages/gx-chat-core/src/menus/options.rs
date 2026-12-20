//! Everything the composer's option pills publish, in one pass over the state.
//!
//! Port of `packages/shared/session-chat-controller/native-options.ts` and
//! `packages/shared/session-chat-controller/session-options.ts`. The TypeScript was a React hook
//! chain (`useMemo` over the catalog, `useLayoutEffect` for the detection, a store with
//! listeners); here it is one function of the state, because the state already holds what the
//! hooks memoized.

use serde::Serialize;
use serde_json::Value;

use crate::menus::accounts_data::AccountsState;
use crate::menus::option_catalog::{
    session_option_catalog, OptionDescriptor, OptionDispatch, SessionOptionCatalog,
};
use crate::menus::option_menu::{
    is_mode_button, option_menu_sections, options_may_resolve, visible_options, OptionCaps,
};
use crate::menus::option_menus::{
    native_option_menus, DraftAgent, NativeOptionMenus, OptionMenuParams,
};
use crate::menus::option_pills::{
    account_indicator, account_sign_in_note, option_pill_values, options_title,
};
use crate::menus::option_values::{current_model_value, OptionState};
use crate::state::{ChatContext, ChatState};

/// `modelPickerProvider(icon)`, as the option pills need it: the provider's wire spelling.
///
/// The rule itself is family e2's (`crate::menus::picker::model_picker::model_picker_provider`); this
/// is the same answer with `ModelPickerProvider::as_str` applied, because the pills publish
/// `modelProvider` as a plain string. It was a second copy of the table until 2026-09-22.
pub fn model_picker_provider(icon: Option<&str>) -> Option<&'static str> {
    crate::menus::picker::model_picker::model_picker_provider(icon)
        .map(|provider| provider.as_str())
}

/// `modelPickerSupportsSessionScope(provider)`, keyed by the wire spelling.
///
/// A provider string the catalog does not know answers false, which is what the enum's own
/// `model_picker_supports_session_scope` cannot be handed at all.
pub fn picker_supports_session_scope(provider: &str) -> bool {
    crate::menus::picker::model_picker::ModelPickerProvider::from_wire(provider)
        .is_some_and(crate::menus::picker::model_picker::model_picker_supports_session_scope)
}

/// The pill labels the composer draws, in the key order `JSON.stringify` writes them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionLabels {
    pub model: Option<String>,
    pub model_display: Option<String>,
    pub options: Option<String>,
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode_value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_chip: Option<AgentChip>,
    pub fast: bool,
    pub plan: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_indicator: Option<String>,
    /// The bound account needs signing in on the session's computer: the model pill's tooltip line
    /// (`option_pills::account_sign_in_note`), and the account mark draws amber.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_sign_in_note: Option<String>,
    pub options_title: String,
    pub options_tooltip: String,
    pub show_model: bool,
    pub show_options: bool,
    /// Words beside the Mode button while something about the mode waits ("Bypass when idle",
    /// `menus/mode_restart.rs`); the desktop's button is otherwise a glyph alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode_note: Option<String>,
}

/// The bot a Hermes session talks to (`Harry`, `session_chat_hermes_status.rs`), drawn as a chip
/// before the model pill; the pill then drops the agent logo the chip carries.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentChip {
    pub name: String,
    pub icon: Option<String>,
}

/// The `sessionOptions` document key: the catalog's serializable half, the descriptors for the
/// model believed to be running, and the current values.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionOptionsDocument {
    pub session_key: Option<String>,
    pub catalog: Option<PublishedCatalog>,
    pub option_descriptors: Vec<OptionDescriptor>,
    pub state: OptionState,
}

/// What `JSON.stringify` leaves of a catalog once its two functions are dropped.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishedCatalog {
    pub model: OptionDescriptor,
    pub model_icon: String,
}

/// Everything family e1 computes for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeChatOptions {
    pub catalog: Option<SessionOptionCatalog>,
    pub option_descriptors: Vec<OptionDescriptor>,
    pub state: OptionState,
    pub session_key: Option<String>,
    /// The picker lineup, or `None` for an agent outside the model catalog.
    pub model_provider: Option<&'static str>,
    /// `canQueue`: the daemon can apply a model choice for this session.
    pub can_pick_model: bool,
    /// The agent accepts queued option changes, so Plan and Fast stay live while it works.
    pub queued_controls: bool,
    pub can_send_key: bool,
    pub option_menus: NativeOptionMenus,
    pub option_labels: OptionLabels,
    pub session_options: SessionOptionsDocument,
}

impl NativeChatOptions {
    /// The caps every menu rule reads.
    pub fn caps(&self) -> OptionCaps {
        OptionCaps {
            can_send_key: self.can_send_key,
            can_pick_model: self.can_pick_model,
            queued_controls: self.queued_controls,
        }
    }
}

/// True in an orchestrator's chat, whose effort pickers offer only the orchestrator levels.
pub(crate) fn is_orchestrator(state: &ChatState) -> bool {
    crate::extras::coordinator_threads::is_coordinator(state.session.coordinator_threads.as_deref())
}

/// True in an orchestrator's chat while Show all effort levels (`orchestratorAllEfforts`) is off,
/// the only case its effort pickers are narrowed.
pub(crate) fn limits_orchestrator_efforts(state: &ChatState) -> bool {
    is_orchestrator(state) && !state.core.all_orchestrator_efforts_enabled
}

/// Keeps only the orchestrator levels (`orchestrator_efforts`) in an effort descriptor's choices,
/// plus `current`, the level the session is on.
pub(crate) fn limit_to_orchestrator_efforts(
    descriptors: &mut [OptionDescriptor],
    current: Option<&str>,
) {
    for descriptor in descriptors
        .iter_mut()
        .filter(|descriptor| descriptor.id == "effort")
    {
        let Some(choices) = descriptor.choices.as_mut() else {
            continue;
        };
        let values: Vec<&str> = choices.iter().map(|choice| choice.value.as_str()).collect();
        let offered =
            crate::menus::orchestrator_effort::orchestrator_efforts(&values, false, current);
        choices.retain(|choice| offered.contains(&choice.value));
    }
}

/// `computeNativeChatOptions`.
pub fn compute_native_chat_options(state: &ChatState, _context: &ChatContext) -> NativeChatOptions {
    let menus = &state.menus;
    let agent = state.session.agent.as_deref();
    let catalog = session_option_catalog(&menus.model_catalog, agent);
    let values = menus.options.state().clone();
    let mut option_descriptors = match &catalog {
        Some(catalog) => {
            let model_value = current_model_value(catalog, &values);
            catalog.options_for_model(&model_value)
        }
        None => Vec::new(),
    };
    if state.session.non_cli_mode {
        option_descriptors.retain(|descriptor| !is_mode_button(descriptor));
        for descriptor in option_descriptors
            .iter_mut()
            .filter(|descriptor| crate::menus::option_menu::is_codex_plan_mode_toggle(descriptor))
        {
            descriptor.id = crate::menus::option_menu::NATIVE_PLAN_MODE_ID.to_string();
        }
        option_descriptors.push(crate::menus::option_catalog::acp_approval_mode_for(agent));
    }
    if limits_orchestrator_efforts(state) {
        let current = values.get("effort").map(|entry| entry.value.clone());
        limit_to_orchestrator_efforts(&mut option_descriptors, current.as_deref());
    }
    // A model pill that hands the change to the terminal has no picker behind it, so a Hermes chat
    // keeps its `/model` hint until gxserver has read the profile's lineup (Hermes writes the
    // session row, and with it the profile, only on the first turn).
    let provider = model_picker_provider(
        catalog
            .as_ref()
            .filter(|catalog| !matches!(catalog.model.dispatch, OptionDispatch::TerminalHandoff))
            .map(|catalog| catalog.model_icon.as_str()),
    );
    // `chat.pendingModelSelection !== undefined && provider !== undefined`: absent means the
    // daemon never carried the field, which is the "cannot queue a model" state.
    // Before the first server read/snapshot arrives (`state.messages.snapshot.is_none()`), allow
    // picking right away so a brand-new session's model picker is immediately interactive; the
    // outbox holds the pick optimistically and delivers it once the server read confirms support.
    let can_pick_model = (!state.session.pending_model_selection.is_absent()
        || state.messages.snapshot.is_none())
        && provider.is_some();
    let queued_controls = state.session.non_cli_mode
        || matches!(
            catalog.as_ref().map(|catalog| catalog.model_icon.as_str()),
            Some("codex")
                | Some("claude")
                | Some("opencode")
                | Some("antigravity-cli")
                | Some("command-code")
        );
    let can_send_key = menus.can_send_key;
    let draft_agents = DraftAgent::list(state.session.available_agents.as_ref());
    let pending_draft_switch = state.menus.draft_agent_switch.as_ref();
    let draft_agent_id = pending_draft_switch
        .map(|switch| switch.agent_id.clone())
        .or_else(|| state.session.session_agent_id.clone());
    // `selectionError: modelSelection.selectionError` (`native-options.ts:112`), which is the
    // pending selection's own `errorMessage` once it has failed (`model-selection.ts:223`). It was
    // hardcoded to `None` here, so the option pill's model menu could never draw the "Not applied"
    // heading the model menu two fields away draws from the same value.
    let selection_error = state.pickers.model_selection.selection_error.clone();
    let menu_params = OptionMenuParams {
        can_pick_model,
        working: crate::session::working::is_working(state),
        can_send_key,
        draft_agents: draft_agents.clone(),
        draft_agent_id: draft_agent_id.clone(),
        has_provider: provider.is_some(),
        selection_error: selection_error.clone(),
        unavailable_modes: state.session.unavailable_modes.clone(),
        non_cli_mode: state.session.non_cli_mode,
        claude_chrome: state.session.claude_chrome.clone(),
        switch_to_terminal_hidden: crate::extras::native_switch::switch_to_terminal_based_hidden(
            state,
        ),
    };
    let option_menus =
        native_option_menus(catalog.as_ref(), &values, &option_descriptors, &menu_params);
    let pill_values = option_pill_values(
        &menus.model_catalog,
        catalog.as_ref(),
        &option_descriptors,
        &values,
    );
    let sections = option_menu_sections(
        &visible_options(
            &option_descriptors,
            OptionCaps {
                can_send_key,
                can_pick_model,
                queued_controls: provider.is_some(),
            },
        )
        .into_iter()
        .filter(|descriptor| !is_mode_button(descriptor))
        .collect::<Vec<_>>(),
    );
    let draft_agent = draft_agents.as_ref().and_then(|agents| {
        agents
            .iter()
            .find(|agent| Some(agent.agent_id.as_str()) == draft_agent_id.as_deref())
    });
    let accounts = accounts_state(state);
    let mut option_labels = OptionLabels {
        model: pill_values.model.clone(),
        model_display: pill_values.model_display.clone(),
        options: pill_values.options.clone(),
        mode: pill_values.mode.clone(),
        mode_value: pill_values.mode_value.clone(),
        agent_icon: pill_values.agent_icon.clone(),
        agent_chip: None,
        fast: pill_values.fast,
        plan: pill_values.plan,
        // Screenshot mode names no account (CDXC:ScreenshotMode 2026-12-16 in
        // apps/desktop/src/app/screenshot_mode.rs).
        account_indicator: account_indicator(accounts.as_ref())
            .filter(|_| !state.core.screenshot_mode),
        account_sign_in_note: account_sign_in_note(
            accounts.as_ref(),
            state
                .session
                .computer
                .computer
                .as_ref()
                .filter(|computer| computer.remote)
                .map(|computer| computer.name.as_str())
                .filter(|name| !name.trim().is_empty())
                .or_else(|| {
                    state
                        .session
                        .computer
                        .computer
                        .as_ref()
                        .filter(|computer| computer.remote)
                        .map(|_| "another computer")
                }),
            state.core.hide_account_emails,
        ),
        options_title: options_title(&sections, pill_values.fast, pill_values.plan, ""),
        options_tooltip: options_title(
            &sections,
            pill_values.fast,
            pill_values.plan,
            if provider.is_some() {
                " ({shortcut})"
            } else {
                ""
            },
        ),
        show_model: catalog.is_some() || !option_menus.model.is_empty(),
        show_options: !option_menus.options.is_empty()
            || (pill_values.options.is_none()
                && catalog
                    .as_ref()
                    .is_some_and(|catalog| options_may_resolve(catalog, can_send_key))),
        mode_note: None,
    };
    let waiting_note = if crate::menus::mode_restart::restart_pending(state) {
        Some(crate::menus::mode_restart::restart_pill_note(state))
    } else {
        crate::menus::chrome_switch::pill_suffix(state)
    };
    if let Some(note) = waiting_note {
        option_labels.mode = Some(crate::menus::mode_restart::pill_label(
            option_labels.mode.as_deref(),
            &note,
        ));
        option_labels.mode_note = Some(note);
    }
    // CDXC:SessionChat 2026-12-20 DECISION: Keep the early picker, but never
    // present the catalog's first model as a confirmed launch choice.
    let waiting_for_model = state.messages.snapshot.is_none()
        && catalog
            .as_ref()
            .is_some_and(|cat| !values.contains_key(&cat.model.id));
    // Never show "Default", "Default (recommended)", "Auto", "Model", or blank when the agent has
    // a concrete model list: resolve to the agent's concrete default model from the catalog.
    let concrete_default = catalog.as_ref().and_then(|cat| {
        crate::menus::catalog::resolved_default_model(&menus.model_catalog, &cat.model_icon)
    });
    let model_is_placeholder = option_labels
        .model
        .as_deref()
        .is_some_and(crate::menus::catalog::is_placeholder_model_label);
    if waiting_for_model && option_labels.show_model {
        option_labels.model = Some("Model".into());
        option_labels.model_display = option_labels.model.clone();
    } else if option_labels.show_model && (option_labels.model.is_none() || model_is_placeholder) {
        if let Some((_, label, _)) = concrete_default {
            option_labels.model_display = Some(crate::menus::catalog::truncate_agent_model_label(
                &label,
                crate::menus::catalog::AGENT_MODEL_LABEL_MAX_CHARS,
            ));
            option_labels.model = Some(label);
        } else if state.session.screen_probed && option_labels.model.is_none() {
            option_labels.model = Some("Model".to_string());
            option_labels.model_display = option_labels.model.clone();
        }
    }
    if state.session.screen_probed {
        if option_labels.show_options && option_labels.options.is_none() {
            option_labels.options = Some("Options".to_string());
        }
    }
    let bot = state
        .session
        .selected_options
        .as_ref()
        .and_then(|options| options.get("hermesStatus")?.get("name")?.as_str());
    if let Some(name) = bot.filter(|_| option_labels.show_model) {
        option_labels.agent_chip = Some(AgentChip {
            name: name.to_string(),
            icon: option_labels.agent_icon.take(),
        });
    }
    // An agent outside the model catalog keeps its own pill: the draft's own row names it.
    if catalog.is_none() {
        if let Some(draft_agent) = draft_agent {
            option_labels.model = Some(draft_agent.name.clone());
            option_labels.model_display = Some(draft_agent.name.clone());
            option_labels.agent_icon = draft_agent.icon.clone();
        }
    }
    // Optimistically reflect an in-flight draft agent switch in the pill before the RPC settles;
    // a refused switch clears `draft_agent_switch` and restores the server's values.
    if let Some(switch) = pending_draft_switch {
        if let Some(draft_agent) = draft_agent {
            option_labels.agent_icon = draft_agent.icon.clone();
            if let Some(model) = switch.model.as_deref().filter(|m| !m.trim().is_empty()) {
                option_labels.model = Some(model.to_string());
                option_labels.model_display =
                    Some(crate::menus::catalog::truncate_agent_model_label(
                        model,
                        crate::menus::catalog::AGENT_MODEL_LABEL_MAX_CHARS,
                    ));
            } else {
                option_labels.model = Some(draft_agent.name.clone());
                option_labels.model_display = Some(draft_agent.name.clone());
            }
        }
    }
    let session_options = SessionOptionsDocument {
        // `computeSessionChatOptions` publishes the STORAGE key, which a draft session suffixes
        // with its agent id, not the bare session key the host handed over.
        session_key: menus.options.storage_key.clone(),
        catalog: catalog.as_ref().map(|catalog| PublishedCatalog {
            model: catalog.model.clone(),
            model_icon: catalog.model_icon.clone(),
        }),
        option_descriptors: option_descriptors.clone(),
        state: values.clone(),
    };
    NativeChatOptions {
        catalog,
        option_descriptors,
        state: values,
        session_key: menus.options.storage_key.clone(),
        model_provider: provider,
        can_pick_model,
        queued_controls,
        can_send_key,
        option_menus,
        option_labels,
        session_options,
    }
}

/// The storage key the option values are kept under, latching a draft's agent suffix.
///
/// CDXC:Drafts 2026-08-28 WHY:
/// The suffix latches for the life of this core: promotion (the first send) stops the daemon
/// sending `availableAgents`, and without the latch the key would move back mid-session and drop
/// a dispatched value gxserver has not confirmed yet. A later reload of a promoted session lands
/// on the plain key again, by which time detection is the authority anyway.
pub fn option_storage_key(
    latched: &mut Option<(String, Option<String>)>,
    session_key: Option<&str>,
    draft_agent_id: Option<&str>,
) -> Option<String> {
    if let Some(draft_agent_id) = draft_agent_id.filter(|id| !id.is_empty()) {
        *latched = Some((draft_agent_id.to_string(), session_key.map(str::to_string)));
    }
    let session_key = session_key?;
    let storage_agent_id = latched.as_ref().and_then(|(agent_id, latched_key)| {
        if latched_key.as_deref() == Some(session_key) {
            Some(agent_id.as_str())
        } else {
            None
        }
    });
    Some(match storage_agent_id {
        Some(agent_id) => format!("{session_key}#{agent_id}"),
        None => session_key.to_string(),
    })
}

/// The `accounts` answer parsed, for the surfaces that need more than the raw value.
pub fn accounts_state(state: &ChatState) -> Option<AccountsState> {
    let accounts = state
        .menus
        .accounts
        .as_ref()
        .map(AccountsState::from_value)?;
    Some(match state.core.screenshot_mode {
        true => accounts.unnamed(),
        false => accounts,
    })
}

/// `chat.selectedOptions` as the option store folds it.
pub fn selected_options(state: &ChatState) -> Option<&Value> {
    state.session.selected_options.as_ref()
}
