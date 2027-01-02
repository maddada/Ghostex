use crate::json::opt;
use crate::rows::{row, section, Page, Section};

/// Every section of Settings > Devices with the name of the page that shows it, in page order.
///
/// CDXC:Settings 2026-12-28 DECISION: User, of Settings > Devices: "if we can somehow look at the layout there to make it make more sense and the actions are clearer". From three drawings they picked one list of your devices instead of seven pages: Your devices (the map, the computers, the phones, this computer's screen), Ways to connect, and Remote screen once it is on. Supersedes the seven pages of 2026-12-24 (Overview, Pairing & access, Saved computers, This computer, Tailscale, Remote screen, Advanced). The sections keep their ids, so links, saved navigation and searches still land on what they name (`OLD_SETTINGS_PAGES`).
/// SEE-ALSO: apps/desktop/src/app/window/settings_modal/model.rs (`SettingsTabId::devices_page_of`).
pub const DEVICES_PAGES: [(&str, &str); 8] = [
    ("yourComputers", YOUR_DEVICES),
    ("remoteMachines", YOUR_DEVICES),
    ("currentMachine", YOUR_DEVICES),
    ("easyConnect", WAYS_TO_CONNECT),
    ("tailscale", WAYS_TO_CONNECT),
    ("remoteAdvanced", WAYS_TO_CONNECT),
    ("remoteScreen", "Remote screen"),
    ("outsideApps", "Apps"),
];
const YOUR_DEVICES: &str = "Your devices";
const WAYS_TO_CONNECT: &str = "Ways to connect";

/// The name of the Devices page that shows `section`.
pub fn devices_page_title(section: &str) -> Option<&'static str> {
    DEVICES_PAGES
        .iter()
        .find(|(id, _)| *id == section)
        .map(|(_, title)| *title)
}

pub(crate) fn page() -> Page {
    Page {
        id: "remote",
        title: "Devices",
        sections: vec![
            your_computers(),
            current_machine(),
            easy_connect(),
            tailscale(),
            remote_machines(),
            remote_screen(),
            remote_advanced(),
            outside_apps(),
        ],
    }
}

/// The lists of Your devices. The app draws the computers (mesh_card.rs in
/// apps/desktop/src/app/native_sidebar/device_checks/), so a search finds them too.
pub(crate) fn your_computers() -> Section {
    section(
        "yourComputers",
        "Your computers and phones",
        vec![
            row("pairingCode", "Connect a phone", "Opens the Connect a device window with the code a phone scans; Connect a computer opens the window where two computers swap a code."),
            row("pairedDevices", "Your phones", "Phones that can reach this computer, and any waiting for Approve; remove one to cut it off."),
            row("computerMesh", "Your main computer", "Pick one computer. Every computer you connect can then use all the others. Each one needs Tailscale."),
            row("computerMeshAgentAccess", "Agent access", "While it is on for two of your computers, their agents can read, message and start chats on each other. The switch is in each computer's window; its row says Agents off when it is off."),
        ],
    )
}

pub(crate) fn current_machine() -> Section {
    section(
        "currentMachine",
        "The computer you're on",
        vec![
            row("computerName", "Name", "The computer's name, set by the system; Ghostex, your phone and other computers show it, and it titles this row."),
            row("computerShortName", "Short name", "The name this computer's Ghostex AI and Autopilot rows show; kept on the computer, so your phone and other computers show it too. Empty, it is the computer's name without \"(2)\" or the owner's name."),
            row("computerIcon", "Icon", "The computer's icon beside its name in the sidebar and the chat; kept on the computer, so your phone and other computers show it too."),
            row("computerLetters", "Letters", "Up to two characters on a computer's icon, everywhere the icon shows, such as 14 and 16 for two Macs; kept on the computer, so your phone and other computers show them too. Empty, there are none."),
            row("sshAccess", "SSH access", "Lets your phone and other computers sign in to this machine; Easy Connect and Tailscale need it. Ghostex can turn it on with one admin prompt."),
        ],
    )
}

pub(crate) fn easy_connect() -> Section {
    section(
        "easyConnect",
        "Easy Connect",
        vec![row("easyConnectEnabled", "Easy Connect", "Reach this computer from anywhere, with nothing to set up; only the devices on your list get in. Connect a phone or Connect a computer turns it on by itself.")],
    )
}

pub(crate) fn tailscale() -> Section {
    section(
        "tailscale",
        "Tailscale",
        vec![
            row("tailscaleEnabled", "Tailscale on or off", "Offer the Tailscale path; off leaves it out of the Connect a device window."),
            row("tailscaleSteps", "Tailscale checklist", "Reach this computer over your tailnet: Tailscale running, SSH access on, the app on your phone."),
            row("tailscaleCode", "Tailscale code", "Scan the Tailscale code with the Ghostex app, or type the host, IP and username."),
        ],
    )
}

pub(crate) fn remote_machines() -> Section {
    section(
        "remoteMachines",
        "Computers this machine connects to",
        vec![
            row("addMachine", "Add a computer", "Connect both ways is on for new computer codes. Turn it off for one-way access or add the return later from a saved computer. Connect a Computer also accepts SSH details. A saved computer's projects and sessions join your sidebar, and a project on both computers is one entry with the sessions of each (Computers: A tab each gives each computer its own tab instead)."),
            row("showInSidebar", "Show in sidebar", "Hide a saved remote machine from the sidebar without deleting it."),
            row("machineIcon", "Computer icons", "Each saved computer's icon in the sidebar, picked in its settings while it is connected; it is kept on that computer."),
            row("sshHost", "SSH host", "Remote machine SSH host."),
            row("sshUser", "SSH user", "Remote machine SSH user."),
            row("sshPort", "SSH port", "Remote machine SSH port."),
            row("identityFile", "Identity file", "SSH identity file used to connect to the remote machine."),
            row("reuseSshConnection", "Reuse an existing SSH connection", "Use the SSH connection you already signed in to, for computers that ask for a verification code each time."),
            row("password", "Password", "SSH passwords are stored in the system keychain."),
            row("installGxserver", "Install / Connect gxserver", "Install, update, or connect gxserver on a saved remote machine."),
        ],
    )
}

/// CDXC:RemoteScreen 2026-12-06 DECISION: the Remote screen settings are a section of Settings >
/// Devices (Q664); since 2026-12-28 it turns on by itself for connected computers (server/src/remote_screen/switch.rs); its other rows show only while Remote screen is on, but the last four are about viewing another computer and always show.
pub(crate) fn remote_screen() -> Section {
    section(
        "remoteScreen",
        "Remote screen",
        vec![
            row("remoteScreenEnabled", "Show this screen on my other devices", "Allow remote screen: your other computers and phone can view and control this screen. It turns on by itself when one of your computers connects to this one, unless you turned it off. A new phone asks first."),
            row("remoteScreenCapture", "Screen capture permission", "Whether this computer can share its screen, and the permission it needs."),
            row("remoteScreenQuality", "Picture while things move", "How viewers see this screen while you scroll or move a window. Sharp keeps text readable at up to 15 frames a second, Balanced shows up to 60 on a fast connection and 30 on a slower one, Smooth always up to 60 but text can turn blocky on a slow connection. Typing and small changes always show at once.").options(&[opt("Sharp", "sharp"), opt("Balanced", "balanced"), opt("Smooth", "smooth")]),
            row("remoteScreenSound", "Sound", "Let viewers hear this computer. Nothing is captured until one turns sound on."),
            row("remoteScreenMic", "Phone microphone", "Let a viewer talk into this computer. Apps here hear it as Ghostex Microphone."),
            row("remoteScreenMicDriver", "Ghostex Microphone", "The microphone your apps pick to hear your phone. Install or remove it on a Mac, set up VB-CABLE on Windows; Linux needs nothing."),
            row("remoteScreenClipboard", "Clipboard on phones", "Let phones copy and paste with this computer. The phone shows the text and asks each time. Your computers have Share the clipboard."),
            row("remoteScreenFileTransfer", "File transfers", "Allow viewers to send and download files while connected."),
            row("remoteScreenAgentAccess", "Allow agents to use this screen", "Off by default. Lets agents take screenshots and click when you ask."),
            row("remoteScreenNotificationTarget", "Opened from a notification", "What your phone shows when you tap a to-do about one window: only that window, or the whole screen zoomed to it.")
            .options(&[
                opt("That window", "windowOnly"),
                opt("Whole screen", "fullDisplayZoom"),
            ]),
            row("remoteScreenLockOnEnd", "Lock this computer when sharing ends", "Locks the screen when the last viewer leaves."),
            row("remoteScreenApprovedDevices", "Always allowed devices", "The devices you answered Always allow. Remove one and it asks again next time."),
            row("remoteScreenKeys", "Keys", "What Ctrl, Alt and the Command, Windows or Super key become on the computer you control. One choice for each kind of computer."),
            row("remoteScreenShareClipboard", "Share the clipboard", "Copy on one computer, paste on the other, while a screen is open. Off on either computer turns it off for both."),
            row("remoteScreenReverseMouseScroll", "Reverse mouse scrolling", "Flips the mouse wheel while you view another computer's screen from this one."),
            row("remoteScreenReverseTrackpadScroll", "Reverse trackpad scrolling", "Flips two-finger scrolling while you view another computer's screen from this one. A Magic Mouse counts as a trackpad."),
        ],
    )
}

pub(crate) fn outside_apps() -> Section {
    section(
        "outsideApps",
        "Apps that can use Ghostex",
        vec![
            row("outsideApps", "Your apps", "Claude, ChatGPT, Grok Bot, Poke, Muse, Instinct, OpenClaw, Hermes Agent or another app with MCP can look at your chats and, if you allow it, send messages and start chats. Each row says what the app may do; change it, switch it off or remove it there."),
            row("outsideAppsOn", "Let other apps in", "Off closes the address for all connected apps. On again, they come back by themselves."),
            row("outsideAppsWay", "Address", "How the apps reach this computer: Ghostex's tunnel, Tailscale Funnel or your own address. Connect an app walks you through each."),
            row("outsideAppsLog", "What apps did", "Every message an app sent, every chat it started and every change to its access is in the activity log."),
        ],
    )
}

pub(crate) fn remote_advanced() -> Section {
    section(
        "remoteAdvanced",
        crate::power_user_flags::SECTION_TITLE,
        vec![
            row("easyConnectRelay", "Relay", "How phones and your other computers reach this one: through Ghostex's relay first and Tailscale's public relays when it doesn't answer, public relays only, or a relay you run."),
            row("servedPorts", "Easy Connect served ports", "Local ports Easy Connect exposes to paired phones."),
            row("allowedClientKeys", "Allowed client keys", "Client keys allowed to connect. A device you pair is added by itself; empty lets no device in."),
            row("pairingAddress", "Pairing address", "The raw Easy Connect address inside the QR, for pasting by hand."),
            row("binary", "Easy Connect binary", "Path and version of the Easy Connect binary."),
            row("gxserver", "gxserver", "Local API the app and phones talk to."),
            row("rawStatus", "Raw Easy Connect status", "Raw Easy Connect status JSON for bug reports."),
        ],
    )
}
