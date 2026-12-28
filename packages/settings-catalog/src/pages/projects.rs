use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "projects",
        title: "Projects",
        sections: vec![project_settings(), cloud_box(), every_project()],
    }
}

/// The first group of a project's page, and where its Linear key is
/// (apps/desktop/src/app/window/settings_modal/tabs/projects/project_page.rs).
pub(crate) fn project_settings() -> Section {
    section(
        "projectSettings",
        "Worktrees, docs and tickets",
        vec![
            row("worktreeCommand", "Run in new worktrees", "Pick a project to give it its own. Runs in the folder of every new worktree before an agent starts in it, for example to install what the project needs or copy its .env file."),
            row("docsDirectory", "Extra docs folder", "Pick a project to give it its own. One more folder the Files view shows for that project, beside its own docs."),
            row("projectLinearApiKey", "Linear key", "Pick a project to give it its own. Without one it uses its workspace's key, else the one every project shares. Linear tickets show once a key applies to the project."),
            row("ticketKey", "Ticket key", "Pick a project to give it its own: the three letters in front of its ticket numbers on the board."),
            row("beadsDirectory", "Beads folder", "Pick a project to give it its own: where its tickets are kept (its .beads folder)."),
        ],
    )
}

/// The Cloud box group of a project's page.
pub(crate) fn cloud_box() -> Section {
    section(
        "projectCloudBox",
        "Cloud box",
        vec![
            row("projectCloudBoxDefaults", "New boxes start on", "Pick a project: the service and machine size its new cloud boxes start with."),
            row("projectCloudBoxSnapshots", "Snapshots", "Pick a project: its saved boxes. New boxes start as a copy of the one in use. Use another one, update it from a box that is running, or delete one."),
            row("projectCloudBoxSecrets", "Files and keys it gets", "Pick a project: the .env files and keys a cloud box gets each time one starts. They are read from this computer and never saved in a snapshot."),
        ],
    )
}

/// The fold at the bottom of the page: used where a project has nothing of its own.
pub(crate) fn every_project() -> Section {
    section(
        "everyProject",
        "For every project",
        vec![
            row("globalWorktreeCommand", "Run in new worktrees", "Runs in the folder of every new worktree before an agent starts in it. A project with its own command, or its own setup file you trusted, runs that one."),
            row("globalDocsDirectory", "Extra docs folder", "One more folder the Files view shows in every project, beside the project's own docs."),
            row("globalWorktreesFolder", "New worktrees go in", "Each project gets its own folder in it. With none, new worktrees are made beside the project."),
            row("defaultProjectsFolder", "New projects go in", "Add Project opens here, and new projects are made here, like ~/dev. With none, it suggests the folder your current project is in, and remembers where you make your first new project."),
            // Where chats without a project start (server/src/no_project/project.rs
            // `place_home_cwd`, where the decision is).
            row("noProjectChatsFolder", "Chats without a project start in", "Keeps the files these chats make together, like ~/Scratch. Made when it isn't there yet. With none, they start in your home folder. Chats you already have keep their folder."),
            row("docsFolders", "Folders Files looks for docs in", "More folders of your projects the Files view looks in, with commas between them, on top of docs, artifacts, ai and tmp."),
        ],
    )
}
