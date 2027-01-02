//! The boxes on disk: `<dir>/<box id>/box.json` and one file per waiting answer, `<arrival ms>-<answer id>`.
//! What is in them is read once at the start; after that the lists in memory say what is there.
//!
//! An answer is on disk before its sender hears that it arrived: the visitor's browser counts on it from then on.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

/// Milliseconds since 1970.
pub type Ms = i64;

pub const DAY: Ms = 24 * 3600 * 1000;
/// How long an answer waits, and how long a box stays without a word from its computer.
pub const KEEP: Ms = 30 * DAY;
/// How old the date of the last word on disk may get before it is written again.
const SEEN_STEP: Ms = 3600 * 1000;

/// What a file takes on disk, however little is in it.
const BLOCK: u64 = 4096;
/// A box's folder and its `box.json`.
const BOX_ROOM: u64 = 2 * BLOCK;

/// What `bytes` of an answer take on disk. The limits count this: a million answers of one byte are
/// 4 GB on the disk of the other relays.
pub fn on_disk(bytes: u64) -> u64 {
    bytes.div_ceil(BLOCK).max(1) * BLOCK
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub answer_bytes: usize,
    pub box_answers: usize,
    pub box_bytes: u64,
    pub boxes: usize,
    pub all_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            answer_bytes: 1024 * 1024,
            box_answers: 50,
            box_bytes: 20 * 1024 * 1024,
            boxes: 20_000,
            all_bytes: 1024 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No such box, or it takes no more answers.
    Closed,
    /// The box has as much as it may hold.
    BoxFull,
    /// The whole store has.
    Full,
    /// The disk said no.
    Disk,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub at: Ms,
    pub bytes: u64,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Kept {
    /// Takes answers until then; none: until it is closed.
    until: Option<Ms>,
    /// The last word from its computer.
    seen: Ms,
}

struct Box_ {
    kept: Kept,
    seen: Ms,
    answers: BTreeMap<String, Answer>,
}

impl Box_ {
    /// On disk, without the box itself.
    fn bytes(&self) -> u64 {
        self.answers
            .values()
            .map(|answer| on_disk(answer.bytes))
            .sum()
    }
}

pub struct Store {
    dir: PathBuf,
    limits: Limits,
    boxes: Mutex<HashMap<String, Box_>>,
    /// Boxes on disk that could not be read at the start. They stay as they are until the next one.
    unread: HashSet<String>,
}

/// 32 bytes in small hex, as a box is named.
pub fn is_box_id(id: &str) -> bool {
    id.len() == 64 && small_hex(id)
}

/// The random id a page gives a visitor's answers.
pub fn is_answer_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

fn small_hex(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn file_name(id: &str, answer: Answer) -> String {
    format!("{}-{id}", answer.at)
}

impl Store {
    /// Reads what is there.
    pub fn open(dir: &Path, limits: Limits) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let (mut boxes, mut unread) = (HashMap::new(), HashSet::new());
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let Some(id) = name_of(&path).filter(|id| is_box_id(id)) else {
                continue;
            };
            match read_box(&path) {
                Ok(Some(one)) => {
                    boxes.insert(id, one);
                }
                Ok(None) => {}
                // One bad file must not keep every other box away.
                Err(error) => {
                    eprintln!("a box could not be read and is left as it is: {error}");
                    unread.insert(id);
                }
            }
        }
        Ok(Store {
            dir: dir.to_path_buf(),
            limits,
            boxes: Mutex::new(boxes),
            unread,
        })
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Box_>> {
        self.boxes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn holds(&self, id: &str) -> bool {
        self.lock().contains_key(id)
    }

    /// Makes the box, or changes until when it takes answers.
    pub fn open_box(&self, id: &str, until: Option<Ms>, now: Ms) -> Result<(), Refusal> {
        if self.unread.contains(id) {
            return Err(Refusal::Disk);
        }
        let mut boxes = self.lock();
        // The last quarter is for the boxes that are there already.
        if !boxes.contains_key(id)
            && (boxes.len() >= self.limits.boxes
                || all_bytes(&boxes) + BOX_ROOM > self.limits.all_bytes / 4 * 3)
        {
            return Err(Refusal::Full);
        }
        let kept = Kept { until, seen: now };
        self.write_kept(id, kept).map_err(|_| Refusal::Disk)?;
        let one = boxes.entry(id.to_string()).or_insert_with(|| Box_ {
            kept,
            seen: now,
            answers: BTreeMap::new(),
        });
        (one.kept, one.seen) = (kept, now);
        Ok(())
    }

    fn write_kept(&self, id: &str, kept: Kept) -> io::Result<()> {
        let dir = self.dir.join(id);
        fs::create_dir_all(&dir)?;
        write(&dir, "box.json", &serde_json::to_vec(&kept)?)
    }

    /// Whether `add` would take `bytes` more now, asked before the body is read.
    pub fn room(&self, id: &str, bytes: u64, now: Ms) -> Result<(), Refusal> {
        let boxes = self.lock();
        self.room_in(&boxes, id, bytes, now)
    }

    fn room_in(
        &self,
        boxes: &HashMap<String, Box_>,
        id: &str,
        bytes: u64,
        now: Ms,
    ) -> Result<(), Refusal> {
        if self.unread.contains(id) {
            return Err(Refusal::Disk);
        }
        let one = boxes
            .get(id)
            .filter(|one| one.kept.until.is_none_or(|until| now < until))
            .ok_or(Refusal::Closed)?;
        let bytes = on_disk(bytes);
        if one.answers.len() >= self.limits.box_answers
            || one.bytes() + bytes > self.limits.box_bytes
        {
            return Err(Refusal::BoxFull);
        }
        if all_bytes(boxes) + bytes > self.limits.all_bytes {
            return Err(Refusal::Full);
        }
        Ok(())
    }

    /// Keeps an answer. One that is there already stays as it is: the sender only didn't hear so.
    pub fn add(&self, id: &str, answer_id: &str, sealed: &[u8], now: Ms) -> Result<(), Refusal> {
        let mut boxes = self.lock();
        if boxes
            .get(id)
            .is_some_and(|one| one.answers.contains_key(answer_id))
        {
            return Ok(());
        }
        let bytes = sealed.len() as u64;
        self.room_in(&boxes, id, bytes, now)?;
        let answer = Answer { at: now, bytes };
        write(&self.dir.join(id), &file_name(answer_id, answer), sealed)
            .map_err(|_| Refusal::Disk)?;
        if let Some(one) = boxes.get_mut(id) {
            one.answers.insert(answer_id.to_string(), answer);
        }
        Ok(())
    }

    /// The waiting answers, oldest first; its computer is asking, so the box stays.
    pub fn list(&self, id: &str, now: Ms) -> Result<Vec<(String, Answer)>, Refusal> {
        if self.unread.contains(id) {
            return Err(Refusal::Disk);
        }
        let mut boxes = self.lock();
        let one = boxes.get_mut(id).ok_or(Refusal::Closed)?;
        one.seen = now;
        if now - one.kept.seen >= SEEN_STEP {
            let kept = Kept {
                seen: now,
                ..one.kept
            };
            if self.write_kept(id, kept).is_ok() {
                one.kept = kept;
            }
        }
        let mut all: Vec<_> = one
            .answers
            .iter()
            .map(|(id, answer)| (id.clone(), *answer))
            .collect();
        all.sort_by_key(|(_, answer)| answer.at);
        Ok(all)
    }

    /// `None` only when it really isn't there: its computer goes on without it then.
    pub fn read(&self, id: &str, answer_id: &str) -> Result<Option<Vec<u8>>, Refusal> {
        if self.unread.contains(id) {
            return Err(Refusal::Disk);
        }
        let mut boxes = self.lock();
        let Some(one) = boxes.get_mut(id) else {
            return Ok(None);
        };
        let Some(answer) = one.answers.get(answer_id).copied() else {
            return Ok(None);
        };
        match fs::read(self.dir.join(id).join(file_name(answer_id, answer))) {
            Ok(sealed) => Ok(Some(sealed)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                one.answers.remove(answer_id);
                Ok(None)
            }
            Err(_) => Err(Refusal::Disk),
        }
    }

    /// Whether it is gone now.
    pub fn remove(&self, id: &str, answer_id: &str) -> bool {
        let mut boxes = self.lock();
        let Some(one) = boxes.get_mut(id) else {
            return true;
        };
        let Some(answer) = one.answers.get(answer_id).copied() else {
            return true;
        };
        let gone = is_gone(fs::remove_file(
            self.dir.join(id).join(file_name(answer_id, answer)),
        ));
        if gone {
            one.answers.remove(answer_id);
        }
        gone
    }

    /// Deletes the box with everything in it.
    pub fn close(&self, id: &str) -> bool {
        self.close_in(&mut self.lock(), id)
    }

    fn close_in(&self, boxes: &mut HashMap<String, Box_>, id: &str) -> bool {
        if !boxes.contains_key(id) {
            return !self.unread.contains(id);
        }
        let gone = is_gone(fs::remove_dir_all(self.dir.join(id)));
        if gone {
            boxes.remove(id);
        }
        gone
    }

    /// Deletes what waited too long.
    pub fn prune(&self, now: Ms) {
        let mut boxes = self.lock();
        let left: Vec<String> = boxes
            .iter()
            .filter(|(_, one)| now - one.seen >= KEEP)
            .map(|(id, _)| id.clone())
            .collect();
        for id in left {
            self.close_in(&mut boxes, &id);
        }
        for (id, one) in boxes.iter_mut() {
            one.answers.retain(|answer_id, answer| {
                now - answer.at < KEEP
                    || !is_gone(fs::remove_file(
                        self.dir.join(id).join(file_name(answer_id, *answer)),
                    ))
            });
        }
    }

    /// Boxes, answers and what they take on disk.
    pub fn counts(&self) -> (usize, usize, u64) {
        let boxes = self.lock();
        (
            boxes.len(),
            boxes.values().map(|one| one.answers.len()).sum(),
            all_bytes(&boxes),
        )
    }
}

/// A box from its folder; none if it had no readable date, which is deleted: it was never finished. A
/// half-written answer is dropped too: its sender was never told it arrived.
fn read_box(path: &Path) -> io::Result<Option<Box_>> {
    let kept = match fs::read(path.join("box.json")) {
        Ok(bytes) => serde_json::from_slice::<Kept>(&bytes).ok(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let Some(kept) = kept else {
        fs::remove_dir_all(path)?;
        return Ok(None);
    };
    let mut answers = BTreeMap::new();
    for file in fs::read_dir(path)? {
        let file = file?;
        let name = name_of(&file.path()).unwrap_or_default();
        if name == "box.json" {
            continue;
        }
        let known = name.split_once('-').and_then(|(at, id)| {
            Some((
                at.parse::<Ms>().ok()?,
                is_answer_id(id).then(|| id.to_string())?,
            ))
        });
        match known {
            Some((at, id)) => {
                let bytes = file.metadata()?.len();
                answers.insert(id, Answer { at, bytes });
            }
            None => fs::remove_file(file.path())?,
        }
    }
    Ok(Some(Box_ {
        kept,
        seen: kept.seen,
        answers,
    }))
}

fn all_bytes(boxes: &HashMap<String, Box_>) -> u64 {
    boxes.values().map(|one| BOX_ROOM + one.bytes()).sum()
}

fn is_gone(removed: io::Result<()>) -> bool {
    match removed {
        Ok(()) => true,
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

fn name_of(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_str()?.to_string())
}

/// On disk once this returns.
fn write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let temp = dir.join("new");
    let written = fs::File::create(&temp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, dir.join(name)))
        .and_then(|()| fs::File::open(dir)?.sync_all());
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "00000000-0000-4000-8000-000000000001";
    const TWO: &str = "00000000-0000-4000-8000-000000000002";

    fn id(n: u8) -> String {
        hex::encode([n; 32])
    }

    fn store(limits: Limits) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), limits).unwrap();
        (dir, store)
    }

    #[test]
    fn an_answer_waits_through_a_restart_until_it_is_collected() {
        let (dir, store) = store(Limits::default());
        store.open_box(&id(1), None, 10).unwrap();
        store.add(&id(1), ONE, b"sealed", 20).unwrap();
        store.add(&id(1), ONE, b"other", 30).unwrap();
        // Cut off while it was written.
        fs::write(dir.path().join(id(1)).join("new"), b"half").unwrap();
        let store = Store::open(dir.path(), Limits::default()).unwrap();
        assert_eq!(
            store.list(&id(1), 40).unwrap(),
            [(ONE.to_string(), Answer { at: 20, bytes: 6 })]
        );
        assert_eq!(store.read(&id(1), ONE), Ok(Some(b"sealed".to_vec())));
        assert!(store.remove(&id(1), ONE));
        let store = Store::open(dir.path(), Limits::default()).unwrap();
        assert_eq!(store.counts(), (1, 0, BOX_ROOM));
    }

    #[test]
    fn a_closed_or_over_box_takes_nothing_and_leaves_nothing() {
        let (dir, store) = store(Limits::default());
        assert_eq!(store.add(&id(1), ONE, b"x", 5), Err(Refusal::Closed));
        store.open_box(&id(1), Some(100), 10).unwrap();
        store.add(&id(1), ONE, b"x", 99).unwrap();
        assert_eq!(store.add(&id(1), TWO, b"x", 100), Err(Refusal::Closed));
        // What came in time can still be collected.
        assert_eq!(store.list(&id(1), 200).unwrap().len(), 1);
        assert!(store.close(&id(1)));
        assert_eq!(store.list(&id(1), 201), Err(Refusal::Closed));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_box_and_the_whole_store_have_an_end() {
        let small = Limits {
            box_answers: 2,
            box_bytes: 3 * BLOCK,
            all_bytes: 8 * BLOCK,
            boxes: 2,
            ..Limits::default()
        };
        let (_dir, store) = store(small);
        store.open_box(&id(1), None, 0).unwrap();
        store.open_box(&id(2), None, 0).unwrap();
        assert_eq!(store.open_box(&id(3), None, 0), Err(Refusal::Full));
        store.open_box(&id(2), Some(50), 1).unwrap();
        let blocks = |count: u64| vec![0; (count * BLOCK) as usize];
        assert_eq!(store.add(&id(1), ONE, &blocks(4), 1), Err(Refusal::BoxFull));
        // One byte takes as much room as a whole block.
        store.add(&id(1), ONE, b"x", 1).unwrap();
        assert_eq!(store.counts().2, 2 * BOX_ROOM + BLOCK);
        store.add(&id(1), TWO, b"x", 1).unwrap();
        assert_eq!(store.room(&id(1), 1, 1), Err(Refusal::BoxFull));
        assert_eq!(store.add(&id(2), ONE, &blocks(3), 1), Err(Refusal::Full));
        store.add(&id(2), ONE, &blocks(2), 1).unwrap();
        assert_eq!(store.room(&id(2), 1, 1), Err(Refusal::Full));
        assert!(store.close(&id(1)));
        // The room a box itself takes counts as well, and the last quarter is not for new boxes.
        store.open_box(&id(3), None, 1).unwrap();
        assert_eq!(store.counts(), (2, 1, 2 * BOX_ROOM + 2 * BLOCK));
        assert!(store.close(&id(3)));
        store.add(&id(2), TWO, b"x", 1).unwrap();
        assert_eq!(store.open_box(&id(3), None, 1), Err(Refusal::Full));
        store.open_box(&id(2), None, 1).unwrap();
    }

    #[test]
    fn nothing_stays_longer_than_thirty_days() {
        let (dir, store) = store(Limits::default());
        store.open_box(&id(1), None, 0).unwrap();
        store.open_box(&id(2), None, 0).unwrap();
        store.add(&id(1), ONE, b"x", 5).unwrap();
        store.add(&id(1), TWO, b"x", DAY).unwrap();
        store.list(&id(1), KEEP - 1).unwrap();
        store.prune(KEEP + 5);
        assert_eq!(store.counts(), (1, 1, BOX_ROOM + BLOCK));
        store.prune(2 * KEEP);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn what_can_not_be_read_now_is_not_thrown_away() {
        let (dir, store) = store(Limits::default());
        for n in [1, 2] {
            store.open_box(&id(n), None, 10).unwrap();
            store.add(&id(n), ONE, b"sealed", 20).unwrap();
        }
        // Reading a folder as a file fails, like a bad disk.
        let answer = dir.path().join(id(1)).join(format!("20-{ONE}"));
        fs::remove_file(&answer).unwrap();
        fs::create_dir(&answer).unwrap();
        assert_eq!(store.read(&id(1), ONE), Err(Refusal::Disk));
        assert_eq!(store.list(&id(1), 30).unwrap().len(), 1);
        fs::remove_dir(&answer).unwrap();
        assert_eq!(store.read(&id(1), ONE), Ok(None));
        assert!(store.list(&id(1), 30).unwrap().is_empty());

        let kept = dir.path().join(id(1)).join("box.json");
        fs::remove_file(&kept).unwrap();
        fs::create_dir(&kept).unwrap();
        let store = Store::open(dir.path(), Limits::default()).unwrap();
        // The other box is there; this one is neither gone nor made anew.
        assert_eq!(store.read(&id(2), ONE), Ok(Some(b"sealed".to_vec())));
        assert_eq!(store.list(&id(1), 40), Err(Refusal::Disk));
        assert_eq!(store.open_box(&id(1), None, 40), Err(Refusal::Disk));
        assert!(!store.close(&id(1)) && kept.exists());
        fs::remove_dir(&kept).unwrap();
        fs::write(&kept, b"{").unwrap();
        let store = Store::open(dir.path(), Limits::default()).unwrap();
        assert_eq!(store.counts().0, 1);
        assert_eq!(store.list(&id(1), 50), Err(Refusal::Closed));
    }

    #[test]
    fn a_name_can_not_leave_the_folder() {
        for bad in [
            "",
            "..",
            "../../etc/passwd",
            &"A".repeat(64),
            &"z".repeat(64),
        ] {
            assert!(!is_box_id(bad), "{bad}");
            assert!(!is_answer_id(bad), "{bad}");
        }
        assert!(is_box_id(&id(7)) && is_answer_id(ONE));
    }
}
