//! The user's no to computers: on the card "Pick your main computer" (main_card.rs) an unticked
//! row or the card closed by the user, and a computer they remove (removal.rs). This is the one
//! place that ends what was wished for them.
use super::mesh::now_ms;
use crate::app::owner_security::mesh_sign::{MeshNote, Wanted, change_mesh_note};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::Instant,
};

/// When the user last said no. What was asked for before that isn't noted any more, however long
/// it took to get there.
#[derive(Default)]
struct Noes {
    /// By server id.
    computers: HashMap<String, Instant>,
    /// By the id of its saved entry: one that was never reached has no server id yet.
    machines: HashMap<String, Instant>,
    /// To a main computer, with the whole card.
    main: Option<Instant>,
}

impl Noes {
    fn say(&mut self, no: &No, at: Instant) {
        for server in &no.computers {
            self.computers.insert(server.clone(), at);
        }
        for machine in &no.machines {
            self.machines.insert(machine.clone(), at);
        }
        if no.main {
            self.main = Some(at);
        }
    }

    /// Whether the user said no to this computer after `asked`.
    fn since(&self, server: &str, machine: Option<&str>, asked: Instant) -> bool {
        let no = self.computers.get(server).into_iter();
        let mut no = no.chain(machine.and_then(|machine| self.machines.get(machine)));
        no.any(|no| *no >= asked)
    }
}

static NOES: LazyLock<Mutex<Noes>> = LazyLock::new(Default::default);

fn noes() -> std::sync::MutexGuard<'static, Noes> {
    NOES.lock().unwrap_or_else(|e| e.into_inner())
}

/// What one answer on the card says no to.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct No {
    /// By server id.
    computers: Vec<String>,
    /// By the id of the saved entry.
    machines: Vec<String>,
    main: bool,
}

impl No {
    /// The card was closed without its button, or while that was still at work. `main` when it
    /// asked for the main computer.
    pub(super) fn to_all<'a>(rows: impl Iterator<Item = &'a str>, main: bool) -> Self {
        Self {
            computers: rows.map(str::to_owned).collect(),
            machines: vec![],
            main,
        }
    }

    /// The computer behind `server`, saved as `machine`, is being removed.
    pub(super) fn to_removed(server: Option<&str>, machine: Option<&str>) -> Self {
        Self {
            computers: server.into_iter().map(str::to_owned).collect(),
            machines: machine.into_iter().map(str::to_owned).collect(),
            main: false,
        }
    }

    /// The button was pressed, with only `ticked` of `offered`.
    pub(super) fn to_unticked<'a>(
        offered: impl Iterator<Item = &'a str>,
        ticked: &[String],
    ) -> Self {
        let unticked = offered.filter(|server| !ticked.iter().any(|one| one == server));
        Self {
            computers: unticked.map(str::to_owned).collect(),
            machines: vec![],
            main: false,
        }
    }

    /// It counts from now on, also for a click that is still being noted.
    pub(super) fn say(self, cx: &gpui::App) {
        noes().say(&self, Instant::now());
        let before = now_ms();
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = change_mesh_note(|note| self.end(note, before)) {
                    log::warn!("could not end bringing computers in: {error}");
                }
            })
            .detach();
    }

    /// Ends what was wished up to `before`; a later wish is a new click.
    fn end(&self, note: &mut MeshNote, before: u64) {
        let named = |want: &Wanted| {
            let machine = want.machine.as_ref();
            self.computers.contains(&want.server)
                || machine.is_some_and(|machine| self.machines.contains(machine))
        };
        note.wanted.retain(|want| want.at > before || !named(want));
        if self.main {
            note.set_main(None, None);
        }
    }
}

/// Whether the user said no to the computer `server`, saved as `machine`, after `asked`.
pub(super) fn said_no_since(server: &str, machine: &str, asked: Instant) -> bool {
    noes().since(server, Some(machine), asked)
}

fn wish_in(note: &mut MeshNote, want: Wanted, asked: Instant, noes: &Noes) {
    if !noes.since(&want.server, want.machine.as_deref(), asked) {
        note.wanted.retain(|w| w.server != want.server);
        note.wanted.push(want);
    }
}

/// Notes `want`, which the user asked for at `asked`, unless they said no since. Runs while the
/// note is held, and a no is said before it waits for the note, so one of the two always sees the
/// other.
pub(super) fn note_wish(note: &mut MeshNote, want: Wanted, asked: Instant) {
    wish_in(note, want, asked, &noes());
}

/// Notes the main computer picked at `asked`, as [`note_wish`] does.
pub(super) fn note_main(note: &mut MeshNote, main: String, mesh: Option<String>, asked: Instant) {
    if noes().main.is_none_or(|no| no < asked) {
        note.set_main(Some(main), mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn wish(server: &str) -> Wanted {
        Wanted {
            server: server.into(),
            ..Default::default()
        }
    }

    fn servers(note: &MeshNote) -> Vec<&str> {
        note.wanted.iter().map(|w| w.server.as_str()).collect()
    }

    #[test]
    fn a_no_on_the_card_ends_every_wish_for_that_computer() {
        let waiting = || MeshNote {
            wanted: vec![wish("Sa"), wish("Sb"), wish("Selsewhere")],
            main: Some("Sa".into()),
            ..Default::default()
        };
        let card = ["Sa", "Sb"];
        let (before, no_at) = (Instant::now(), Instant::now() + Duration::from_secs(1));
        let after = no_at + Duration::from_secs(1);

        // One row unticked: its older wish ends, the ticked one's stays.
        let mut note = waiting();
        let no = No::to_unticked(card.into_iter(), &["Sa".into()]);
        no.end(&mut note, 5);
        assert_eq!(servers(&note), ["Sa", "Selsewhere"]);
        assert_eq!(note.main.as_deref(), Some("Sa"));

        // The card closed: all of its computers, and the main one picked.
        let mut note = waiting();
        let no = No::to_all(card.into_iter(), true);
        no.end(&mut note, 5);
        assert_eq!((servers(&note), &note.main), (vec!["Selsewhere"], &None));

        // A click that is only noted once the card was closed counts for nothing, a later one does.
        let mut noes = Noes::default();
        noes.say(&no, no_at);
        wish_in(&mut note, wish("Sb"), before, &noes);
        assert_eq!(servers(&note), ["Selsewhere"]);
        wish_in(&mut note, wish("Sb"), after, &noes);
        assert_eq!(servers(&note), ["Selsewhere", "Sb"]);
    }

    #[test]
    fn a_removed_computer_stays_out_until_it_is_connected_anew() {
        let saved_as = |machine: &str, at| Wanted {
            machine: Some(machine.into()),
            at,
            ..wish("Sa")
        };
        let (before, no_at) = (Instant::now(), Instant::now() + Duration::from_secs(1));
        let after = no_at + Duration::from_secs(1);
        // Removed before its server was known: its saved entry says which one it is.
        let no = No::to_removed(None, Some("a"));
        let mut noes = Noes::default();
        noes.say(&no, no_at);
        let mut note = MeshNote::default();
        wish_in(&mut note, saved_as("a", 4), before, &noes);
        assert!(note.wanted.is_empty());
        wish_in(&mut note, saved_as("b", 4), before, &noes);
        // Saved twice, only the removed entry's wish ends.
        no.end(&mut note, 5);
        assert_eq!(servers(&note), ["Sa"]);
        // A click after the removal counts, also when the removal gets to its note later.
        wish_in(&mut note, saved_as("a", 6), after, &noes);
        no.end(&mut note, 5);
        assert_eq!(servers(&note), ["Sa"]);
        no.end(&mut note, 6);
        assert!(note.wanted.is_empty());
    }
}
