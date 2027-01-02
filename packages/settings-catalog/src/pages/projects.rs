use crate::rows::{row, section, Page, Section};

pub(crate) fn page() -> Page {
    Page {
        id: "projects",
        title: "Projects",
        sections: vec![
            project_settings(),
            cloud_box(),
            project_flags(),
            every_project(),
        ],
    }
}

/// The first group of a project's page, and where its Linear key is
/// (apps/desktop/src/app/window/settings_modal/tabs/projects/project_page.rs).
pub(crate) fn project_settings() -> Section {
    section(
        "projectSettings",
        "Worktrees, docs and tickets",
        vec![
            row("worktreeCommand", "Run in new worktrees", "Runs in the folder of every new worktree of this project before an agent starts in it, for example to install what the project needs or copy its .env file."),
            row("docsDirectory", "Extra docs folder", "One more folder the Files view shows for this project, beside the project's own docs. It can be anywhere on this computer."),
            row("projectLinearApiKey", "Linear key", "Lets Ghostex show and update this project's Linear tickets. You make one in Linear, under Settings → Security & access → Personal API keys. A project without its own uses its workspace's key, else the one every project shares."),
            row("ticketKey", "Ticket key", "The three letters in front of this project's ticket numbers on the board."),
            row("beadsDirectory", "Beads folder", "Where this project's tickets are kept (its .beads folder). With none, it is the project's own folder."),
        ],
    )
}

/// The Cloud box group of a project's page.
pub(crate) fn cloud_box() -> Section {
    section(
        "projectCloudBox",
        "Cloud box",
        vec![
            row("projectCloudBoxDefaults", "New boxes start on", "The service and machine size a new cloud box of this project starts with. You connect services in Settings › Cloud Boxes."),
            row("projectCloudBoxSnapshots", "Snapshots", "A saved box of this project. New boxes start as a copy of the one in use, so nothing has to be installed again."),
            row("projectCloudBoxSecrets", "Files and keys it gets", "The .env files and keys a cloud box of this project gets each time one starts, with the values on this computer. They are never saved in a snapshot."),
        ],
    )
}

/// The Power User Flags of a project's page. No settings key: gxserver keeps it, and only the user's
/// own click in the app turns it on (server/src/agents/lead_links/project_switch.rs).
pub(crate) fn project_flags() -> Section {
    section(
        "projectPowerUserFlags",
        "Power User Flags",
        vec![row("projectLeads", "Enable leads for this project", "Any chat in this project and its worktrees may start leads, without you asking for it in each chat. Off at first, because leads use far more tokens than coordinators.")],
    )
}

/// The fold at the bottom of the page: used where a project has nothing of its own.
pub(crate) fn every_project() -> Section {
    section(
        "everyProject",
        "For every project",
        vec![
            row("globalWorktreeCommand", "Run in new worktrees", "Runs in the folder of every new worktree before an agent starts in it, for example to install what the project needs. A project with its own command, or its own setup file you trusted, runs that one."),
            row("globalDocsDirectory", "Extra docs folder", "One more folder the Files view shows in every project, beside the project's own docs. A project with its own folder shows that one."),
            row("globalWorktreesFolder", "New worktrees go in", "Each project gets its own folder in it, for example to keep worktrees on a second disk. With none, new worktrees are made beside the project. The ones you have stay where they are."),
            row("defaultProjectsFolder", "New projects go in", "Add Project opens here, and new projects are made here. With none, it suggests the folder your current project is in, and remembers where you make your first new project."),
            // Where chats without a project start (server/src/no_project/project.rs
            // `place_home_cwd`, where the decision is).
            row("noProjectChatsFolder", "Chats without a project start in", "Keeps the files these chats make together. The folder is made when it isn't there yet. With none, they start in your home folder. Chats you already have keep their folder."),
            // The user's words on this folder are in server/src/library/worker.rs.
            row("agentsFolder", "Files from agents go in", "Ghostex keeps a copy of what your agents make for you there: pictures, videos, sounds, documents and pages. The Library in the app shows them. After a change, new files go to the new folder; the ones you have stay where they are and stay in the Library."),
            row("docsFolders", "Folders Files looks for docs in", "The Files view always looks in docs, artifacts, ai and tmp, also one folder down, and for Markdown, HTML and Excalidraw files at the top of the project. Add more folders of your projects here, with commas between them."),
        ],
    )
}
