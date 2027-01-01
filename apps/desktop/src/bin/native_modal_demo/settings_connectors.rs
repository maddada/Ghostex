//! Settings > Connectors in the preview binary: with `GHOSTEX_NATIVE_MODAL_DEMO_CONNECTORS_ENV` set
//! to a test server's env.sh, the page's reads and its gh and gws sign-ins go to that test
//! gxserver, so the rows show a real server's answers (`page-connectors`).
use serde_json::Value;

const CONNECTORS_ENV: &str = "GHOSTEX_NATIVE_MODAL_DEMO_CONNECTORS_ENV";
const PATHS: [&str; 9] = [
    "/api/readConnectors",
    "/api/readConnectorsMap",
    "/api/signInClaudeSlack",
    "/api/finishClaudeSlackSignIn",
    "/api/cancelClaudeSlackSignIn",
    "/api/signOutClaudeSlack",
    "/api/signInConnectorCli",
    "/api/cancelConnectorCliSignIn",
    "/api/signOutConnectorCli",
];

pub(super) fn forwards(path: &str) -> bool {
    PATHS.contains(&path) && std::env::var(CONNECTORS_ENV).is_ok()
}

/// `path` on the test gxserver; blocks, so call it off the main thread.
pub(super) fn forward(path: &str, params: &Value) -> Result<Value, String> {
    super::settings_themes::forward_with(CONNECTORS_ENV, path, params)
}
