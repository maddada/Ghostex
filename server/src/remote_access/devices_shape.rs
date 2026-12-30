//! `/api/readDevicesShape`: how many rows the lists of Settings > Devices have, and nothing about
//! whose devices they are. The desktop asks it by itself before those pages were ever opened. Their
//! own reads need the owner's session, whose key a Mac may ask the Keychain for, and start other
//! programs. This one only looks at files and at what gxserver knows already.

use serde_json::{json, Value};

use ghostex_gx_protocol::pairing::is_phone_platform;

use super::repository::RemotePairingRepository;
use crate::connected_computers::mesh;
use crate::remote_screen;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

pub(super) fn devices_shape(state: &AppState) -> anyhow::Result<Value> {
    let paths = &state.paths;
    let db = open_gxserver_database(paths)?;
    let devices = RemotePairingRepository::new(&db).list_devices()?;
    let phones = devices.iter().filter(|d| is_phone_platform(&d.platform));
    let phones = phones.count();
    let links = super::server_link_dialer::list(state);
    let helper = crate::tailcat::resolve_host_tailcat_binary(paths);
    Ok(json!({
        "phones": phones,
        "computersLetIn": devices.len() - phones,
        "links": links["links"].as_array().map(Vec::len),
        "fallsBack": usize::from(mesh::has_others()),
        "helperMissing": usize::from(helper.is_none()),
        // Null while gxserver hasn't looked: a look is a sign-in to this computer that is given up.
        "sshOff": super::ssh_status::known_ssh_access().map(|on| usize::from(!on)),
        "screenAllowed": remote_screen::approvals::list_approved(paths).len(),
        // Null while GhostexScreen wasn't asked, and off macOS.
        "screenPermissionsMissing": remote_screen::permissions_known_missing(),
        "microphoneInstalled": usize::from(remote_screen::mic::installed_on_this_mac()),
    }))
}
