//! The list as Ghostex Flow draws it, worked out from each computer's sidebar snapshot by the same
//! gx-core code, so the app, `ghostex lanes` and Flow's own jobs never disagree about what is in a
//! lane.

use std::path::Path;

use ghostex_gx_core::flow_lanes::{flow_list, FlowCopies, FlowDocument, FlowList};
use ghostex_gx_core::protocol::PresentationSnapshot;
use ghostex_gx_core::unified_sidebar::unified_lane_inputs;
use ghostex_gx_core::{
    hidden_items_from_storage, ConnectionUpdate, Core, Event, MachineId, SessionSortMode,
    SidebarHiddenItems, SidebarInputs, SidebarSettings, SidebarViewModel, HIDDEN_ITEMS_STORAGE_KEY,
};
use serde_json::Value;

/// One computer's sidebar and its server id.
pub struct ComputerSidebar {
    pub server_id: String,
    pub snapshot: PresentationSnapshot,
}

/// The list of these computers, this one first. `settings` are this computer's, and
/// `client_storage` is the app's file that says what the user hid in Ghostex Classic.
pub fn list_from_sidebars(
    document: &FlowDocument,
    sidebars: Vec<ComputerSidebar>,
    settings: &Value,
    client_storage: &Path,
    now_ms: u64,
) -> FlowList {
    let mut core = Core::new();
    let mut machines: Vec<MachineId> = Vec::with_capacity(sidebars.len());
    for sidebar in sidebars {
        let machine = match machines.is_empty() {
            true => MachineId::Local,
            false => MachineId::Remote(sidebar.server_id.clone()),
        };
        take_in(&mut core, &machine, sidebar, now_ms);
        machines.push(machine);
    }
    let list_inputs = list_inputs(settings, client_storage);
    let views: Vec<(MachineId, SidebarViewModel)> = machines
        .into_iter()
        .map(|machine| {
            let mut model = SidebarViewModel::default();
            let inputs = unified_lane_inputs(&list_inputs, &machine);
            model.update(&core, &inputs, &Default::default(), now_ms);
            (machine, model)
        })
        .collect();
    flow_list(
        core.presentation(),
        &list_inputs,
        views
            .iter()
            .map(|(machine, model)| (machine, model.view(), None)),
        document,
        &Default::default(),
        // The lanes of 14.2.0 and older hold every copy of a repository.
        FlowCopies::Together,
        now_ms,
    )
}

fn take_in(core: &mut Core, machine: &MachineId, sidebar: ComputerSidebar, now_ms: u64) {
    let ComputerSidebar {
        server_id,
        mut snapshot,
    } = sidebar;
    // A window of the app shows one workspace at a time, this list shows every project.
    snapshot.sidebar_workspaces = None;
    core.handle_batch(
        [
            Event::SnapshotRead {
                machine: machine.clone(),
                server_id,
                snapshot: Box::new(snapshot),
            },
            Event::Connection {
                machine: machine.clone(),
                update: ConnectionUpdate::Live,
            },
        ],
        now_ms,
    );
}

/// The app's own settings, and what the user hid in Ghostex Classic.
fn list_inputs(settings: &Value, client_storage: &Path) -> SidebarInputs {
    let mut inputs = SidebarInputs::default();
    inputs.settings = SidebarSettings::from_settings_json(settings, SessionSortMode::LastActivity);
    inputs.host.merge_machines = !inputs.settings.separate_by_machine;
    inputs.ui.hidden_items = hidden_items(client_storage);
    inputs
}

fn hidden_items(client_storage: &Path) -> SidebarHiddenItems {
    let stored: Option<String> =
        crate::session_chat_status_line::open_client_storage(client_storage).and_then(|storage| {
            storage
                .query_row(
                    "SELECT value FROM preferences WHERE key = ?1",
                    [HIDDEN_ITEMS_STORAGE_KEY],
                    |row| row.get(0),
                )
                .ok()
        });
    hidden_items_from_storage(stored.as_deref())
}
