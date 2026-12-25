use crate::rows::{row, section, Section};

/// The security rows of Settings > Permissions: approvals for this computer, what still asks, the
/// helper names in system prompts and the security log gxserver keeps (`/api/securityLog`,
/// server/src/audit/). Nothing here is a key of the settings file, so every row is a search row
/// without a key.
///
/// CDXC:Permissions 2026-12-08 DECISION: the user (Q795) merged Security into one Permissions page; these sections sit at the bottom of it (pages/permissions.rs) and the old `security` page id opens Permissions.
pub(crate) fn sections() -> Vec<Section> {
    vec![
        agent_changes(),
        approvals(),
        still_asks(),
        helper_names(),
        log(),
    ]
}

/// "Changes by agents" (`/api/agentControls`, server/src/agent_controls/).
fn agent_changes() -> Section {
    section(
        "agentChanges",
        "Changes by agents",
        vec![row("agentChanges", "Changes by agents", "What agents changed in Ghostex on this computer, newest first: settings, features, extensions, models, projects, Spaces and Control panel switches. Each says which chat did it and when, with Undo. `ghostex changes` reads the same list.")],
    )
}

/*
CDXC:Security 2026-11-10 DECISION:
User (Q2140 = B): "add a toggle to require touch id/pin etc for access but disabled by default, add it to security" (since Q795 on Settings > Permissions). Approving what still asks (a new phone or computer, a guest's message, an agent turning Easy Connect on) is a plain Approve; with this on, the approving device first asks for Touch ID or the Mac password, Windows Hello or the Windows password, the Linux password, or the phone's Face ID or fingerprint. gxserver keeps it per computer, so every device approving for that computer follows it (`/api/securityStatus` `requirePresence`).
*/
fn approvals() -> Section {
    section(
        "approvals",
        "Approvals for this computer",
        vec![
            row("approvalsRequirePresence", "Approve with", "One click: Approve on a card (a new phone or computer, a guest's message in Collab, an agent turning on Easy Connect) goes through at once. Touch ID or password: your computer asks for Touch ID, Windows Hello or your password first, and your phone for Face ID or your fingerprint. It applies to every device that approves for this computer."),
        ],
    )
}

/// "What still asks" (Q2173): the read-only list drawn from `ghostex_gx_protocol::approval::STILL_ASKS`.
fn still_asks() -> Section {
    section(
        "stillAsks",
        "What still asks",
        vec![row("stillAsks", "What still asks", "What asks for an Approve on this computer: a phone or computer asking to pair, a Collab guest's message in a share set to Ask me, a phone asking to change your computers or a computer's Agent access, and, when an agent asks, turning on Easy Connect, letting a device connect through it, sharing a chat, turning on Send mode, changing which model new threads use, turning a feature or extension on, or waking a sleeping computer. Everything else works without asking, and your own clicks never ask.")],
    )
}

/// "Ghostex in permission prompts" (CDXC:HelperNames 2026-11-21 in
/// apps/desktop/src/app/window/settings_modal/tabs/security.rs): macOS and Windows only.
fn helper_names() -> Section {
    section(
        "helperNames",
        "Ghostex in permission prompts",
        vec![row("helperNames", "Ghostex Server and Ghostex Sessions", "The names macOS and Windows show when Ghostex's helpers ask for a permission. Ghostex Server is Ghostex's background service (your projects, phone and other computers). Ghostex Sessions keeps your terminals and agents running, and anything run in a session asks through it. Rows named zmx or gxserver in Privacy & Security are from Ghostex before 10.46 and can be removed. Keep Awake and Remote Login ask for your password in a dialog that names Ghostex.")],
    )
}

/*
CDXC:Security 2026-12-08 DECISION:
User (Q1, after Security merged into Permissions): rename what still said Security "to not scare ppl", picking Activity log and Check this was you. The log is the Activity log (rows, fold, CLI output, Help), and the bell kind, alert subtitles and the phone push say Check this was you. The `security` page id, the `securityLog` row ids, the `security` notification kind and the `ghostex security log` verb stay, so links, older phones and scripts keep working.
*/
fn log() -> Section {
    section(
        "log",
        "Activity log",
        vec![
            row("securityLogCheck", "Activity log check", "Whether the activity log is intact. Each entry is chained to the one before it, so an entry that was changed or removed after it was written shows here."),
            row("securityLog", "Activity log", "Every sensitive action on this computer, newest first: pairing a phone, Easy Connect changes, sharing a chat in Collab, letting a connected computer's agents in, Autopilot answering an approval, and attempts to change settings only you can change. Each says who asked, when and how it ended. The important ones also show in the notification bell and on your paired phones: anything that opens this computer to other people or devices (turning on Collab, sharing a chat, pairing a phone, turning on or widening Easy Connect, letting a computer in), a new owner or approver key, a protection turned off, anything an agent, a phone, another computer or a Collab guest did, the same request refused three times, and an edited log. `ghostex security log` reads the same list."),
        ],
    )
}
