use crate::data::*;
use crate::rows::{row, section, Page, Section};

/// Settings > Background model: the small, fast model Ghostex uses for automatic and on-demand
/// background jobs (naming sessions and coordinators, Generate name, Git commit messages, Catch Me
/// Up, untitled board items, GBot memory reflection, and script extensions), its per-job switches,
/// and the Power User Flag for a custom command.
pub(crate) fn page() -> Page {
    Page {
        id: "backgroundModel",
        title: "Background model",
        sections: vec![model(), jobs(), custom()],
    }
}

pub(crate) fn model() -> Section {
    section(
        "backgroundModel",
        "Model",
        vec![
            row(
                "titleGenerationAgent",
                "Background model",
                "The agent, model and effort Ghostex uses for small automatic and on-demand jobs: naming sessions & coordinators, Generate name, Git commit messages, Catch Me Up, untitled board items, GBot memory reflection and script extensions. Automatically falls back to another enabled agent if your pick isn't available here. Hover the info icon to see the exact command Ghostex sends.",
            )
            .options(SESSION_TITLE_GENERATION_AGENT_OPTIONS),
        ],
    )
}

pub(crate) fn jobs() -> Section {
    section(
        "backgroundModelJobs",
        "What it runs",
        vec![
            row(
                "backgroundModelAutoNameSessions",
                "Auto-name sessions & coordinators",
                "Automatically name sessions when their agent doesn't, and name coordinators from their first request. On-demand Generate name still works while this is off.",
            ),
            row(
                "backgroundModelNameBoardItems",
                "Name untitled board items",
                "Generate a short task title when you create a board or Beads item without one.",
            ),
            row(
                "backgroundModelGbotMemory",
                "GBot memory reflection",
                "A few minutes after a GBot finishes a turn, reflect on the conversation and save up to three lasting notes.",
            ),
            row(
                "backgroundModelCommitMessages",
                "Git commit messages",
                "Write commit messages with the Background model when you commit without typing one. Off uses the agent for Ghostex's own prompts instead.",
            ),
            row(
                "backgroundModelFlowLanes",
                "Let Flow keep lanes organized",
                "Flow puts a new chat that has no lane in the lane it clearly belongs to, and now and then suggests lanes that belong together. It reads the names of your lanes and projects, chat titles and the start of a new chat's first message. Every move is in the lanes' history with Undo.",
            ),
        ],
    )
}

pub(crate) fn custom() -> Section {
    section(
        "backgroundModelCustom",
        "Custom command",
        vec![row(
            "customTitleCommand",
            "Custom background command",
            "Run this command with the prompt on stdin when Background model is set to Custom command. It should print only the answer.",
        )],
    )
}
