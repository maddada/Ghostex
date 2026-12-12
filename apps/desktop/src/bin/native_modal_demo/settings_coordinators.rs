//! Settings > Coordinators in the preview binary: with `GHOSTEX_NATIVE_MODAL_DEMO_COORDINATORS_ENV`
//! set to a test server's env.sh, the page's calls (the shared setup, its Thread models pickers,
//! Tell it to re-read, the playbook) go to that test gxserver, so the page shows a real server's coordinators.
use serde_json::Value;

const COORDINATORS_ENV: &str = "GHOSTEX_NATIVE_MODAL_DEMO_COORDINATORS_ENV";
const PATHS: [&str; 7] = [
    "/api/readCoordinatorSettings",
    "/api/setCoordinatorSettings",
    "/api/coordinatorWorkMenu",
    "/api/tellCoordinatorReread",
    "/api/readCoordinatorPlaybook",
    "/api/setCoordinatorPlaybook",
    "/api/readCoordinatorGuide",
];

pub(super) fn forwards(path: &str) -> bool {
    PATHS.contains(&path) && std::env::var(COORDINATORS_ENV).is_ok()
}

/// With `GHOSTEX_NATIVE_MODAL_DEMO_INTEGRATIONS_ENV` set to a test server's env.sh, Settings >
/// Integrations reads that server's skills and the agents that can see each one, and Fix links
/// them there (`/api/machineIntegrations`).
const INTEGRATIONS_ENV: &str = "GHOSTEX_NATIVE_MODAL_DEMO_INTEGRATIONS_ENV";

pub(super) fn forwards_integrations(path: &str) -> bool {
    path == "/api/machineIntegrations" && std::env::var(INTEGRATIONS_ENV).is_ok()
}

/// `/api/machineIntegrations` on that test gxserver; blocks, so call it off the main thread.
pub(super) fn forward_integrations(params: &Value) -> Result<Value, String> {
    super::settings_themes::forward_with(INTEGRATIONS_ENV, "/api/machineIntegrations", params)
}

/// `path` on the test gxserver; blocks, so call it off the main thread.
pub(super) fn forward(path: &str, params: &Value) -> Result<Value, String> {
    super::settings_themes::forward_with(COORDINATORS_ENV, path, params)
}
