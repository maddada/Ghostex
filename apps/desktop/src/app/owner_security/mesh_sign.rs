//! Signing the mesh's records with this computer's owner key, and what this app remembers about
//! the mesh.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! gxserver keeps the mesh but may not decide it: a program that took it over could show the app
//! anything. So the app checks every record itself, signs only records it wrote for a click
//! (native_sidebar/device_checks/mesh.rs) under the mesh's own signing words, and keeps which
//! mesh is the user's, and which computers they asked for while those were away, with its keys
//! instead of asking gxserver.
//! SEE-ALSO: `Record::signing_payload` in packages/pair-route/src/mesh.rs.
use super::{Transport, owner_key_for};
use ghostex_owner_keys::{DeviceKey, read_note, write_note};
use ghostex_pair_route::mesh::{Bundle, Record, Signed};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Mutex};

/// A computer the user connected or picked. The app finishes that now, or when it connects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Wanted {
    pub(crate) server: String,
    pub(crate) name: String,
    pub(crate) on: bool,
    /// How often it had been removed at the click. A later removal wins over an old wish.
    #[serde(default)]
    pub(crate) removed: usize,
    /// The mesh on the screen at the click, if there was one.
    #[serde(default)]
    pub(crate) mesh: Option<String>,
    /// The user was told that it comes over from a group of its own, and clicked.
    #[serde(default, skip_serializing_if = "is_unset")]
    pub(crate) moves: bool,
    /// The computers the user saw then, by server id. It leaves no other behind unasked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) saw: Vec<String>,
    /// The connecting was started on that computer, and approved in this app.
    #[serde(default, skip_serializing_if = "is_unset")]
    pub(crate) approved: bool,
    /// Its Agent access switch was on the screen at the click.
    #[serde(default, skip_serializing_if = "is_unset")]
    pub(crate) picked: bool,
    /// The saved connection it was chosen for. Nothing else brings it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) machine: Option<String>,
    /// How often it was given a place it didn't take.
    #[serde(default)]
    pub(crate) tries: u8,
    /// When it was wished, so a later click isn't taken for this one.
    #[serde(default)]
    pub(crate) at: u64,
}

fn is_unset(value: &bool) -> bool {
    !value
}

/// How long the app remembers to bring a computer in that doesn't come back.
const WANTED_MS: u64 = 30 * 24 * 60 * 60 * 1000;

impl Wanted {
    /// Whether `other` is the same click, whatever was noted about it since.
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.server == other.server && self.at == other.at
    }

    /// Whether it was a click for the mesh shown now. One without a mesh was for the first one.
    pub(crate) fn is_for(&self, mesh: Option<&str>) -> bool {
        self.mesh.is_none() || self.mesh.as_deref() == mesh
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MeshNote {
    /// The mesh this app started, or the one the user said is theirs.
    #[serde(default)]
    pub(crate) mesh: Option<String>,
    #[serde(default)]
    pub(crate) wanted: Vec<Wanted>,
    /// The main computer the user picked, until every record says so.
    #[serde(default)]
    pub(crate) main: Option<String>,
    /// The mesh that pick was for, if there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) main_in: Option<String>,
    /// The computers the card that opens by itself has shown (device_checks/main_card.rs).
    #[serde(default)]
    pub(crate) asked: Vec<String>,
}

impl MeshNote {
    /// Forgets computers whose time is over, and those whose saved connection is gone.
    pub(crate) fn drop_old(&mut self, now_ms: u64, saved: Option<&HashSet<String>>) {
        self.wanted.retain_mut(|want| {
            // Older versions didn't note when: its time starts now.
            if want.at == 0 {
                want.at = now_ms;
            }
            let gone = (want.machine.as_ref())
                .zip(saved)
                .is_some_and(|(machine, saved)| !saved.contains(machine));
            now_ms.saturating_sub(want.at) < WANTED_MS && !gone
        });
    }

    pub(crate) fn set_main(&mut self, main: Option<String>, mesh: Option<String>) {
        self.main_in = mesh.filter(|_| main.is_some());
        self.main = main;
    }
}

/// Which saved computers this app has seen, and which of those asked to be here by themselves.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedNote {
    #[serde(default)]
    pub(crate) known: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) uninvited: Vec<String>,
}

const NOTE: &str = "mesh";
const SAVED_NOTE: &str = "mesh-saved";
static NOTE_WRITES: Mutex<()> = Mutex::new(());

/// Reads the OS key store, like everything here: never on the main thread.
fn read<N: Default + serde::de::DeserializeOwned>(name: &str) -> Result<N, String> {
    let text = read_note(name).map_err(|error| error.to_string())?;
    text.map_or_else(
        || Ok(N::default()),
        |text| serde_json::from_str(&text).map_err(|error| error.to_string()),
    )
}

pub(crate) fn mesh_note() -> Result<MeshNote, String> {
    read(NOTE)
}

pub(crate) fn change_mesh_note(change: impl FnOnce(&mut MeshNote)) -> Result<MeshNote, String> {
    change_note(NOTE, change)
}

pub(crate) fn change_saved_note(change: impl FnOnce(&mut SavedNote)) -> Result<SavedNote, String> {
    change_note(SAVED_NOTE, change)
}

fn change_note<N>(name: &str, change: impl FnOnce(&mut N)) -> Result<N, String>
where
    N: Clone + Default + PartialEq + Serialize + serde::de::DeserializeOwned,
{
    let _one_at_a_time = NOTE_WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let before: N = read(name)?;
    let mut note = before.clone();
    change(&mut note);
    if note != before {
        let text = serde_json::to_string(&note).map_err(|error| error.to_string())?;
        if text.len() > ghostex_owner_keys::MAX_NOTE {
            return Err(
                "Too many computers are waiting to join. Connect some of them first.".into(),
            );
        }
        write_note(name, &text).map_err(|error| error.to_string())?;
    }
    Ok(note)
}

/// This computer's owner key, for records about its own mesh.
pub(crate) struct MeshSigner(DeviceKey);

impl MeshSigner {
    pub(crate) fn load() -> Result<Self, String> {
        Ok(Self(owner_key_for(&Transport::Local)?))
    }

    /// The public half, as gxserver lists it.
    pub(crate) fn public(&self) -> String {
        self.0.public_key_b64()
    }

    pub(crate) fn sign(&self, records: &[Record]) -> Result<Bundle, String> {
        let sign = |record: &Record| {
            let body = record.body().map_err(|error| error.to_string())?;
            let signature = self
                .0
                .sign_b64(&Record::signing_payload(&body))
                .map_err(|error| error.to_string())?;
            Ok(Signed { body, signature })
        };
        let records = records.iter().map(sign).collect::<Result<_, String>>()?;
        Ok(Bundle { records })
    }
}
