use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock},
    time::Instant,
};

use crate::domain::DomainStateError;

type SessionKey = (String, String);
static SWITCHES: OnceLock<Mutex<HashSet<SessionKey>>> = OnceLock::new();

static SWITCH_ENDS: OnceLock<Mutex<HashMap<SessionKey, Instant>>> = OnceLock::new();

fn switches() -> &'static Mutex<HashSet<SessionKey>> {
    SWITCHES.get_or_init(Default::default)
}

fn switch_ends() -> &'static Mutex<HashMap<SessionKey, Instant>> {
    SWITCH_ENDS.get_or_init(Default::default)
}

/// Why an identity observation changed nothing: the session is switching its agent.
pub(crate) const DRAFT_AGENT_SWITCH_REASON: &str = "draft-agent-switch-in-progress";

/// Set in the answer to a hook event whose conversation id was left out because the session is
/// switching its agent. The rest of the event was applied; the sender repeats the id
/// (acp/host/held_id.rs).
pub(crate) const CONVERSATION_ID_HELD_KEY: &str = "conversationIdHeld";

/// CDXC:Drafts 2026-09-16 WHY:
/// The draft row changes before its old CLI exits. Live process discovery could adopt that old CLI again, clearing the newly selected account and launch plan on each family change.
/// Keep identity observations out of this handoff until the serialized exit and launch writes finish, including cancellation and failure.
pub(crate) struct DraftAgentSwitch(SessionKey);

impl DraftAgentSwitch {
    pub(crate) fn begin(project_id: &str, session_id: &str) -> Result<Self, DomainStateError> {
        let key = (project_id.to_string(), session_id.to_string());
        if !switches().lock().unwrap().insert(key.clone()) {
            return Err(DomainStateError::bad_request(
                "This draft is already switching agents. Wait for the switch to finish.",
            ));
        }
        super::forget_failed_draft_switch(project_id, session_id);
        Ok(Self(key))
    }

    pub(super) fn key(&self) -> &SessionKey {
        &self.0
    }

    pub(crate) fn finish_after(
        self,
        completion: tokio::sync::oneshot::Receiver<
            Result<(), crate::session_chat_send::SessionChatSendError>,
        >,
    ) {
        tokio::spawn(async move {
            let _guard = self;
            let _ = completion.await;
        });
    }
}

impl Drop for DraftAgentSwitch {
    fn drop(&mut self) {
        // The presentation probe caches the old process for two seconds.
        crate::zmx::invalidate_zmx_process_identity_cache();
        switch_ends()
            .lock()
            .unwrap()
            .insert(self.0.clone(), Instant::now());
        switches().lock().unwrap().remove(&self.0);
    }
}

pub(crate) fn draft_agent_switch_in_progress(project_id: &str, session_id: &str) -> bool {
    switches()
        .lock()
        .unwrap()
        .contains(&(project_id.to_string(), session_id.to_string()))
}

/// Whether a screen reading taken at `taken_at` is from before this draft's agent switch: always
/// while the switch runs, and afterwards when it was taken before the switch ended.
pub(crate) fn screen_reading_predates_agent_switch(
    project_id: &str,
    session_id: &str,
    taken_at: Instant,
) -> bool {
    let key = (project_id.to_string(), session_id.to_string());
    switches().lock().unwrap().contains(&key)
        || switch_ends()
            .lock()
            .unwrap()
            .get(&key)
            .is_some_and(|ended| taken_at <= *ended)
}
