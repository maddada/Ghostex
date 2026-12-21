//! The warning pill a coordinator's chat shows while it runs on Low effort or below, which may give a
//! degraded experience ("You might get a degraded experience."), from the effort the chat's model
//! pill reads (gxserver's `selectedOptions`), so it follows an effort change at once. Its X folds
//! it to a small amber "i" icon right after the History pill, and a click on that icon opens it
//! again; the fold is kept per session in the `notices` store, under its own key, so it survives a
//! restart.
//!
//! CDXC:Coordinators 2026-11-13 WHY:
//! The pill waits until the chat knows the model (a value the agent reported, the launch flags, or the user's pick) or gxserver has read the agent's screen and found none, and until the fold has been read, so a coordinator never flashes the warning while its chat starts.
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User, of the warning: "It needs an X. Clicking X collapses it into a small warning 'i' icon in the composer's pills bar, placed right after the History pill. Clicking that icon shows the full warning again." The X replaces the pill's old "Hide for this chat" menu, and a chat that hid the pill that way opens folded. The renderers draw it as the strip's second pill, after History, never folded into the "+N" pill.
//! SEE-ALSO: packages/gx-protocol/src/coordinator.rs (the user's decision, the rule and its words), apps/desktop/src/app/native_chat/chat_pills.rs (desktop and web), apps/mobile/app/src/chat/native/cards/ChatPills.tsx (the phone), packages/gx-chat-core/src/menus/picker/projection.rs (the model picker's note).

use crate::document::ChatPill;
use crate::effect::Effect;
use crate::event::StorageKey;
use crate::menus::option_catalog::session_option_catalog;
use crate::menus::option_values::OptionSource;
use crate::protocol::{coordinator_effort_may_degrade, COORDINATOR_DEGRADED_TEXT};
use crate::questions::drafts::NOTICES_STORE;
use crate::state::ChatState;

/// The pill's id in `chatPills`.
pub const QUALITY_PILL: &str = "coordinatorQuality";
/// The command its X (`collapsed: true`) and its folded icon (`collapsed: false`) send.
pub const COLLAPSE_COMMAND: &str = "setCoordinatorQualityCollapsed";
const KEY_PREFIX: &str = "coordinatorQuality:";
const ADVICE: &str = "This coordinator runs on Low effort. A higher effort works better.";

/// Whether this chat folded the pill to its icon: `None` until the stored answer is read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoordinatorQualityState {
    pub collapsed: Option<bool>,
    /// The session key the read was asked for.
    pub read_for: Option<String>,
}

/// Where this session's fold is kept: the `notices` store, apart from its dismissed notice.
pub fn hidden_key(session_key: &str) -> StorageKey {
    StorageKey {
        store: NOTICES_STORE.to_string(),
        suffix: format!("{KEY_PREFIX}{session_key}"),
    }
}

/// True for this module's record, which the notices family must leave alone.
pub fn is_hidden_key(key: &StorageKey) -> bool {
    key.store == NOTICES_STORE && key.suffix.starts_with(KEY_PREFIX)
}

/// Asks for this coordinator chat's stored fold once per session.
pub fn read_hidden(state: &mut ChatState) -> Option<Effect> {
    let session_key = state.identity.session_key.clone();
    if session_key.is_empty()
        || !crate::extras::coordinator_threads::is_coordinator(
            state.session.coordinator_threads.as_deref(),
        )
        || state.extras.coordinator_quality.read_for.as_deref() == Some(session_key.as_str())
    {
        return None;
    }
    state.extras.coordinator_quality = CoordinatorQualityState {
        collapsed: None,
        read_for: Some(session_key.clone()),
    };
    Some(Effect::ReadStorage {
        key: hidden_key(&session_key),
    })
}

/// Adopts the stored fold for this session (a chat that hid the pill with the old "Hide for this
/// chat" row kept the same record, so it opens folded).
pub fn collapsed_loaded(state: &mut ChatState, key: &StorageKey, value: Option<&str>) {
    if *key != hidden_key(&state.identity.session_key) {
        return;
    }
    state.extras.coordinator_quality.collapsed = Some(value.is_some_and(|value| !value.is_empty()));
    state.core.request_publish();
}

/// `setCoordinatorQualityCollapsed`: the X folds the pill to its icon (`collapsed: true`), a click
/// on the icon opens it again (`collapsed: false`); kept for this session.
pub fn set_collapsed(state: &mut ChatState, collapsed: bool) -> Vec<Effect> {
    state.extras.coordinator_quality.collapsed = Some(collapsed);
    state.core.request_publish();
    vec![Effect::WriteStorage {
        key: hidden_key(&state.identity.session_key),
        value: collapsed.then(|| "1".to_string()),
        durable: true,
    }]
}

/// The pill, on a coordinator running on Low effort or below ([`coordinator_effort_may_degrade`]),
/// open or folded to its icon (`collapsed`).
pub fn pill(state: &ChatState) -> Option<ChatPill> {
    if !crate::extras::coordinator_threads::is_coordinator(
        state.session.coordinator_threads.as_deref(),
    ) {
        return None;
    }
    let collapsed = state.extras.coordinator_quality.collapsed?;
    degraded_choice(state)?;
    let text = COORDINATOR_DEGRADED_TEXT.to_string();
    Some(ChatPill {
        id: QUALITY_PILL.to_string(),
        label: text.clone(),
        aria_label: format!("{text} {ADVICE}"),
        meta: ADVICE.to_string(),
        collapsed: Some(collapsed),
        ..ChatPill::default()
    })
}

/// The model and effort the chat's model pill reads (`model|effort`) when the effort may give a
/// degraded experience ([`coordinator_effort_may_degrade`]: Low or below, as the user picked it or
/// the agent reported it, never a default); `None` on any other choice, and while the model is not
/// known yet. The pill and the first-message card's confirm line
/// (composer/first_message.rs) both read it.
pub fn degraded_choice(state: &ChatState) -> Option<String> {
    let catalog =
        session_option_catalog(&state.menus.model_catalog, state.session.agent.as_deref());
    let values = state.menus.options.state();
    let known = |id: &str| {
        values
            .get(id)
            .filter(|entry| entry.source != OptionSource::Default && !entry.value.is_empty())
    };
    let model_id = catalog
        .as_ref()
        .map(|catalog| catalog.model.id.clone())
        .unwrap_or_else(|| "model".to_string());
    let model = known(&model_id);
    // Nothing known yet: wait for the agent to report, or for gxserver to say it found nothing.
    if model.is_none() && !state.session.screen_probed {
        return None;
    }
    let effort = known("effort").map(|entry| entry.value.as_str());
    coordinator_effort_may_degrade(effort).then(|| {
        format!(
            "{}|{}",
            model.map(|entry| entry.value.as_str()).unwrap_or_default(),
            effort.unwrap_or_default()
        )
    })
}
