//! The HTTP agent component and extension downloads use, with the proxy Settings > Updates >
//! Downloads picks (CDXC:Updates 2026-12-10 in packages/settings-catalog/src/download_proxy.rs).
//! Every other outbound request keeps `http_agent::agent()`, which never uses a proxy (its
//! loopback calls must not go through one).

use std::sync::{Mutex, PoisonError};

use ghostex_settings_catalog::download_proxy::DownloadProxy;
use serde_json::Value;

use super::{DownloadError, DownloadFailureReason};

struct Current {
    choice: DownloadProxy,
    agent: Option<ureq::Agent>,
}

static CURRENT: Mutex<Option<Current>> = Mutex::new(None);

/// The settings watch read the settings: remembers the pick. `true` when it changed since the
/// last read (not at the first one), so a download that failed can try again with it.
pub(crate) fn settings_read(settings: Option<&Value>) -> bool {
    let choice = DownloadProxy::from_settings(settings);
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = current
        .as_ref()
        .is_some_and(|current| current.choice != choice);
    if current
        .as_ref()
        .is_none_or(|current| current.choice != choice)
    {
        *current = Some(Current {
            choice,
            agent: None,
        });
    }
    changed
}

/// The agent for one download, through the picked proxy. A typed address that is not a proxy
/// address fails here, saying where to fix it.
pub(crate) fn agent() -> Result<ureq::Agent, DownloadError> {
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    let current = current.get_or_insert_with(|| Current {
        choice: DownloadProxy::Environment,
        agent: None,
    });
    if let Some(agent) = &current.agent {
        return Ok(agent.clone());
    }
    let proxy = match &current.choice {
        DownloadProxy::Environment => ureq::Proxy::try_from_env(),
        DownloadProxy::Off => None,
        DownloadProxy::Custom(address) => Some(ureq::Proxy::new(address).map_err(|error| {
            DownloadError::new(
                DownloadFailureReason::Other,
                format!(
                    "The proxy address in Settings > Updates > Downloads ({address}) isn't a proxy address: {error}"
                ),
            )
        })?),
    };
    let agent = crate::http_agent::build_agent(crate::http_agent::config().proxy(proxy).build());
    current.agent = Some(agent.clone());
    Ok(agent)
}
