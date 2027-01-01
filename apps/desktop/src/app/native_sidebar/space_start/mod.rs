//! Starting with Spaces in the sidebar, for someone who has none: when the card comes and what it
//! does (`card`), making a Space in the list's own place (`maker`), and what this computer
//! remembers of both (`answers`). The rules are gx-core's (sidebar_view/space_start.rs). Desktop
//! only: a page in a browser keeps no answers.

pub(crate) mod answers;
mod card;
pub(crate) mod maker;

/// What of it this window holds.
#[derive(Default)]
pub(crate) struct SpaceStart {
    /// Nobody made a Space yet, on any computer in the sidebar. False until that is known.
    pub(crate) no_space: bool,
    /// How many projects someone without a Space has.
    pub(crate) projects: usize,
    /// The Space being made in the list's place.
    pub(crate) maker: Option<maker::SpaceMaker>,
}
