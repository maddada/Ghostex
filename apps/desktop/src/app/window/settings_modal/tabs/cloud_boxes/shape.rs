//! The shape the page will have, from gxserver's answers alone: which services are on and how many
//! rows each list has. The page keeps it for its next start (last_answers.rs), and the app can ask
//! for it before the page was ever opened, so its first visit doesn't open as someone new's.
use super::cloud_box_list::chat_box_awake;
use super::cloud_providers::LISTED;
use super::last_answers::{ACCOUNTS, ASLEEP_BOXES, AWAKE_BOXES};
use super::run_boxes::{RunsAnswer, awake};
use ghostex_gx_protocol::cloud_box::{
    AgentLoginsResult, CloudAgentLogin, CloudBox, CloudProvider, CloudProviderConnectionState,
    CloudProviderId, CloudRunBox, ListResult, ProvidersResult,
};
use serde::Deserialize as _;
use serde_json::Value;

/// Only names of Ghostex's own lists and services, and numbers.
#[derive(Debug, PartialEq)]
pub(crate) struct CloudBoxesShape {
    /// For `SettingsStore::set_cloud_services_on`. AgentBox is never in it: only its own program
    /// knows, and that asks its clouds.
    pub(crate) services_on: Vec<String>,
    /// For `SettingsStore::remember_rows`.
    pub(crate) rows: Vec<(&'static str, usize)>,
}

/// The shape by `/api/cloudBoxes`' `providers`, `list`, `runs` and `agentLogins`, which gxserver
/// answers from its own files. `None` when one of them can't be read.
pub(crate) fn shape_of(
    providers: &Value,
    list: &Value,
    runs: &Value,
    logins: &Value,
) -> Option<CloudBoxesShape> {
    let providers = ProvidersResult::deserialize(providers).ok()?.providers;
    let boxes = ListResult::deserialize(list).ok()?.boxes;
    let runs = RunsAnswer::deserialize(runs).ok()?.boxes;
    let logins = AgentLoginsResult::deserialize(logins).ok()?.logins;
    let listed = |provider: &&CloudProvider| {
        let id = provider.id.as_str();
        id == "local" || LISTED.iter().any(|(listed, _)| *listed == id)
    };
    let on = |provider: &&CloudProvider| provider_on(provider, Some(&boxes)) == Some(true);
    let (awake, asleep) = box_counts(&boxes, &runs);
    Some(CloudBoxesShape {
        services_on: (providers.iter().filter(listed).filter(on))
            .map(|provider| provider.id.as_str().to_string())
            .collect(),
        rows: vec![
            (AWAKE_BOXES, awake),
            (ASLEEP_BOXES, asleep),
            (ACCOUNTS, listed_accounts(&logins)),
        ],
    })
}

/// Whether the service is set up; `None` while only its boxes can say.
pub(super) fn provider_on(provider: &CloudProvider, boxes: Option<&[CloudBox]>) -> Option<bool> {
    if provider.id == CloudProviderId::Local {
        // It has no sign-in: a box made with it says it was in use.
        return if provider.available {
            Some(true)
        } else {
            Some(boxes?.iter().any(|row| row.provider == provider.id))
        };
    }
    Some(!matches!(
        provider.state,
        CloudProviderConnectionState::NotConnected | CloudProviderConnectionState::Connecting
    ))
}

/// How many boxes are awake and how many asleep.
pub(super) fn box_counts(chats: &[CloudBox], runs: &[CloudRunBox]) -> (usize, usize) {
    let up = chats.iter().filter(|row| chat_box_awake(row)).count()
        + runs.iter().filter(|row| awake(row)).count();
    (up, chats.len() + runs.len() - up)
}

/// How many rows "Accounts your boxes may use" has.
pub(super) fn listed_accounts(logins: &[CloudAgentLogin]) -> usize {
    let listed = |login: &&CloudAgentLogin| matches!(login.agent.as_str(), "claude" | "codex");
    logins.iter().filter(listed).count()
}
