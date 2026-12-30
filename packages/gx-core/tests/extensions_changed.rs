//! gxserver says when an extension was installed, updated, removed or switched, also one without a
//! panel, so an app that shows its page can load the one of its new server.

use ghostex_gx_core::{Core, MachineId};
use serde_json::json;

const NOW_MS: u64 = 1_790_000_000_000;

fn told(frame_says: Option<bool>) -> bool {
    let mut core = Core::new();
    let mut frame = json!({
        "type": "extensionPanelsChanged",
        "protocolVersion": ghostex_gx_core::protocol::GXSERVER_PROTOCOL_VERSION,
        "serverId": "server",
        "extensionPanels": {},
    });
    if let Some(changed) = frame_says {
        frame["extensionsChanged"] = json!(changed);
    }
    let output = core
        .handle_raw_frame(MachineId::Local, &frame.to_string(), NOW_MS)
        .expect("the frame parses");
    assert_eq!(output.changes.is_empty(), frame_says != Some(true));
    output.changes.side_state.installed_extensions
}

#[test]
fn an_update_of_an_extension_without_a_panel_is_told() {
    assert!(told(Some(true)));
}

#[test]
fn a_panel_that_only_drew_again_is_not() {
    assert!(!told(None));
}
