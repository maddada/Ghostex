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

/// A key this computer's door can run with, and the address that belongs to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupKey {
    pub(crate) key_file: PathBuf,
    pub(crate) address: String,
}

/// What this computer's door and its way to the others' doors are made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupHelper {
    pub(crate) binary: PathBuf,
    pub(crate) door: GroupKey,
    /// The keys this computer dials with: the file, and the public half the others let in.
    pub(crate) dial: Vec<(PathBuf, String)>,
}

pub(crate) fn group_dir(paths: &GxserverPaths) -> PathBuf {
    paths.tailcat_dir.join("group")
}

/// The door's key on `relay`, or on Tailscale's public relays, made the first time. That second
/// kind looks for the nearest one, so it needs the internet.
pub(crate) fn group_key(
    paths: &GxserverPaths,
    binary: &Path,
    relay: Option<&str>,
) -> Result<GroupKey> {
    let dir = group_dir(paths);
    let name = relay.unwrap_or("public");
    let key_file = dir.join(format!("{name}.private.json"));
    let address_file = dir.join(format!("{name}.address.txt"));
    if !address_file.is_file() {
        // tailcat says the address only when it makes the key.
        let _ = std::fs::remove_file(&key_file);
    }
    if let Some(address) = make_tailcat_key_file(binary, &key_file, relay)? {
        std::fs::write(&address_file, address)?;
    }
    let address = std::fs::read_to_string(&address_file)?.trim().to_owned();
    Ok(GroupKey { key_file, address })
}

/// The key [`group_key`] made before.
pub(crate) fn known_group_key(paths: &GxserverPaths, relay: Option<&str>) -> Option<GroupKey> {
    let name = relay.unwrap_or("public");
    let key_file = group_dir(paths).join(format!("{name}.private.json"));
    let address = std::fs::read_to_string(key_file.with_file_name(format!("{name}.address.txt")));
    let address = address.ok().filter(|_| key_file.is_file())?;
    Some(GroupKey {
        key_file,
        address: address.trim().to_owned(),
    })
}

/// Makes the keys that are missing. The address belongs to the relay picked in Settings, so
/// another relay means another key.
pub(crate) fn group_helper(paths: &GxserverPaths, binary: PathBuf) -> Result<GroupHelper> {
    let door = group_key(paths, &binary, relay_host(paths).as_deref())?;
    let dir = group_dir(paths);
    let dial = (0..DIAL_KEYS)
        .map(|n| {
            let file = dir.join(format!("dial-{n}.private.json"));
            let key = make_client_key(&binary, &file)?;
            Ok((file, key))
        })
        .collect::<Result<_>>()
        .context("make the keys for the other computers")?;
    Ok(GroupHelper { binary, door, dial })
}

pub(crate) fn relay_host(paths: &GxserverPaths) -> Option<String> {
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    let repository = super::TailcatRepository::new(&db);
    let state = super::read_tailcat_state_or_default(&repository).ok()?;
    state.relay.relay_host()
}

impl TailcatRuntime {
    /// Runs this computer's door on `port` for `keys` and nobody else, and a second time with the
    /// key `backup` while there is one. `None` stops both.
    pub(crate) fn serve_group(
        &self,
        door: Option<(&GroupHelper, Option<&GroupKey>, u16, Vec<String>)>,
    ) {
        let _one_at_a_time = self.one_at_a_time();
        let Some((helper, backup, port, mut keys)) = door else {
            self.stop_lane(TailcatLane::Group, "groupDoorShut");
            return self.stop_lane(TailcatLane::GroupBackup, "groupDoorShut");
        };
        keys.sort();
        keys.dedup();
        let allowed = served_allow_list(keys);
        let serve = |lane, key: &GroupKey, running: &str| {
            self.reconcile_lane(TailcatServeSpec {
                lane,
                addr_file: key.key_file.with_file_name(running),
                allowed_client_keys: allowed.clone(),
                binary_path: helper.binary.clone(),
                key_file: key.key_file.clone(),
                ports: vec![port],
            })
        };
        serve(TailcatLane::Group, &helper.door, "running-address.txt");
        match backup {
            Some(key) => serve(TailcatLane::GroupBackup, key, "running-backup.txt"),
            None => self.stop_lane(TailcatLane::GroupBackup, "relayAnswers"),
        }
    }
}
