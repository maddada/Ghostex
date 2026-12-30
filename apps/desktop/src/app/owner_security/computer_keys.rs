//! Which pairing is which of the user's computers. A connected computer proves which key it pairs
//! with (packages/pair-route/src/computer_key.rs), and this app keeps that with the saved entry it
//! was connected through (re_added.rs), also after the entry is removed.
//!
//! CDXC:Security 2026-12-29 WHY: by entry and not by server id, because an id is neither unique (there
//! are a few hundred, so two honest computers can share one) nor safe to believe (a computer says
//! its own). Remove ends access and the list hides a pairing that belongs to a row, so whatever is
//! not certain counts as nobody's: it keeps its own row and its own Remove.
use super::re_added::{all_keys, configured_machine_ids};

#[derive(Clone, Debug)]
struct Proof {
    machine: String,
    server: String,
    keys: Vec<String>,
    /// Still in Settings > Devices.
    saved: bool,
}

impl Proof {
    /// They proved the same key: one computer, saved twice.
    fn same_as(&self, other: &Self) -> bool {
        self.keys.iter().any(|key| other.keys.contains(key))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ComputerKeys(Vec<Proof>);

impl ComputerKeys {
    pub(crate) fn now() -> Self {
        let saved = configured_machine_ids();
        let proof = |(machine, server, keys): (String, String, Vec<String>)| Proof {
            // While the settings aren't read, any entry may still be there.
            saved: saved.as_ref().is_none_or(|ids| ids.contains(&machine)),
            machine,
            server,
            keys,
        };
        Self(all_keys().into_iter().map(proof).collect())
    }

    pub(crate) fn has_proved(&self, machine: &str) -> bool {
        self.0
            .iter()
            .any(|one| one.machine == machine && !one.keys.is_empty())
    }

    /// It proved a key that no other saved entry has, so removing `machine` ends that key's pairing.
    pub(crate) fn has_own_key(&self, machine: &str) -> bool {
        let others = |one: &Proof| one.saved && one.machine != machine;
        let mine = self.0.iter().filter(|one| one.machine == machine);
        mine.flat_map(|one| &one.keys)
            .any(|key| !self.with(key).any(others) && !self.copied(key))
    }

    pub(crate) fn proved(&self, machine: &str, key: &str) -> bool {
        self.with(key).any(|one| one.machine == machine)
    }

    /// No computer proved to have `key`, and nothing else tells whose pairing it is.
    pub(crate) fn nobodys(&self, key: Option<&str>, pinned: Option<&str>) -> bool {
        let proved = key.is_some_and(|key| self.with(key).next().is_some());
        !proved && self.server_of(key, pinned).is_none()
    }

    fn with<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Proof> {
        let has = move |one: &&Proof| one.keys.iter().any(|known| known == key);
        self.0.iter().filter(has)
    }

    /// Computers with different ids have `key`: copies of one disk.
    pub(crate) fn copied(&self, key: &str) -> bool {
        let mut servers = self.with(key).map(|one| &one.server);
        servers
            .next()
            .is_some_and(|first| servers.any(|server| server != first))
    }

    /// Two computers may have the id `server`: they have keys of their own, or both are saved and
    /// nothing shows them to be one.
    fn shared(&self, server: &str) -> bool {
        let with_id: Vec<&Proof> = (self.0.iter()).filter(|one| one.server == server).collect();
        with_id.iter().enumerate().any(|(n, one)| {
            with_id[n + 1..].iter().any(|other| {
                let both_proved = !one.keys.is_empty() && !other.keys.is_empty();
                (both_proved || (one.saved && other.saved)) && !one.same_as(other)
            })
        })
    }

    /// Another saved entry has the id `server` and isn't known to be the same computer as `machine`.
    pub(crate) fn has_twin(&self, machine: &str, server: &str) -> bool {
        let mine = self.0.iter().find(|one| one.machine == machine);
        self.0.iter().any(|one| {
            let other = one.saved && one.server == server && one.machine != machine;
            other && !mine.is_some_and(|mine| mine.same_as(one))
        })
    }

    /// The server of the computer that pairs with `key`, else the one it is `pinned` to, where only
    /// one computer has that id.
    pub(crate) fn server_of<'a>(
        &'a self,
        key: Option<&'a str>,
        pinned: Option<&'a str>,
    ) -> Option<&'a str> {
        let proved = key.and_then(|key| self.with(key).next().map(|one| (key, one)));
        match proved {
            Some((key, one)) => (!self.copied(key)).then_some(one.server.as_str()),
            None => pinned,
        }
        .filter(|server| !server.is_empty() && !self.shared(server))
    }

    /// Whether the pairing with `key`, or `pinned` to a server, is the computer saved as `machine`,
    /// or the one with the id `server`. With both, it is the whole computer, however often it is
    /// saved; with `machine` alone, one that another saved entry has too is not only its own.
    pub(crate) fn is(
        &self,
        key: Option<&str>,
        pinned: Option<&str>,
        machine: Option<&str>,
        server: Option<&str>,
    ) -> bool {
        let by_server = || server.is_some() && self.server_of(key, pinned) == server;
        let Some(key) = key.filter(|key| self.with(key).next().is_some()) else {
            return by_server();
        };
        if self.copied(key) {
            return false;
        }
        let Some(machine) = machine else {
            return by_server();
        };
        let another = self
            .with(key)
            .any(|one| one.saved && one.machine != machine);
        match self.proved(machine, key) {
            true => server.is_some() || !another,
            // It was proved through an entry that is gone: the same computer, added again.
            false => !another && by_server(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(entries: &[(&str, &str, &[&str], bool)]) -> ComputerKeys {
        let proof = |(machine, server, keys, saved): &(&str, &str, &[&str], bool)| Proof {
            machine: (*machine).to_owned(),
            server: (*server).to_owned(),
            keys: keys.iter().map(|key| (*key).to_owned()).collect(),
            saved: *saved,
        };
        ComputerKeys(entries.iter().map(proof).collect())
    }

    /// Remove ends what this calls the computer's own, so it may never be another one's.
    #[test]
    fn a_pairing_is_only_ever_the_computer_that_proved_it() {
        let keys = known(&[
            ("mac", "S1", &["mac-old", "mac-key"], true),
            ("pc", "S2", &["pc-key"], true),
            ("older", "S3", &[], true),
        ]);
        let is = |key, pin, machine, server| keys.is(key, pin, machine, server);
        assert!(is(Some("mac-key"), None, Some("mac"), Some("S1")));
        assert!(keys.has_own_key("mac") && !keys.has_own_key("older"));
        // A key it made anew since.
        assert!(is(Some("mac-old"), None, Some("mac"), Some("S1")));
        assert!(!is(Some("pc-key"), None, Some("mac"), Some("S1")));
        // Pinned to one, but another one proved it.
        assert!(!is(Some("pc-key"), Some("S1"), Some("mac"), Some("S1")));
        assert!(is(None, Some("S1"), Some("mac"), Some("S1")));
        // One that proved nothing, and a pairing nobody proved.
        assert!(!is(Some("other"), None, Some("older"), Some("S3")));
        assert!(!is(None, None, None, None));
        assert!(!is(Some("mac-key"), None, None, None));
    }

    #[test]
    fn computers_with_one_id_or_one_key_are_never_taken_for_each_other() {
        // Two computers with the same id.
        let keys = known(&[("x", "S8", &["x-key"], true), ("y", "S8", &["y-key"], true)]);
        assert!(keys.is(Some("x-key"), None, Some("x"), None));
        assert!(!keys.is(Some("y-key"), None, Some("x"), Some("S8")));
        assert!(!keys.is(None, Some("S8"), Some("x"), Some("S8")));
        assert_eq!(keys.server_of(Some("x-key"), None), None);
        // Both saved, and one of them never proved a key.
        let one = known(&[("x", "S8", &[], true), ("y", "S8", &["y-key"], true)]);
        assert!(one.nobodys(None, Some("S8")) && one.has_twin("y", "S8"));
        // One that proves another key than it was let in with is named, not taken for proved.
        assert!(keys.nobodys(Some("z-key"), None) && !keys.nobodys(Some("x-key"), None));
        // Copies of one disk, one of them removed.
        let keys = known(&[("x", "S1", &["same"], false), ("y", "S2", &["same"], true)]);
        assert!(!keys.is(Some("same"), None, Some("y"), Some("S2")));
        assert_eq!(keys.server_of(Some("same"), Some("S2")), None);
    }

    #[test]
    fn a_computer_saved_twice_keeps_its_pairing_until_it_is_removed_itself() {
        let twice = known(&[("a", "S1", &["key"], true), ("b", "S1", &["key"], true)]);
        assert!(!twice.is(Some("key"), None, Some("a"), None));
        assert!(!twice.has_own_key("a"));
        assert!(twice.is(Some("key"), None, Some("a"), Some("S1")));
        assert!(!twice.has_twin("a", "S1") && twice.server_of(Some("key"), None) == Some("S1"));
        // Added again: the entry that proved it is gone.
        let again = known(&[("old", "S1", &["key"], false), ("new", "S1", &[], true)]);
        assert!(again.is(Some("key"), None, Some("new"), Some("S1")));
    }
}
