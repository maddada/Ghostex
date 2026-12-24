//! The lanes with today's chats, read from this computer's gxserver and the connected ones
//! (`flow_lanes/sidebars.rs` works the list out).

use std::collections::BTreeMap;

use ghostex_gx_core::flow_lanes::{FlowDocument, FlowList};
use ghostex_gx_core::protocol::PresentationSnapshot;
use serde_json::{json, Value};

use crate::flow_lanes::{list_from_sidebars, ComputerSidebar};
use crate::ghostex_cli::args::Flags;
use crate::ghostex_cli::computers::{connected_computers, relay_target};
use crate::ghostex_cli::rpc::{
    local_gxserver_server_id, request_gxserver_rpc, resolve_local_gxserver_target, CliError,
    CliResult, Target,
};

pub(super) struct Loaded {
    pub(super) document: FlowDocument,
    pub(super) list: FlowList,
    /// Each computer in the list by its server id.
    pub(super) computers: BTreeMap<String, String>,
    /// The connected computers whose chats are missing, and why.
    pub(super) missing: Vec<String>,
    /// The server ids of the ones among them that are away. One that agents may not reach is not:
    /// its chats stay out of their hands.
    pub(super) away: Vec<String>,
}

/// The saved lanes alone, as this computer's gxserver holds them.
pub(super) fn read_document() -> CliResult<FlowDocument> {
    let local = resolve_local_gxserver_target()?;
    let flags = Flags::default();
    let answer = request_gxserver_rpc(&local, "/api/readFlowLanes", &json!({}), &flags)?;
    Ok(FlowDocument::from_wire(
        answer.get("flowLanes").unwrap_or(&Value::Null),
    ))
}

pub(super) fn load() -> CliResult<Loaded> {
    let document = read_document()?;
    let local = resolve_local_gxserver_target()?;
    let server_id = local_gxserver_server_id()
        .ok_or_else(|| CliError::Other("This computer's Ghostex has no id yet.".to_string()))?;
    let mut computers = BTreeMap::from([(
        server_id.clone(),
        crate::connected_computers::this_computer_name(),
    )]);
    let mut missing = Vec::new();
    let mut away = Vec::new();
    let mut sidebars = vec![ComputerSidebar {
        snapshot: read(&local)?,
        server_id,
    }];

    let (reachable, refused): (Vec<_>, Vec<_>) = connected_computers(&local)
        .into_iter()
        .partition(|computer| computer.agent_access && computer.waiting.is_none());
    missing.extend(
        refused
            .into_iter()
            .map(|computer| format!("{} (Agent access is off)", computer.name)),
    );
    let answers: Vec<CliResult<PresentationSnapshot>> = std::thread::scope(|scope| {
        let asked: Vec<_> = reachable
            .iter()
            .map(|computer| relay_target(&local, &computer.server_id))
            .map(|target| scope.spawn(move || read(&target)))
            .collect();
        asked
            .into_iter()
            .map(|answer| {
                answer
                    .join()
                    .unwrap_or_else(|_| Err(CliError::Other("no answer".to_string())))
            })
            .collect()
    });
    for (computer, answer) in reachable.into_iter().zip(answers) {
        match answer {
            Ok(snapshot) => {
                sidebars.push(ComputerSidebar {
                    server_id: computer.server_id.clone(),
                    snapshot,
                });
                computers.insert(computer.server_id, computer.name);
            }
            Err(_) => {
                missing.push(format!("{} (it did not answer)", computer.name));
                away.push(computer.server_id);
            }
        }
    }
    let settings = crate::ghostex_cli::settings::read_settings_file().unwrap_or_default();
    let list = list_from_sidebars(
        &document,
        sidebars,
        &Value::Object(settings),
        &crate::ghostex_cli::rpc::ghostex_home().join("client-storage.sqlite3"),
        chrono::Utc::now().timestamp_millis().max(0) as u64,
    );
    Ok(Loaded {
        document,
        list,
        computers,
        missing,
        away,
    })
}

/// One computer's sidebar, without its icons.
fn read(target: &Target) -> CliResult<PresentationSnapshot> {
    let mut answer = request_gxserver_rpc(
        target,
        "/api/readPresentationSnapshot",
        &json!({ "iconRefs": true }),
        &Flags::default(),
    )?;
    let snapshot = answer
        .get_mut("snapshot")
        .map(Value::take)
        .unwrap_or_default();
    serde_json::from_value(snapshot)
        .map_err(|error| CliError::Other(format!("The sidebar could not be read: {error}")))
}
