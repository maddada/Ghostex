//! What the page keeps from the moment it is opened, so an answer that comes later never moves
//! what is already there (fields/steady.rs): which parts the page has, and which notices stand
//! above them. Something the user did on the page settles it again. What comes later is said where
//! it belongs: the limit on the "Today" row, a key on its service's row.
use super::MediaGenTab;
use super::services::KEY_SERVICES;
use super::snapshot::Snapshot;

pub(super) struct Opened {
    pub(super) first_visit: bool,
    /// "Today's limit is reached" stands above the page.
    pub(super) limit_notice: bool,
    /// The services whose "needs its key again" stands above the page.
    pub(super) key_notices: Vec<&'static str>,
}

impl Opened {
    /// The page starts with what was known before.
    pub(super) fn known(media: &Snapshot) -> Self {
        Self {
            first_visit: media.first_visit(),
            limit_notice: media.limit_reached(),
            key_notices: KEY_SERVICES
                .iter()
                .map(|service| service.id)
                .filter(|id| media.service(id).is_some_and(|service| service.unreadable))
                .collect(),
        }
    }

    /// The page was already there, empty, when the first answer came.
    fn late(media: &Snapshot) -> Self {
        Self {
            first_visit: media.first_visit(),
            limit_notice: false,
            key_notices: Vec::new(),
        }
    }
}

impl MediaGenTab {
    /// Called with every answer before it is shown.
    pub(super) fn settle_parts(&mut self, media: &Snapshot, checked_sign_in: bool) {
        if self.media.is_none() {
            self.opened = Some(Opened::late(media));
        } else if self.acted
            && let Some(opened) = &mut self.opened
        {
            // What the plans say comes seconds later. It may still finish a sign-in from here, but
            // no longer takes parts away.
            opened.first_visit = media.first_visit() && (opened.first_visit || !checked_sign_in);
        }
        self.acted &= !checked_sign_in;
    }
}
