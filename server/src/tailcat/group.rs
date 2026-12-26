//! The helper of the user's own computers' door (connected_computers/mesh/doors.rs): Easy Connect
//! between them while Tailscale is off or missing on one.
//!
//! It isn't the Easy Connect phones use: a key and address of its own, one port (the computers'
//! own link, on this computer's loopback), and a list that holds only the computers of the group.
//! Turning Easy Connect on or off for phones doesn't touch it, and the other way round.
//! SEE-ALSO: CDXC:RemotePairing 2026-12-26 DECISION in packages/pair-route/src/easy.rs.
use super::{keys::make_tailcat_key_file, supervisor::*};
use crate::{paths::GxserverPaths, remote_access::computer_link_keys::make_client_key};
use anyhow::{Context, Result};
use ghostex_pair_route::easy::DIAL_KEYS;
use std::path::{Path, PathBuf};

/// What this computer's door and its way to the others' doors are made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupHelper {
    pub(crate) binary: PathBuf,
    key_file: PathBuf,
    pub(crate) address: String,
    /// The keys this computer dials with: the file, and the public half the others let in.
    pub(crate) dial: Vec<(PathBuf, String)>,
}

pub(crate) fn group_dir(paths: &GxserverPaths) -> PathBuf {
    paths.tailcat_dir.join("group")
}

/// Makes the keys that are missing. The address belongs to the relay picked in Settings, so
/// another relay means another key.
pub(crate) fn group_helper(paths: &GxserverPaths, binary: PathBuf) -> Result<GroupHelper> {
    let relay = relay_host(paths);
    let dir = group_dir(paths);
    let name = relay.as_deref().unwrap_or("public");
    let key_file = dir.join(format!("{name}.private.json"));
    let address_file = dir.join(format!("{name}.address.txt"));
    if !address_file.is_file() {
        // tailcat says the address only when it makes the key.
        let _ = std::fs::remove_file(&key_file);
    }
    if let Some(address) = make_tailcat_key_file(&binary, &key_file, relay.as_deref())? {
        std::fs::write(&address_file, address)?;
    }
    let address = std::fs::read_to_string(&address_file)?.trim().to_owned();
    let dial = (0..DIAL_KEYS)
        .map(|n| {
            let file = dir.join(format!("dial-{n}.private.json"));
            let key = make_client_key(&binary, &file)?;
            Ok((file, key))
        })
        .collect::<Result<_>>()
        .context("make the keys for the other computers")?;
    Ok(GroupHelper {
        binary,
        key_file,
        address,
        dial,
    })
}

pub(crate) fn relay_host(paths: &GxserverPaths) -> Option<String> {
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let repository = super::TailcatRepository::new(&db);
    let state = super::read_tailcat_state_or_default(&repository).ok()?;
    state.relay.relay_host()
}

impl TailcatRuntime {
    /// Runs this computer's door on `port` for `keys` and nobody else, or stops it.
    pub(crate) fn serve_group(&self, door: Option<(&GroupHelper, u16, Vec<String>)>) {
        let _one_at_a_time = self.one_at_a_time();
        match door {
            None => self.stop_lane(TailcatLane::Group, "groupDoorShut"),
            Some((helper, port, mut keys)) => {
                keys.sort();
                keys.dedup();
                self.reconcile_lane(TailcatServeSpec {
                    lane: TailcatLane::Group,
                    addr_file: address_file(&helper.key_file),
                    allowed_client_keys: served_allow_list(keys),
                    binary_path: helper.binary.clone(),
                    key_file: helper.key_file.clone(),
                    ports: vec![port],
                });
            }
        }
    }
}

fn address_file(key_file: &Path) -> PathBuf {
    key_file.with_file_name("running-address.txt")
}
