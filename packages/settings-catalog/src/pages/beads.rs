use crate::data::*;
use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "beads",
        title: "Beads",
        sections: vec![display(), defaults()],
    }
}

pub(crate) fn display() -> Section {
    section(
        "display",
        "Display",
        vec![
            row(
                "beadsViewLayout",
                "Beads view layout",
                "Choose whether the Beads view opens as a Tree (every bead under its epic) or as the Board. The Tree | Board switch in the view's header changes this too.",
            )
            .options(BEADS_VIEW_LAYOUT_OPTIONS),
            row(
                "beadsCardStatusColors",
                "Card status colours",
                "Show each bead's status on Beads board cards: Off (neutral cards), Dot (a small dot beside the ticket ID), Stripe (a thin coloured top edge), or Tint (a soft wash over the card). The Board's Card details menu changes this too.",
            )
            .options(BEADS_CARD_STATUS_COLORS_OPTIONS),
        ],
    )
}

pub(crate) fn defaults() -> Section {
    section(
        "defaults",
        "Project defaults",
        vec![
            row(
                "globalBeadsDisplayKey",
                "Global ticket key",
                "Default three-letter ticket prefix shown on Beads cards for every project unless the project sets its own key.",
            ),
            row(
                "globalBeadsDirectory",
                "Global Beads directory",
                "Absolute path every project reads its Beads workspace (.beads) from unless the project sets its own directory. Leave blank to keep using each project root.",
            ),
        ],
    )
}
