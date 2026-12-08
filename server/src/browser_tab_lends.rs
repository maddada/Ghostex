//! Lend to Agent: the user hands the Browser tab they are looking at to one agent session, and
//! takes it back. The app keeps which tab is lent to whom (it owns the tabs, and answers
//! `listBrowserPages` with the lent tab for that agent only, apps/desktop/src/app/browser_tab_lend.rs);
//! gxserver tells the agent its tab's page id, writes both steps into the security log, and on take
//! back ends the agent's open DevTools sockets to the tab.
//!
//! CDXC:Browser 2026-12-08 DECISION:
//! User (W400, picked "Lend this tab to an agent"): a Lend to Agent button in the Browser toolbar picks one running coordinator or main session of the tab's project (W114, 2026-12-09: "dont show worker sessions"; the agent is told the tab in a chat message naming its page id for Embedded Browser Use); that agent drives this exact tab, with the user's logins, and the tab says which agent is using it until the user takes it back. Only the user lends: these two routes take the app's own calls (the local listener, never a session's token, a paired phone, another computer or an extension), and the lend itself exists only in the app, which no agent can write to. The agent is told the page id in a message, since it otherwise picks the page it used last.
//! SEE-ALSO: server/src/server/cef_devtools_scope.rs (`project_page_ids`, which asks the app with the agent's own session), server/src/ghostex_cli/browser_mcp/agent_pages.rs (a lent page is the one the tools drive).

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::security::Principal;
use crate::server::AppState;

/// The app lent a tab to an agent session.
pub(crate) const LEND_BROWSER_TAB_ENDPOINT: &str = "/api/lendBrowserTab";
/// The app took a lent tab back.
pub(crate) const TAKE_BACK_BROWSER_TAB_ENDPOINT: &str = "/api/takeBackBrowserTab";

/// The longest page title the message to the agent repeats.
const TITLE_CHARS: usize = 200;
/// The longest address the message to the agent repeats.
const URL_CHARS: usize = 600;

/// What one lend or take back names.
#[derive(Clone, Debug, PartialEq)]
struct TabLend {
    project_id: String,
    session_id: String,
    page_id: String,
    title: String,
    url: String,
}

impl TabLend {
    fn from_params(
        state: &AppState,
        params: &Map<String, Value>,
    ) -> Result<Self, DomainStateError> {
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string()
        };
        let agent = text("agentSessionRef");
        let parts = ghostex_gx_protocol::session_ref::parse_global_session_ref(&agent).ok_or_else(
            || DomainStateError::bad_request("agentSessionRef must be a session's Global Ref."),
        )?;
        if parts.server_id != state.metadata.server_id.as_str() {
            return Err(DomainStateError::bad_request(
                "A Browser tab can only be lent to a session on this computer.",
            ));
        }
        let page_id = text("pageId");
        if page_id.is_empty() {
            return Err(DomainStateError::bad_request("pageId is required."));
        }
        Ok(TabLend {
            project_id: parts.project_id.to_string(),
            session_id: parts.session_id.to_string(),
            page_id,
            title: text("title").chars().take(TITLE_CHARS).collect(),
            url: text("url").chars().take(URL_CHARS).collect(),
        })
    }
}

/// Only the app at this computer lends: the token file (which the app uses) or its owner session.
fn may_lend(caller: &Principal) -> bool {
    matches!(caller, Principal::LocalAgent | Principal::Owner { .. })
}

/// What the agent is told when a tab is lent to it.
fn lend_message(lend: &TabLend) -> String {
    let title = if lend.title.is_empty() {
        "a Browser tab".to_string()
    } else {
        format!("the Browser tab \"{}\"", lend.title)
    };
    let address = if lend.url.is_empty() {
        String::new()
    } else {
        format!(" ({})", lend.url)
    };
    format!(
        "The user lent you {title}{address} in Ghostex's Browser. Browser tab reference: page id {page}. Use it with Ghostex Embedded Browser Use (`ghostex browser --help`; `ghostex browser mcp --page {page}`, which also drives this tab when you name no page). It is signed in as the user, so act only on what the user asks of you there. The user can take it back at any time, and then the tools stop reaching it.",
        page = lend.page_id,
    )
}

/// `/api/lendBrowserTab` and `/api/takeBackBrowserTab`.
pub(crate) async fn handle_browser_tab_lend(
    state: &Arc<AppState>,
    endpoint: &str,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if !may_lend(caller) {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only you can lend or take back a Browser tab, from the Browser toolbar."
                .to_string(),
        });
    }
    let lend = TabLend::from_params(state, params)?;
    let target = format!(
        "{} ({})",
        crate::browser_agent_limits::logged_address(&lend.url),
        crate::ids::create_global_session_ref(
            state.metadata.server_id.as_str(),
            &lend.project_id,
            &lend.session_id,
        )
    );
    if endpoint == TAKE_BACK_BROWSER_TAB_ENDPOINT {
        let ended = state.cef_devtools.end_agent_page_sessions(
            &lend.project_id,
            &lend.session_id,
            &lend.page_id,
        );
        crate::audit::record(
            crate::audit::Action::new(
                "browser.takeBackTab",
                "Took a Browser tab back from an agent",
            )
            .target(target),
            crate::audit::Actor::current(),
            crate::audit::Outcome::Done,
            None,
        );
        return Ok(json!({ "ok": true, "endedSockets": ended }));
    }
    let (error, queued) = crate::visual_pages::deliver_chat_message(
        state,
        lend.project_id.clone(),
        lend.session_id.clone(),
        lend_message(&lend),
        format!("browser-tab-lend-{}", uuid::Uuid::new_v4()),
        false,
        false,
    )
    .await;
    let outcome = match &error {
        Some(message) => crate::audit::Outcome::Failed(message.clone()),
        None => crate::audit::Outcome::Done,
    };
    crate::audit::record(
        crate::audit::Action::new("browser.lendTab", "Lent a Browser tab to an agent")
            .target(target),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
    match error {
        Some(message) => Err(DomainStateError {
            code: "dependencyUnavailable",
            message,
        }),
        None => Ok(json!({ "ok": true, "queued": queued })),
    }
}
