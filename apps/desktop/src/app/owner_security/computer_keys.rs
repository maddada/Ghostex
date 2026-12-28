//! Which key each of the user's computers pairs with, by server id, as that computer proved it while
//! this app was connected to it (packages/pair-route/src/computer_key.rs). Kept, so the list and
//! Remove know a computer's pairing while it is away, and kept with this app's keys, so nothing else
//! on this computer can say that somebody's pairing is a computer of the user's.
use ghostex_owner_keys::{MAX_NOTE, read_note, write_note};
use std::{collections::BTreeMap, sync::Mutex};

const NOTE: &str = "computer-keys";
static WRITES: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ComputerKeys(BTreeMap<String, String>);

impl ComputerKeys {
    /// The key of the computer `server`, unless another one has the same: then neither is told.
    pub(crate) fn key_of(&self, server: &str) -> Option<&str> {
        let key = self.0.get(server)?;
        (self.server_of(key) == Some(server)).then_some(key)
    }

    /// The computer that pairs with `key`.
    pub(crate) fn server_of(&self, key: &str) -> Option<&str> {
        let mut found = self.0.iter().filter(|(_, known)| *known == key);
        let (server, _) = found.next()?;
        found.next().is_none().then_some(server)
    }

    pub(crate) fn knows(&self, server: &str, key: &str) -> bool {
        self.0.get(server).is_some_and(|known| known == key)
    }

    pub(crate) fn has(&self, server: &str) -> bool {
        self.0.contains_key(server)
    }
}

/// Reads the OS key store: never on the main thread.
pub(crate) fn computer_keys() -> Result<ComputerKeys, String> {
    let text = read_note(NOTE).map_err(|error| error.to_string())?;
    // A note that can't be read is as good as none: it fills again from the computers.
    let known = text.and_then(|text| serde_json::from_str(&text).ok());
    Ok(ComputerKeys(known.unwrap_or_default()))
}

/// Notes `(server, key)`; without a key, forgets that computer.
pub(crate) fn note_computer_keys(
    changes: Vec<(String, Option<String>)>,
) -> Result<ComputerKeys, String> {
    let _one = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let before = computer_keys()?;
    let mut keys = before.clone();
    for (server, key) in &changes {
        match key {
            Some(key) => keys.0.insert(server.clone(), key.clone()),
            None => keys.0.remove(server),
        };
    }
    if keys != before {
        let json = |keys: &ComputerKeys| serde_json::to_string(&keys.0).map_err(|e| e.to_string());
        let mut text = json(&keys)?;
        // The key store takes no more: the ones just learned stay.
        while text.len() > MAX_NOTE {
            let new = |server: &String| changes.iter().any(|(changed, _)| changed == server);
            let old = keys.0.keys().find(|server| !new(server)).cloned();
            let Some(old) = old.or_else(|| keys.0.keys().next().cloned()) else {
                break;
            };
            keys.0.remove(&old);
            text = json(&keys)?;
        }
        write_note(NOTE, &text).map_err(|error| error.to_string())?;
    }
    Ok(keys)
}

#[cfg(test)]
impl ComputerKeys {
    pub(crate) fn of(known: &[(&str, &str)]) -> Self {
        let pair = |(server, key): &(&str, &str)| ((*server).to_owned(), (*key).to_owned());
        Self(known.iter().map(pair).collect())
    }
}
