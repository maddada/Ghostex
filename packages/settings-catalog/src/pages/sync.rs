use crate::rows::{row, section, Page, Section};

/// Settings > Sync (server/src/settings_sync/, CDXC:SettingsSync 2026-11-06 in gx-core settings_sync).
pub(crate) fn page() -> Page {
    Page {
        id: "sync",
        title: "Sync",
        sections: vec![primary(), what_syncs(), computers(), changes(), transfer()],
    }
}

/// The main (primary) computer (CDXC:SettingsSync 2026-12-05 in gx-core settings_sync/primary.rs;
/// it is where GBots live: CDXC:GBots 2026-12-10 in gxserver gbots/main_computer/mod.rs).
fn primary() -> Section {
    section(
        "syncPrimary",
        "Main computer",
        vec![row("syncPrimaryComputer", "Main computer", "Pick one of your computers as your main computer: your GBots live and run there (New GBot on any computer or phone makes it there, and a card in the GBots space moves GBots from your other computers), and your other computers and phones use its settings for what is on under What syncs, and its switches there hold for every computer. Picking it on one computer picks it on all of them, and the GBots space's pill and the phone pick it too. With one computer, that computer is the main one. A followed setting changed on another computer changes it on the main computer too; while it is offline the others keep what they got from it. Settings that belong to one computer (the glass picture, interface scale and zoom) and sign-ins stay on each computer. No main computer by default when you have several.")],
    )
}

fn what_syncs() -> Section {
    section(
        "whatSyncs",
        "What syncs",
        vec![
            row("syncSpaces", "Sidebar organization", "Keep the sidebar organized the same way on your computers while they are connected to each other: your Spaces (names, icons, colours, order and which projects are in each, in which order), project groups, Project or Unified sidebar, Computers (One list or A tab each) and the other sidebar settings that arrange it, and your Session Tags and their order. The sidebar's width, animations and card details stay on each computer. On for new installs."),
            row("syncAppearance", "Appearance", "Keep the theme, colours, fonts, the chat's look and the glass the same on your computers. The glass picture or video, the interface scale and zoom stay on each computer. On for new installs."),
            row("syncAgentDefaults", "Agent defaults", "Keep the default agent, how new sessions open, the background model, and each agent's default model and effort the same on your computers. Permission levels stay on each computer. On for new installs."),
            row("syncAgents", "Agents", "Keep which agents are on in Settings > Agents, their names, commands and flags, and their order the same on your computers. An agent a computer doesn't have shows Not installed here, with Install and Install all missing; nothing installs until you click. On for new installs."),
            row("syncSkills", "Skills", "Keep your own skills in ~/.agents/skills and the Ghostex skills you installed the same on your computers. Skills over 512 KB stay on each computer, and a skill removed on one computer is put aside on the others, not deleted. On for new installs."),
            row("syncAccounts", "Accounts", "Keep your Claude and Codex account list the same on your computers: names, numbers, Automatically or Manual, and the sidebar pins. Turning an account off and logins stay on each computer, because Claude and Codex sign one of two computers out when they share a login; an account that arrives shows Sign in on this computer. On for new installs."),
            row("syncBoosts", "Boosts", "Keep your own Boosts, their order and the Boost prompts you edited the same on your computers, so typing * in any chat offers them. Turning Boosts on or off stays on each computer. On for new installs."),
            row("syncSoundsAndNotifications", "Sounds and notifications", "Keep completion and copy sounds, attention notifications and the finished-work border the same on your computers. On for new installs."),
            row("syncKeybindings", "Keybindings", "Keep keyboard shortcuts the same on your computers of the same system (a Mac with a Mac, Windows with Windows). On for new installs."),
            row("syncCoordinator", "Coordinator", "Keep coordinator settings and your playbook overrides the same on your computers. On for new installs."),
            row("syncAutopilot", "Autopilot", "Keep Autopilot's settings the same on your computers: what it answers and after how long, its hard limits, GitHub commands and the supervisor model. Turning Autopilot on, which projects and sessions it covers, its allowed folders and using limit resets stay on each computer. On for new installs."),
            row("syncEverythingElse", "Everything else", "Keep the settings no switch above covers the same on your computers: how chats look and behave, the sidebar's look, sessions, the terminal, the browser, the voice agent and which extensions are on. Agent permissions, power and startup, storage clean-up, folders, programs, the microphone and other things of one computer stay on each. On for new installs, and once you have a main computer Ghostex shows what would change on the others before turning it on."),
        ],
    )
}

fn computers() -> Section {
    section(
        "syncComputers",
        "Your computers",
        vec![row("syncComputerList", "Computers that sync", "Every computer connected to this one (Remote machines, Easy Connect, Tailscale) joins. Remove one to stop syncing with it; Add back lets it sync again.")],
    )
}

fn changes() -> Section {
    section(
        "syncChanges",
        "Changed on two computers",
        vec![row("syncChangeNotes", "Recent changes", "When two computers changed the same thing while apart, the later change wins on both. Undo puts the other one back everywhere.")],
    )
}

/// Export and import (CDXC:SettingsSync 2026-11-14 in gx-core settings_transfer.rs).
fn transfer() -> Section {
    section(
        "settingsTransfer",
        "Export and import",
        vec![
            row("settingsExport", "Export settings", "Save your Ghostex settings to a JSON file to bring them to another computer. Secrets, sign-ins and settings that belong to this computer (folders, the glass picture, interface scale and zoom, these sync switches) stay out. Keyboard shortcuts come along for a computer of the same system."),
            row("settingsImport", "Import settings", "Apply a settings file exported on another computer. Ghostex shows how many settings change, and which, before anything is saved; settings this version doesn't have and values it can't use are skipped."),
        ],
    )
}
