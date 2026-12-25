//! The user's no to computers on the card "Pick your main computer" (main_card.rs): an unticked
//! row, or the card closed by the user. This is the one place that ends what was wished for them.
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
    computers: HashMap<String, Instant>,
    /// To a main computer, with the whole card.
    main: Option<Instant>,
}

impl Noes {
    fn say(&mut self, no: &No, at: Instant) {
        for server in &no.computers {
            self.computers.insert(server.clone(), at);
        }
        if no.main {
            self.main = Some(at);
        }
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
    main: bool,
}

impl No {
    /// The card was closed without its button, or while that was still at work. `main` when it
    /// asked for the main computer.
    pub(super) fn to_all<'a>(rows: impl Iterator<Item = &'a str>, main: bool) -> Self {
        Self {
            computers: rows.map(str::to_owned).collect(),
            main,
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
            main: false,
        }
    }

    /// It counts from now on, also for a click that is still being noted.
    pub(super) fn say(self, cx: &gpui::App) {
        noes().say(&self, Instant::now());
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = change_mesh_note(|note| self.end(note)) {
                    log::warn!("could not end bringing computers in: {error}");
                }
            })
            .detach();
    }

    fn end(&self, note: &mut MeshNote) {
        note.wanted
            .retain(|want| !self.computers.contains(&want.server));
        if self.main {
            note.set_main(None, None);
        }
    }
}

fn wish_in(note: &mut MeshNote, want: Wanted, asked: Instant, noes: &Noes) {
    if noes
        .computers
        .get(&want.server)
        .is_none_or(|no| *no < asked)
    {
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
        no.end(&mut note);
        assert_eq!(servers(&note), ["Sa", "Selsewhere"]);
        assert_eq!(note.main.as_deref(), Some("Sa"));

        // The card closed: all of its computers, and the main one picked.
        let mut note = waiting();
        let no = No::to_all(card.into_iter(), true);
        no.end(&mut note);
        assert_eq!((servers(&note), &note.main), (vec!["Selsewhere"], &None));

        // A click that is only noted once the card was closed counts for nothing, a later one does.
        let mut noes = Noes::default();
        noes.say(&no, no_at);
        wish_in(&mut note, wish("Sb"), before, &noes);
        assert_eq!(servers(&note), ["Selsewhere"]);
        wish_in(&mut note, wish("Sb"), after, &noes);
        assert_eq!(servers(&note), ["Selsewhere", "Sb"]);
    }
}
