use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "projects",
        title: "Projects",
        sections: vec![
            new_projects(),
            no_project(),
            docs(),
            global_defaults(),
            project_settings(),
            issues_workflow(),
            cloud_box(),
        ],
    }
}

pub(crate) fn new_projects() -> Section {
    section(
        "newProjects",
        "New projects",
        vec![row(
            "defaultProjectsFolder",
            "Default projects folder",
            "Folder that holds your projects, like ~/dev. Add Project opens here, and its New project makes new projects here. Left blank, Add Project suggests the folder that holds the selected project (else ~/dev) and saves the folder your first new project is made in.",
        )],
    )
}

/// Where chats without a project start (server/src/no_project/project.rs `place_home_cwd`, where
/// the decision is).
pub(crate) fn no_project() -> Section {
    section(
        "noProject",
        "No project",
        vec![row(
            "noProjectChatsFolder",
            "No project chats start in",
            "Folder new No project chats start in, so the files they make stay together, like ~/Scratch. Made if it's missing. Leave blank to start them in your home folder. Chats you already started keep their folder.",
        )],
    )
}

pub(crate) fn docs() -> Section {
    section(
        "docs",
        "Files",
        vec![row(
            "docsFolders",
            "Docs folders",
            "Comma-separated project-relative folders to scan recursively in the Files view.",
        )],
    )
}

pub(crate) fn global_defaults() -> Section {
    section(
        "globalDefaults",
        "Global Defaults",
        vec![
            row("globalWorktreeCommand", "Global worktree command", "Worktree command every project uses unless it sets its own."),
            row("globalWorktreesFolder", "Worktrees folder", "Folder new worktrees are made in, in a subfolder per project. Leave blank to make them beside the project."),
            row("globalDocsDirectory", "Global Docs directory", "Extra folder the Files view shows in every project, alongside that project's own docs."),
        ],
    )
}

pub(crate) fn project_settings() -> Section {
    section(
        "projectSettings",
        "Project settings",
        vec![
            row("worktreeCommand", "Worktree command", "Runs in the new worktree folder before the project is added (useful for .envs, installing dependencies, etc.)."),
            row("ticketKey", "Ticket key", "Three-letter prefix used for Linear-style ticket numbers on the Project board."),
            row("beadsDirectory", "Beads directory", "Absolute path the Project board reads its Beads workspace (.beads) from."),
            row("docsDirectory", "Docs directory", "Extra folder this project's Files view shows, in addition to its own docs."),
        ],
    )
}

/// The picked project's Issues Workflow section on Settings > Projects.
pub(crate) fn issues_workflow() -> Section {
    section(
        "issuesWorkflow",
        "Issues Workflow",
        vec![
            row("projectLinearApiKey", "Project Linear API key", "A Linear key for this project only, used instead of its workspace's or the shared key. Issues Workflow shows Linear tickets once a key applies to the project."),
        ],
    )
}

/// The picked project's Cloud box section on Settings > Projects.
pub(crate) fn cloud_box() -> Section {
    section(
        "projectCloudBox",
        "Cloud box",
        vec![
            row("projectCloudBoxKeepHere", "Never send this folder to a Cloud Box", "Nothing in this folder goes to a Cloud Box, whether you or an agent starts it. Each worktree has its own switch, and only you can turn it off."),
            row("projectCloudBoxDefaults", "Cloud box provider and size", "Which provider and machine size a new Cloud Box for this project starts on."),
            row("projectCloudBoxSnapshots", "Cloud box snapshots", "This project's saved snapshots: what a new Cloud Box starts from. Make one the Default (★), update the Default from a running box, or delete one."),
            row("projectCloudBoxSecrets", "Send to the box", "Tick the project's .env files and name the variables a Cloud Box gets at start. Their values are read from this computer each time and never saved in a snapshot."),
        ],
    )
}
