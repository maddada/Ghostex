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
use ghostex_owner_keys::{DeviceKey, MAX_NOTE, read_note, write_note};
use ghostex_pair_route::{
    easy::{Rule, Rules},
    mesh::{Bundle, Record, Signed},
    phones::LetIn,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    sync::{Mutex, MutexGuard},
};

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
    /// The user turned "Fall back to Easy Connect" on for this click.
    #[serde(default, skip_serializing_if = "is_unset")]
    pub(crate) saw_easy: bool,
    /// The off that was on the screen then ([`EasyPick::seen`](crate::app::window::EasyPick)).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) saw_off: Option<u64>,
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
    /// What the user said on "Fall back to Easy Connect" while no group could be told. An off
    /// waits here until one is; an on is only for the group this app starts next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) easy: Option<bool>,
    /// When that was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) easy_at: Option<u64>,
    /// The computers the card that opens by itself has shown (device_checks/main_card.rs).
    #[serde(default)]
    pub(crate) asked: Vec<String>,
    /// How many further notes `wanted` goes on in ([`MeshNote::pages`]).
    #[serde(default, skip_serializing_if = "none")]
    pub(crate) more: usize,
}

fn none(count: &usize) -> bool {
    *count == 0
}

const MAX_PAGES: usize = 8;
const TOO_MANY: &str = "Too many computers are waiting to join. Connect some of them first.";

fn json(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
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

    /// The note as it is kept: a key store takes [`MAX_NOTE`] bytes at a time, and a click on many
    /// computers needs more. The first page is a whole note by itself, for older versions; the
    /// others hold the wishes that didn't fit there.
    fn pages(&self) -> Result<Vec<String>, String> {
        // With room for the number of pages.
        let mut first = Self {
            more: MAX_PAGES,
            ..self.clone()
        };
        let mut left = VecDeque::new();
        while json(&first)?.len() > MAX_NOTE {
            left.push_front(first.wanted.pop().ok_or(TOO_MANY)?);
        }
        let mut more: Vec<Vec<Wanted>> = vec![];
        for want in left {
            let mut page = more.pop().unwrap_or_default();
            page.push(want);
            if json(&page)?.len() > MAX_NOTE {
                let last = page.pop();
                more.push(page);
                page = last.into_iter().collect();
            }
            more.push(page);
        }
        first.more = more.len();
        let mut pages = vec![json(&first)?];
        for page in &more {
            pages.push(json(page)?);
        }
        let fits = pages.len() <= MAX_PAGES && pages.iter().all(|page| page.len() <= MAX_NOTE);
        fits.then_some(pages).ok_or_else(|| TOO_MANY.into())
    }

    /// Puts the pages together again. A wish that was being written when the app ended can be on
    /// two of them: the later click counts. A page that can't be read brings nobody in.
    fn from_pages(mut self, page: impl Fn(usize) -> Option<String>) -> Self {
        for n in 1..=std::mem::take(&mut self.more).min(MAX_PAGES) {
            let wanted = page(n).and_then(|text| serde_json::from_str::<Vec<Wanted>>(&text).ok());
            for want in wanted.unwrap_or_default() {
                match self.wanted.iter_mut().find(|w| w.server == want.server) {
                    Some(known) if known.at >= want.at => {}
                    Some(known) => *known = want,
                    None => self.wanted.push(want),
                }
            }
        }
        self
    }

    pub(crate) fn say_easy(&mut self, on: Option<bool>) {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        (self.easy, self.easy_at) = (on, on.map(|_| now.as_millis() as u64));
    }

    /// The off that waits, by when it was said.
    pub(crate) fn easy_off(&self) -> Option<u64> {
        (self.easy == Some(false)).then(|| self.easy_at.unwrap_or_default())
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

fn page_name(n: usize) -> String {
    format!("{NOTE}-{n}")
}

fn read_mesh_note() -> Result<MeshNote, String> {
    let first: MeshNote = read(NOTE)?;
    Ok(first.from_pages(|n| read_note(&page_name(n)).ok().flatten()))
}

fn one_at_a_time() -> MutexGuard<'static, ()> {
    NOTE_WRITES.lock().unwrap_or_else(|e| e.into_inner())
}

fn write(name: &str, text: &str) -> Result<(), String> {
    write_note(name, text).map_err(|error| error.to_string())
}

pub(crate) fn mesh_note() -> Result<MeshNote, String> {
    let _one = one_at_a_time();
    read_mesh_note()
}

pub(crate) fn change_mesh_note(change: impl FnOnce(&mut MeshNote)) -> Result<MeshNote, String> {
    let _one = one_at_a_time();
    let before = read_mesh_note()?;
    let mut note = before.clone();
    change(&mut note);
    if note != before {
        // The first page names the others, so it comes last.
        for (n, page) in note.pages()?.iter().enumerate().rev() {
            match n {
                0 => write(NOTE, page)?,
                n => write(&page_name(n), page)?,
            }
        }
    }
    Ok(note)
}

pub(crate) fn change_saved_note(change: impl FnOnce(&mut SavedNote)) -> Result<SavedNote, String> {
    let _one = one_at_a_time();
    let before: SavedNote = read(SAVED_NOTE)?;
    let mut note = before.clone();
    change(&mut note);
    if note != before {
        let text = json(&note)?;
        if text.len() > MAX_NOTE {
            return Err(TOO_MANY.into());
        }
        write(SAVED_NOTE, &text)?;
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

    fn signed(&self, body: String, payload: &[u8]) -> Result<Signed, String> {
        let signature = self
            .0
            .sign_b64(payload)
            .map_err(|error| error.to_string())?;
        Ok(Signed { body, signature })
    }

    /// The rule for a click on "Fall back to Easy Connect".
    pub(crate) fn sign_rule(&self, rule: &Rule) -> Result<Rules, String> {
        let body = rule.body().map_err(|error| error.to_string())?;
        let payload = Rule::signing_payload(&body);
        self.signed(body, &payload).map(Rules::one)
    }

    /// That a phone may use all of the computers.
    pub(crate) fn sign_let_in(&self, let_in: &LetIn) -> Result<Signed, String> {
        let body = let_in.body().map_err(|error| error.to_string())?;
        let payload = LetIn::signing_payload(&body);
        self.signed(body, &payload)
    }

    pub(crate) fn sign(&self, records: &[Record]) -> Result<Bundle, String> {
        let sign = |record: &Record| {
            let body = record.body().map_err(|error| error.to_string())?;
            let payload = Record::signing_payload(&body);
            self.signed(body, &payload)
        };
        let records = records.iter().map(sign).collect::<Result<_, String>>()?;
        Ok(Bundle { records })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_a_full_group_is_remembered() {
        let servers: Vec<String> = (0..40).map(|n| format!("S{n:02}")).collect();
        let wish = |server: &String| Wanted {
            server: server.clone(),
            name: "A computer with quite a long name of its own".into(),
            mesh: Some("m".repeat(64)),
            machine: Some("remote-0123456789abcdef".into()),
            moves: true,
            saw: servers.clone(),
            at: 1_766_700_000_000,
            ..Default::default()
        };
        let note = MeshNote {
            mesh: Some("m".repeat(64)),
            wanted: servers.iter().take(15).map(wish).collect(),
            main: Some("S03".into()),
            asked: servers.iter().take(32).cloned().collect(),
            ..Default::default()
        };
        let pages = note.pages().unwrap();
        assert!(pages.len() > 1 && pages.iter().all(|page| page.len() <= MAX_NOTE));
        let first: MeshNote = serde_json::from_str(&pages[0]).unwrap();
        assert_eq!(first.from_pages(|n| pages.get(n).cloned()), note);
        // A few stay in the one note there was before.
        let few = MeshNote {
            wanted: note.wanted[..2].to_vec(),
            ..note
        };
        assert_eq!(few.pages().unwrap(), [json(&few).unwrap()]);
    }
}
