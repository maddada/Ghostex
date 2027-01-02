// C1 wave-2 extraction: the GpuiAppToastWindow entity, its toast-stack model, and consts moved verbatim out of main.rs (pure
// move, no logic changes; items made pub(crate) so main.rs and sibling
// modules can still reach them). See docs/2026-08-22/repo-restructure/SPLITS.md C1.

use super::native_modal_kit::{PartMark, part_mark};
use crate::app::helpers::*;
use crate::*;

mod card;
mod placement;
mod stay;
mod switch_request;
mod undo_clock;

pub(crate) use card::{
    PressableToast, StandingUndo, TOAST_CARD_HEIGHT, list_behind_toast, pressable_toast,
    standing_toast, standing_toast_corner, standing_toast_room,
};
use card::{
    behind_divider, more_arrow, more_room, one_line, open_toast_row, sidebar_toast_left_column,
    sidebar_toast_row, text_press, toast_countdown, toast_detail_line, toast_dot, toast_row,
    toast_surface, toast_surface_compact, toast_title_line, toast_undo_icon_button, toast_word,
    toast_word_over,
};

pub(crate) use placement::{BesideSidebar, ToastPlacement, begin_toast_frame, drawn_marker};
pub(crate) use stay::ToastTimes;
pub(crate) use undo_clock::UndoClock;

pub(crate) const GPUI_APP_TOAST_WIDTH: f32 = 356.0;
pub(crate) const GPUI_APP_TOAST_GAP: f32 = 10.0;
pub(crate) const GPUI_APP_TOAST_BOTTOM_MARGIN: f32 = 47.0;
pub(crate) const GPUI_APP_TOAST_MAX_VISIBLE: usize = 4;
/// How many sidebar toasts stack above the bottom of the sidebar at once.
pub(crate) const GPUI_SIDEBAR_TOAST_MAX_VISIBLE: usize = 3;
/// The time of a plain toast, which `popUpSeconds` in Settings replaces (`GpuiAppToast::shown_ms`).
pub(crate) const GPUI_APP_TOAST_DEFAULT_DURATION_MS: u64 = 8_000;
pub(crate) const GPUI_APP_TOAST_CLOSE_SIZE: f32 =
    super::round_close_button::ROUND_CLOSE_BUTTON_SIZE;
pub(crate) const GPUI_APP_TOAST_CLOSE_OUTSET: f32 = GPUI_APP_TOAST_CLOSE_SIZE / 2.0;
pub(crate) const GPUI_APP_TOAST_CLOSE_TOP_INSET: f32 = 5.0;
pub(crate) const GPUI_APP_TOAST_WRAPPER_GAP: f32 = GPUI_APP_TOAST_GAP - GPUI_APP_TOAST_CLOSE_OUTSET;
pub(crate) const GPUI_APP_TOAST_HORIZONTAL_PADDING: f32 = 12.0;
pub(crate) const GPUI_APP_TOAST_VERTICAL_PADDING: f32 = 10.0;
pub(crate) const GPUI_APP_TOAST_CONTENT_GAP: f32 = 2.0;
pub(crate) const GPUI_APP_TOAST_TITLE_LINE_HEIGHT: f32 = 18.0;
pub(crate) const GPUI_APP_TOAST_DESCRIPTION_LINE_HEIGHT: f32 = 17.0;
/// How many lines a title or a detail without a button beside it gets until the toast is hovered.
const GPUI_APP_TOAST_MAX_LINES: usize = 6;
/// The kind's dot before the title.
const GPUI_APP_TOAST_DOT_SIZE: f32 = 7.0;
pub(crate) const GPUI_SESSION_CHAT_FILE_OPENING_TOAST_ID: &str = "gpui-session-chat-file-opening";
pub(crate) const GPUI_SWITCH_REQUEST_TOAST_ID: &str = "gpui-switch-request-toast";
pub(crate) const GPUI_SWITCH_REQUEST_TOAST_DURATION_MS: u64 = 8_000;

pub(crate) fn gpui_switch_request_now_ms() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GpuiAppToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl GpuiAppToastLevel {
    pub(crate) fn from_raw(raw: Option<&str>) -> Self {
        match raw {
            Some("success") => Self::Success,
            Some("warning") => Self::Warning,
            Some("error") => Self::Error,
            _ => Self::Info,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    /// The dot that tells the kinds apart, toned down so it reads on the neutral card.
    pub(crate) fn dot_color(self, light: bool) -> gpui::Rgba {
        match (self, light) {
            (Self::Info, false) => rgb(0x6f9fd8),
            (Self::Success, false) => rgb(0x56b37d),
            (Self::Warning, false) => rgb(0xd4a64a),
            (Self::Error, false) => rgb(0xde7470),
            (Self::Info, true) => rgb(0x3a6fc4),
            (Self::Success, true) => rgb(0x2e8b57),
            (Self::Warning, true) => rgb(0xb07d16),
            (Self::Error, true) => rgb(0xc4463f),
        }
    }
}

/// The colours a toast paints with: the same for every kind, which only its dot tells apart.
pub(crate) struct GpuiAppToastColors {
    pub(crate) background: Hsla,
    pub(crate) border: Hsla,
    pub(crate) title: Hsla,
    pub(crate) description: Hsla,
    /// The hairline before an action's word.
    divider: Hsla,
    shadow: Hsla,
}

impl GpuiAppToastColors {
    /// CDXC:AppModal 2026-12-22 DECISION:
    /// User: "i want a 2 line toast that has undo button and green", then "maybe we also need to tone that green down please just do a dot with the color of each toast instead of coloring bg of the toast which i think looks worse". On the toast options page they picked "Dot" and "Text button". Every toast is a neutral card in the menus' colour (the sidebar's menu fill and hairline, solid, or the shared frosted backdrop over an art theme), with a small dot in a toned-down colour of its kind, a title and a detail text. Its action (Undo, Keep inline) is the word alone behind a thin divider, washed on hover; beside one, the title and the detail are one line each that end in … until the toast is opened (`GpuiAppToastWindow::set_open`, 2026-12-30; they showed in full on hover before). Supersedes the 2026-09-23 frosted cards tinted with the kind's colour; the × still shows only on hover.
    ///
    /// CDXC:AppModal 2026-12-26 DECISION:
    /// User said "Do it" to "Copied to the clipboard card: show its whole text in a narrow chat". A toast without a button wraps its title and detail (six lines each at most until it is opened, which only a raw error passes) instead of cutting them: it goes away by itself, and its last words say what to do ("Paste them into the agent yourself."). Supersedes the one line each of 2026-12-22 for these.
    pub(crate) fn resolve(light: bool) -> Self {
        let ink: Hsla = if light { gpui::black() } else { gpui::white() };
        let title = titlebar_popup_menu_foreground();
        Self {
            background: titlebar_popup_menu_background().opacity(1.0),
            border: titlebar_popup_menu_border_color(),
            title,
            description: title.opacity(if light { 0.6 } else { 0.62 }),
            divider: ink.opacity(0.12),
            shadow: gpui::black().opacity(if light { 0.12 } else { 0.5 }),
        }
    }
}

#[derive(Clone)]
pub(crate) struct GpuiAppToast {
    pub(crate) id: String,
    pub(crate) level: GpuiAppToastLevel,
    pub(crate) title: String,
    pub(crate) description: Option<String>,
    /// The raw error behind Copy details. A toast with it, or with an `action`, is never drawn as
    /// a toast: it waits in the notice modal (app/notice_modal_host.rs, CDXC:AppModal 2026-11-08
    /// in window/notice_modal.rs).
    pub(crate) copy_text: Option<String>,
    /// A button that takes the user to where the toast's problem is fixed.
    pub(crate) action: Option<GpuiAppToastAction>,
    pub(crate) loading: bool,
    pub(crate) persistent: bool,
    pub(crate) duration_ms: u64,
    pub(crate) epoch: u64,
}

/// Payload carried by a switch-request toast (`GPUI_SWITCH_REQUEST_TOAST_ID`), drawn inline in the
/// bottom-center toast stack instead of the centered notice modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GpuiSwitchRequestToast {
    pub(crate) request: ghostex_gx_protocol::SwitchRequest,
    /// Remote computer id when the request came from a connected remote computer; `None` for local.
    pub(crate) machine_id: Option<String>,
    pub(crate) primary_label: String,
    pub(crate) external_url: Option<String>,
    /// The External browser switch (#762): Open and Always open the page in the default browser.
    pub(crate) external_browser: bool,
    pub(crate) icon: Option<String>,
    pub(crate) started_at_ms: u64,
    pub(crate) remaining_ms: u64,
    pub(crate) paused: bool,
}

/// Undo on a chat's toast (Seen, Dismiss or Clear Inbox in the Inbox): the core command that
/// takes the press back, run in the chat that raised it (native_chat/work_cards/
/// `sync_inbox_undo_toast`). Drawn inline in the toast stack with its Undo button, never in the
/// notice modal (`GpuiAppToast::has_buttons`).
#[derive(Clone)]
pub(crate) struct GpuiChatUndoToast {
    pub(crate) chat: gpui::WeakEntity<crate::app::native_chat::state::NativeChatView>,
    pub(crate) command: serde_json::Value,
    /// The button's words when they say more than Undo (`chatUndoLabel`): "Keep inline" on a long
    /// paste the chat box saved as a file (native_chat/long_paste.rs).
    pub(crate) label: Option<String>,
    /// An Undo that is not a chat's: the chat list's (native_sidebar/undo.rs). Run instead of the
    /// chat's command; `chat` is then an invalid handle and `command` names the Undo.
    pub(crate) run: Option<std::rc::Rc<dyn Fn(&mut gpui::App)>>,
    /// The time it has. It starts when its toast is raised; `UndoClock::on_time` where it is too late
    /// once that is over.
    pub(crate) clock: UndoClock,
}

impl GpuiChatUndoToast {
    /// Too late to take it back: the pointer still holds the toast, without its button.
    fn is_over(&self) -> bool {
        self.clock.is_over()
    }

    pub(crate) fn run(&self, cx: &mut gpui::App) {
        if let Some(run) = &self.run {
            run(cx);
            return;
        }
        let command = self.command.clone();
        let _ = self.chat.update(cx, |chat, cx| chat.invoke(command, cx));
    }
}

impl std::fmt::Debug for GpuiChatUndoToast {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuiChatUndoToast")
            .field("chat", &self.chat.entity_id())
            .field("command", &self.command)
            .field("label", &self.label)
            .finish()
    }
}

impl PartialEq for GpuiChatUndoToast {
    fn eq(&self, other: &Self) -> bool {
        self.chat.entity_id() == other.chat.entity_id()
            && self.command == other.command
            && self.label == other.label
    }
}

impl Eq for GpuiChatUndoToast {}

/// A toast from a chat (`{"type":"toast", …}`) whose `chatUndo` command makes it an Undo toast
/// for `chat`; `None` when the message has no title.
pub(crate) fn gpui_chat_undo_toast_from_bridge_message(
    message: &serde_json::Value,
    generated_id: String,
    chat: gpui::WeakEntity<crate::app::native_chat::state::NativeChatView>,
) -> Option<GpuiAppToast> {
    let mut toast = gpui_app_toast_from_bridge_message(message, generated_id)?;
    let command = message
        .get("chatUndo")
        .filter(|command| command.is_object())?;
    let label = message
        .get("chatUndoLabel")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_string);
    let clock = match message["chatUndoEndsOnTime"] == true {
        true => UndoClock::on_time(),
        false => UndoClock::default(),
    };
    toast.action = Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
        chat,
        command: command.clone(),
        label,
        run: None,
        clock,
    })));
    Some(toast)
}

/// What a notice's button opens. The host runs it (`run_gpui_app_toast_action`) and the notice
/// closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GpuiAppToastAction {
    /// A clickable bottom-center switch-request toast (`Q4705`-`Q4711`). Never routed into the
    /// centered notice modal (`GpuiAppToast::has_buttons` returns `false` for this variant).
    SwitchRequest(Box<GpuiSwitchRequestToast>),
    /// Undo on a chat's Inbox toast (`GpuiChatUndoToast`), drawn inline like `SwitchRequest`.
    ChatUndo(Box<GpuiChatUndoToast>),
    /// A part someone waits for (app/first_use.rs), drawn inline as its mark alone: the toast's title
    /// is what the mark says on hover, and a press on a failed one tries again.
    FirstUsePart {
        name: &'static str,
        title: &'static str,
    },
    /// Settings > Accounts, on this agent's accounts (`claude`, `codex`) when one is named.
    OpenAccounts { provider: Option<String> },
    /// Settings > Extensions, where views are turned on.
    OpenViewSettings,
    /// The built-in Canvas view, from the note after Canvas's boards became drawings
    /// (app/canvas/note.rs).
    OpenCanvas,
    /// Settings > Agents, where an agent that isn't installed is installed or another one picked
    /// (gx_store/create/agent.rs `show_agent_not_installed_notice`): Pick another agent on the
    /// missing-agent notice, and the button of a failed install.
    OpenAgentSettings,
    /// Settings > Sync, where a computer that follows the main one can go back.
    OpenSyncSettings { label: &'static str },
    /// Install <Agent> on the "<Agent> isn't installed" notice: installs the agent with the method
    /// Settings > Agents would pick, then starts the chat that was refused in `group_id`
    /// (app/agent_install_notice.rs). The notice's other button, Pick another agent, is
    /// `OpenAgentSettings`.
    InstallAgent {
        agent_id: String,
        name: String,
        group_id: Option<String>,
        account_id: Option<String>,
    },
    /// The release page of the update a failed AppImage update was installing (Linux).
    #[cfg_attr(not(all(target_os = "linux", not(ghostex_web))), allow(dead_code))]
    OpenUpdateDownloadPage,
    /// A fixed native project-path bridge payload a planned toast carries
    /// (`ghostex_gx_core::ToastButton`), such as Copy Path on a remote project.
    NativeProjectPathAction {
        label: String,
        payload: serde_json::Value,
    },
    /// A command run in a new terminal split right of `pane_id`, such as a terminal extension's
    /// Install with Homebrew. `pane_id` is the Agents workspace pane (`WorkspacePaneId`).
    RunInNewTerminal {
        label: String,
        title: String,
        command: String,
        pane_id: u64,
    },
    /// Undo on a settings sync note: this computer's value of a synced setting comes back on every
    /// computer (`id` is the note's, server/src/settings_sync/).
    UndoSyncedChange { id: String },
    /// Set to 100% on the one-time Linux note that Ghostex now follows the desktop's display
    /// scale: Interface scale back to 100% (app/display_scale_offer.rs).
    #[cfg_attr(not(all(target_os = "linux", not(ghostex_web))), allow(dead_code))]
    ResetInterfaceScale,
    /// Repair on "SpaceO is stuck": SpaceO's operator recovery, run because the user clicked it
    /// (app/os_integration/spaceo_heal.rs).
    RepairSpaceo,
    /// Retry on a failed setup step: the Settings command (`installComputerUseSkill`,
    /// `installCuaDriver`, ...) that runs the step again (CDXC:Onboarding 2026-12-08 in
    /// helpers/os_cli/setup_failure.rs).
    RetrySetupStep { command: String },
    /// An approval notice's Approve (`deny: false`) or Deny: GitHub #495,
    /// app/owner_security/ui.rs.
    SecurityApproval {
        request: Box<ghostex_gx_protocol::approval::ApprovalRequest>,
        deny: bool,
        /// The remote computer that asked; `None` for this computer.
        machine_id: Option<String>,
        /// That computer's name as the notice shows it; `None` for this computer.
        computer: Option<String>,
        /// Approve asks for Touch ID, Windows Hello or the password first (that computer's
        /// Settings > Permissions switch, or a gxserver from before plain approvals).
        require_presence: bool,
    },
    /// "Let <this computer> manage <that computer>" on a connected computer's approval notice this
    /// app can't answer yet: asks that computer to let this app in, then shows `request` again
    /// (app/owner_security/ui.rs).
    AskToManage {
        label: String,
        machine_id: String,
        request: Box<ghostex_gx_protocol::approval::ApprovalRequest>,
    },
    /// "Allow screen control?": Decline, Allow once or Always allow on a device's request to see
    /// this computer's screen (app/remote_screen_state.rs); the notice sets `decision`.
    RemoteScreenApproval {
        approval_id: String,
        decision: RemoteScreenDecision,
        /// Host `sharingEpoch` active when this request card was presented, sent back on answer
        /// so a late click after an off/on cycle cannot match a newer epoch.
        sharing_epoch: Option<u64>,
    },
    /// "Trust <project>'s project file?": Not now or Trust this project, answered to the call
    /// waiting on it (app/project_file_trust.rs).
    ProjectFileTrust { ask_id: String },
    /// Windowless web views' cards (app/windowless_switch_back.rs): saves the switch as `turn_on`
    /// says (left as it is on `None`), then restarts Ghostex. `close_label` names the other button.
    WindowlessRestart {
        label: &'static str,
        close_label: &'static str,
        turn_on: Option<bool>,
    },
    /// Go to terminal on "<Agent> needs your password": the terminal where sudo waits for it, on
    /// this computer (`machine_id` `None`) or another one (app/updates/password.rs).
    OpenPasswordTerminal {
        machine_id: Option<String>,
        project_id: String,
        session_id: String,
    },
    /// Open in VS Code on "File too big for Files": the file a chat on another computer linked,
    /// in the VS Code view (session_chat_context_menu/remote_files.rs).
    OpenChatFileInCode {
        remote_machine_id: String,
        project_id: String,
        session_id: String,
        path: String,
    },
}

/// The answer to a Remote screen ask, as `/api/remoteScreenApprove` spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteScreenDecision {
    Decline,
    Once,
    Always,
}

impl RemoteScreenDecision {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::Decline => "decline",
            Self::Once => "once",
            Self::Always => "always",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Decline => "Decline",
            Self::Once => "Allow once",
            Self::Always => "Always allow",
        }
    }
}

impl GpuiAppToastAction {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::SwitchRequest(request) => request.primary_label.as_str(),
            Self::OpenAccounts { .. } => "Open Accounts",
            Self::OpenViewSettings => "Open Settings",
            Self::OpenCanvas => "Open Canvas",
            Self::OpenAgentSettings => "Pick another agent",
            Self::OpenSyncSettings { label } => label,
            Self::InstallAgent { .. } => "Install",
            Self::OpenUpdateDownloadPage => "Open download page",
            Self::ChatUndo(undo) => undo.label.as_deref().unwrap_or("Undo"),
            Self::FirstUsePart { .. } => "Try again",
            Self::UndoSyncedChange { .. } => "Undo",
            Self::ResetInterfaceScale => "Set to 100%",
            Self::RepairSpaceo => "Repair",
            Self::RetrySetupStep { .. } => "Retry",
            Self::ProjectFileTrust { .. } => "Trust this project",
            Self::OpenChatFileInCode { .. } => "Open in VS Code",
            Self::OpenPasswordTerminal { .. } => "Go to terminal",
            Self::RemoteScreenApproval { decision, .. } => decision.label(),
            Self::SecurityApproval { deny: false, .. } => "Approve",
            Self::SecurityApproval { deny: true, .. } => "Deny",
            Self::WindowlessRestart { label, .. } => label,
            Self::NativeProjectPathAction { label, .. }
            | Self::RunInNewTerminal { label, .. }
            | Self::AskToManage { label, .. } => label,
        }
    }
}

/// The result of a click in Settings. There is one at a time: a newer one takes its place, and it
/// also shows when it says the same as one that was closed a moment ago.
pub(crate) const GPUI_SETTINGS_RESULT_TOAST_ID: &str = "settings-result";

/// How long a warning or error toast stays quiet when the same one is raised again after it
/// closed. Measured from the last time it was raised, so a refusal repeated every few seconds
/// stays quiet for as long as it keeps repeating.
pub(crate) const GPUI_APP_TOAST_REPEAT_QUIET: std::time::Duration =
    std::time::Duration::from_secs(10);

thread_local! {
    /// The toasts raised in the last `GPUI_APP_TOAST_REPEAT_QUIET`, by `gpui_app_toast_repeat_key`.
    static RECENT_APP_TOASTS: std::cell::RefCell<Vec<(String, web_time::Instant)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// A toast id that starts with this names what the toast is about after it (`<prefix><scope>`),
/// and the scope is part of the toast's repeat key.
///
/// CDXC:AppModal 2026-11-11 WHY:
/// Two toasts can say the same thing about different things: the Beads hooks warning of two
/// repositories whose folders share a name. Their text is kept short, so the repeat rule below
/// would hide the second one. A toast whose id carries a scope (the repository's full path and
/// computer, hashed) is a repeat only of a toast with the same text and the same scope. Toasts
/// without one compare by their text alone, exactly as before.
pub(crate) const GPUI_APP_TOAST_REPEAT_SCOPE_PREFIX: &str = "repeat-scope:";

/// What the toast says, and what it is about when its id names a scope, for telling a repeat
/// from a new toast.
fn gpui_app_toast_repeat_key(toast: &GpuiAppToast) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}",
        toast.level.key(),
        gpui_app_toast_comparable_text(&toast.title),
        toast
            .description
            .as_deref()
            .map(gpui_app_toast_comparable_text)
            .unwrap_or_default(),
        toast
            .id
            .strip_prefix(GPUI_APP_TOAST_REPEAT_SCOPE_PREFIX)
            .unwrap_or_default(),
    )
}

/// CDXC:AppModal 2026-10-24 DECISION:
/// User: "i see this error appear a lot of times (should appear once, our errors in the app shouldn't keep spamming toasts like this)". A toast that says the same thing as one already on screen (same level, title and description) does not stack a second card: it takes the shown toast's place and restarts its timer. A warning or error raised again within `GPUI_APP_TOAST_REPEAT_QUIET` of the last time it was raised, after it closed or was dismissed, is not shown again. Toasts that update themselves by id (progress, Committing… then Committed) are unaffected. The desktop's toast window and the GPUI web build's toast overlay both pass every toast through here.
/// CDXC:AppModal 2026-11-11 WHY (PR #569):
/// A toast may opt into a repeat scope through a `repeat-scope:` id (`GPUI_APP_TOAST_REPEAT_SCOPE_PREFIX`); then only a toast with the same text and the same scope counts as the same toast, so the same Beads hooks warning about two different repositories shows twice while each repository's repeat stays quiet. Toasts without a scope follow the rule above unchanged.
/// CDXC:AppModal 2026-12-30 DECISION:
/// User, asked on the page "Settings: two small questions" "Show the notice every time a change in Settings fails?", chose "Yes, every time". So the result of a click in Settings (`GPUI_SETTINGS_RESULT_TOAST_ID`) is never held back, which supersedes the quiet time of 2026-10-24 for it: a save that failed twice within that time said nothing the second time, and the value sprang back without a word. It can't repeat by itself, because each one takes a click, and it takes the last one's place.
/// SEE-ALSO: apps/desktop/src/app/modals/modal_messages_and_toasts.rs and apps/gpui-web/src/app/web_host/toasts.rs (`upsert_gpui_app_toast`).
///
/// The toast to show, with the id of the shown toast it repeats, or `None` when it stays quiet.
pub(crate) fn gpui_app_toast_without_repeats(
    shown: &[GpuiAppToast],
    toast: GpuiAppToast,
) -> Option<GpuiAppToast> {
    RECENT_APP_TOASTS.with(|recent| {
        gpui_app_toast_without_repeats_at(
            &mut recent.borrow_mut(),
            shown,
            toast,
            web_time::Instant::now(),
        )
    })
}

pub(crate) fn gpui_app_toast_without_repeats_at(
    recent: &mut Vec<(String, web_time::Instant)>,
    shown: &[GpuiAppToast],
    mut toast: GpuiAppToast,
    now: web_time::Instant,
) -> Option<GpuiAppToast> {
    if matches!(
        toast.action,
        Some(
            GpuiAppToastAction::SwitchRequest(_)
                | GpuiAppToastAction::ChatUndo(_)
                | GpuiAppToastAction::FirstUsePart { .. }
        )
    ) || toast.in_progress()
        || shown.iter().any(|existing| existing.id == toast.id)
    {
        return Some(toast);
    }
    recent.retain(|(_, at)| now.saturating_duration_since(*at) < GPUI_APP_TOAST_REPEAT_QUIET);
    let key = gpui_app_toast_repeat_key(&toast);
    let raised_recently = recent.iter().any(|(recent_key, _)| *recent_key == key);
    recent.retain(|(recent_key, _)| *recent_key != key);
    recent.push((key.clone(), now));
    if let Some(existing) = shown
        .iter()
        .find(|existing| !existing.in_progress() && gpui_app_toast_repeat_key(existing) == key)
    {
        toast.id = existing.id.clone();
        return Some(toast);
    }
    let quiet_level = matches!(
        toast.level,
        GpuiAppToastLevel::Warning | GpuiAppToastLevel::Error
    ) && toast.id != GPUI_SETTINGS_RESULT_TOAST_ID;
    (!(quiet_level && raised_recently)).then_some(toast)
}

impl GpuiAppToast {
    /// The clock of a toast with Undo, which closes with it. `None` for one that stays, and for one
    /// whose button says something else (Move, Copy link).
    pub(crate) fn undo_clock(&self) -> Option<&UndoClock> {
        match &self.action {
            Some(GpuiAppToastAction::ChatUndo(undo)) => {
                (!self.persistent && undo.label.is_none()).then_some(&undo.clock)
            }
            _ => None,
        }
    }

    /// Its Undo's time starts: it is being shown.
    pub(crate) fn start_undo_clock(&self) {
        if let Some(clock) = self.undo_clock() {
            clock.start(std::time::Duration::from_millis(self.shown_ms()));
        }
    }

    /// How long the toast stays: a plain one as long as Settings > Interface says (`popUpSeconds`),
    /// one raised for a multiple of the default for that multiple of it. A toast with an action
    /// (Undo, a switch request) or any other time keeps its own. Read when the toast is raised, so
    /// a change counts from the next one.
    pub(crate) fn shown_ms(&self) -> u64 {
        let own = self.duration_ms;
        if self.action.is_some() || !own.is_multiple_of(GPUI_APP_TOAST_DEFAULT_DURATION_MS) {
            return own;
        }
        let seconds = crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("popUpSeconds")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(ghostex_settings_catalog::DEFAULT_POP_UP_SECONDS)
            .clamp(
                ghostex_settings_catalog::MIN_POP_UP_SECONDS,
                ghostex_settings_catalog::MAX_POP_UP_SECONDS,
            );
        own / GPUI_APP_TOAST_DEFAULT_DURATION_MS * (seconds * 1000.0) as u64
    }

    /// CDXC:AppModal 2026-10-20 DECISION:
    /// User: "make the blue dot here animate to show that it's working and add ... after commiting. do this for all similar ones please". A toast posted while work runs (an Info toast that stays until its result replaces it: Committing…, Pushing…, Creating worktree…, Loading sessions…) pulses its dot like the chat's working agents, and its title ends with "…" where the title is written. Finished, failed and plain info toasts keep a still dot and no ellipsis.
    pub(crate) fn in_progress(&self) -> bool {
        self.level == GpuiAppToastLevel::Info && (self.persistent || self.loading)
    }
}

pub(crate) fn gpui_app_toast_comparable_text(value: &str) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|character: char| {
            character.is_whitespace() || matches!(character, '.' | '!' | '?')
        })
        .to_lowercase()
}

pub(crate) fn gpui_normalized_app_toast_description(
    title: &str,
    description: Option<&str>,
) -> Option<String> {
    let description = description?.trim();
    if description.is_empty() {
        return None;
    }
    if gpui_app_toast_comparable_text(title) == gpui_app_toast_comparable_text(description) {
        return None;
    }
    Some(description.to_string())
}

/// Parses the shared `createAppToastRequest` bridge payload. Action buttons are
/// not parsed because no GPUI-side producer sends them yet; add routing back to
/// the Rust store when one does.
pub(crate) fn gpui_app_toast_from_bridge_message(
    message: &serde_json::Value,
    generated_id: String,
) -> Option<GpuiAppToast> {
    let title = message
        .get("title")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())?
        .to_string();
    let description = gpui_normalized_app_toast_description(
        &title,
        message
            .get("description")
            .and_then(serde_json::Value::as_str),
    );
    let duration_ms = message
        .get("durationMs")
        .and_then(serde_json::Value::as_f64)
        .filter(|duration| duration.is_finite() && *duration > 0.0)
        .map(|duration| duration as u64)
        .unwrap_or(GPUI_APP_TOAST_DEFAULT_DURATION_MS);
    Some(GpuiAppToast {
        // The raw error behind Copy details (CDXC:Notices 2026-11-06, Q1411).
        copy_text: message
            .get("copyText")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
        action: None,
        id: message
            .get("toastId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or(generated_id),
        level: GpuiAppToastLevel::from_raw(
            message.get("level").and_then(serde_json::Value::as_str),
        ),
        title,
        description,
        loading: false,
        persistent: message
            .get("persistent")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        duration_ms,
        epoch: 0,
    })
}

#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(crate) fn remove_gpui_app_toast_popup_window_chrome(
    window: &mut Window,
    main_window_native_view: *mut std::ffi::c_void,
) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
        unsafe {
            GhostexGpuiRemoveToastPopupWindowChrome(handle.ns_view.as_ptr());
            GhostexGpuiAttachToastPopupToMainWindow(
                handle.ns_view.as_ptr(),
                main_window_native_view,
            );
        }
    }
}

/// A toast can open while Ghostex is in the background (an agent finished), when GPUI would leave
/// its pop-up unowned and topmost over the app in front; it belongs to the main window instead.
#[cfg(all(target_os = "windows", not(ghostex_web)))]
pub(crate) fn remove_gpui_app_toast_popup_window_chrome(
    window: &mut Window,
    main_window_native_view: *mut std::ffi::c_void,
) {
    super::own_gpui_popup_window(window, main_window_native_view);
}

#[cfg(not(any(
    all(target_os = "macos", not(ghostex_web)),
    all(target_os = "windows", not(ghostex_web))
)))]
pub(crate) fn remove_gpui_app_toast_popup_window_chrome(
    _window: &mut Window,
    _main_window_native_view: *mut std::ffi::c_void,
) {
}

/// Makes the app-modal window an AppKit child of the main window (CDXC:Onboarding 2026-09-15 in GpuiAppToastWindowChrome.m).
#[cfg(all(target_os = "macos", not(ghostex_web)))]
pub(crate) fn attach_gpui_app_modal_window_to_main_window(
    window: &mut Window,
    main_window_native_view: *mut std::ffi::c_void,
) {
    super::popup_frame::note_dialog_window(window);
    let Ok(handle) = window.window_handle() else {
        return;
    };
    if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
        unsafe {
            GhostexGpuiAttachAppModalWindowToMainWindow(
                handle.ns_view.as_ptr(),
                main_window_native_view,
            );
        }
    }
}

#[cfg(not(all(target_os = "macos", not(ghostex_web))))]
pub(crate) fn attach_gpui_app_modal_window_to_main_window(
    window: &mut Window,
    _main_window_native_view: *mut std::ffi::c_void,
) {
    super::popup_frame::note_dialog_window(window);
}

pub(crate) struct GpuiAppToastWindow {
    pub(crate) app: gpui::WeakEntity<GhostexGpuiApp>,
    pub(crate) toasts: Vec<GpuiAppToast>,
    pub(crate) hovered_toast_id: Option<String>,
    /// Which button on a switch-request toast is currently hovered (`"primary"` or `"external"`),
    /// so its hotkey hint appears only while hovered.
    pub(crate) hovered_switch_button: Option<&'static str>,
    /// The chat the stack sat above in the last frame (window/toast/placement.rs).
    above: std::cell::Cell<Option<gpui::EntityId>>,
    /// The Settings window draws the stack ([`Self::drawn_by_settings`]).
    over_settings: bool,
    /// The window that drew the stack last, and whether in the sidebar ([`Self::note_place`]).
    drawn_in: Option<(gpui::WindowId, bool)>,
    /// The toasts opened to their whole text, the last opened one at the end.
    open: Vec<String>,
    /// The toasts that hid text when they were drawn closed, and which line has the arrow: the last
    /// one that was cut, 0 for the title and 1 for the detail. The sidebar's hide their detail.
    cut: std::collections::HashMap<String, usize>,
    /// The stack is only measured, with every toast closed (`ToastPlacement::closed_height`).
    measured_closed: std::cell::Cell<bool>,
    /// Escape closes an open toast, for as long as there is one.
    escape: Option<gpui::Subscription>,
    /// The keyboard on the lines (`render_text_press`).
    keyboard: TextKeyboard,
    /// Compact sidebar presentation: tighter padding, the description hidden until the toast is
    /// opened, and Undo as an icon button (native_sidebar/toasts.rs).
    compact_sidebar: std::cell::Cell<bool>,
}

/// Whether the keyboard is on a toast's lines: the toasts then wait for it as they do for the
/// pointer.
#[derive(Default)]
struct TextKeyboard {
    texts: std::collections::HashMap<String, gpui::FocusHandle>,
    on_one: bool,
}

impl GpuiAppToastWindow {
    pub(crate) fn set_toasts(&mut self, toasts: Vec<GpuiAppToast>, cx: &mut gpui::Context<Self>) {
        self.let_undo_clocks_run();
        let before = std::mem::replace(&mut self.toasts, toasts);
        // One that says something else now starts closed (`ToastTimes::replace`).
        let says = |toasts: &[GpuiAppToast], id: &String| {
            (toasts.iter().find(|toast| toast.id == *id)).map(|toast| toast.title.clone())
        };
        self.open
            .retain(|id| says(&before, id) == says(&self.toasts, id));
        if self.hovered_toast_id.as_ref().is_some_and(|hovered_id| {
            !self
                .toasts
                .iter()
                .any(|toast| toast.id.as_str() == hovered_id.as_str())
        }) {
            self.hovered_toast_id = None;
            self.tell_hold(cx);
        }
        if !self
            .toasts
            .iter()
            .any(|toast| toast.id == GPUI_SWITCH_REQUEST_TOAST_ID)
        {
            self.hovered_switch_button = None;
        }
        let toasts = &self.toasts;
        let there = |id: &String| toasts.iter().any(|toast| toast.id == *id);
        self.open.retain(there);
        self.cut.retain(|id, _| there(id));
        self.keyboard.texts.retain(|id, _| there(id));
        if self.open.is_empty() {
            self.escape = None;
        }
        cx.notify();
    }

    /// A toast that goes while the pointer is on it leaves its clock running: Cmd+Z goes by it too.
    /// `ToastTimes` stops the others again.
    fn let_undo_clocks_run(&self) {
        for clock in self.toasts.iter().filter_map(GpuiAppToast::undo_clock) {
            clock.hold(false);
        }
    }

    /// Opens the toast to its whole text, or closes it.
    ///
    /// CDXC:AppModal 2026-12-30 DECISION:
    /// User: "right now it expands without me clicking anything. It looks ugly how it's expanding by itself." A round button beside the × was tried first: "I hate the button to expand let's please just lightly indicate that clicking on the text will expand it when we hover (if there's something to expand". So where text is cut, the lines have a faint shade under the pointer and a click on them opens the toast. Then "i want stuff that indicates without hovering on them": a small arrow follows the cut text all the time, and turns over while the toast is open. It is part of the text, no button. The sidebar's toasts, which show their detail only when opened, have the same arrow in place of a button of their own. An open toast stays, grows downwards, and closes with another click or Escape.
    fn set_open(&mut self, toast_id: &str, open: bool, cx: &mut gpui::Context<Self>) {
        self.open.retain(|id| id != toast_id);
        if open {
            self.open.push(toast_id.to_string());
        }
        if self.open.is_empty() {
            self.escape = None;
        } else if self.escape.is_none() {
            let view = cx.weak_entity();
            self.escape = Some(cx.intercept_keystrokes(move |event, window, cx| {
                let key = &event.keystroke;
                if key.key != "escape" || key.modifiers.modified() {
                    return;
                }
                let here = Some(Window::window_handle(window).window_id());
                let closed = view.update(cx, |this, cx| {
                    let last = (this.drawn_in.map(|(window, _)| window) == here)
                        .then(|| this.open.last().cloned());
                    let last = last.flatten();
                    if let Some(id) = &last {
                        this.set_open(id, false, cx);
                    }
                    last.is_some()
                });
                if closed.unwrap_or(false) {
                    cx.stop_propagation();
                }
            }));
        }
        let (app, toast_id) = (self.app.clone(), toast_id.to_string());
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.set_app_toast_open(&toast_id, open, cx));
        });
        cx.notify();
    }

    fn note_cut(&mut self, toast_id: &str, line: Option<usize>, cx: &mut gpui::Context<Self>) {
        if line == self.cut.get(toast_id).copied() {
            return;
        }
        if let Some(line) = line {
            self.cut.insert(toast_id.to_string(), line);
        } else {
            self.cut.remove(toast_id);
        }
        cx.notify();
    }

    /// Tells the app whether the pointer or the keyboard is on this stack (`ToastTimes`).
    fn tell_hold(&self, cx: &mut gpui::Context<Self>) {
        let (app, stack) = (self.app.clone(), cx.entity_id());
        let held = self.hovered_toast_id.is_some() || self.keyboard.on_one;
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.hold_app_toasts(stack, held, cx));
        });
    }

    fn set_hovered_toast(&mut self, toast_id: &str, hovered: bool, cx: &mut gpui::Context<Self>) {
        if hovered == (self.hovered_toast_id.as_deref() == Some(toast_id)) {
            return;
        }
        // The pointer can be on the next toast before it leaves this one.
        self.hovered_toast_id = hovered.then(|| toast_id.to_string());
        if !hovered && toast_id == GPUI_SWITCH_REQUEST_TOAST_ID {
            self.hovered_switch_button = None;
        }
        self.tell_hold(cx);
        cx.notify();
    }

    /// The stack is drawn at `place`. When it went there from another window (Settings opened or
    /// closed over it), or from beside the rail into the sidebar or back, no leave comes from the
    /// old place; a pointer that is on a toast in the new one says so itself.
    fn note_place(&mut self, place: (gpui::WindowId, bool), cx: &mut gpui::Context<Self>) {
        if self.drawn_in.replace(place) != Some(place) && self.hovered_toast_id.take().is_some() {
            self.tell_hold(cx);
        }
    }

    /// Uses compact sidebar toast styling (tighter height, description hidden until clicked, Undo
    /// icon button below the status dot) when `compact` is true.
    pub(crate) fn set_compact_sidebar(&self, compact: bool) {
        self.compact_sidebar.set(compact);
    }

    /// Compact Undo icon button inside sidebar toasts, in the status dot's place under the pointer.
    fn render_chat_undo_icon(
        &self,
        toast_id: String,
        undo: GpuiChatUndoToast,
        colors: &GpuiAppToastColors,
        light: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let label = (undo.label.clone()).unwrap_or_else(|| ghostex_i18n::tr("Undo").to_owned());
        let app = self.app.clone();
        let tip = label.clone();
        let id = format!("ghostex-gpui-app-toast-undo-{toast_id}");
        toast_undo_icon_button(gpui::SharedString::from(id), colors, light)
            .role(gpui::Role::Button)
            .aria_label(label)
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |_this, _event, _window, cx| {
                cx.stop_propagation();
                let app = app.clone();
                let undo = undo.clone();
                let toast_id = toast_id.clone();
                cx.defer(move |cx| {
                    undo.run(cx);
                    let _ = app.update(cx, |app, cx| {
                        app.remove_gpui_app_toast(&toast_id, cx);
                    });
                });
            }))
            .into_any_element()
    }

    /// The word Undo, behind a thin divider, for a chat or collapsed-rail Undo toast (`GpuiChatUndoToast`).
    fn render_chat_undo_word(
        &self,
        toast_id: String,
        undo: GpuiChatUndoToast,
        colors: &GpuiAppToastColors,
        light: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let label = (undo.label.clone()).unwrap_or_else(|| ghostex_i18n::tr("Undo").to_owned());
        if undo.is_over() {
            return behind_divider(toast_word_over(label, colors), colors);
        }
        let app = self.app.clone();
        let id = format!("ghostex-gpui-app-toast-undo-{toast_id}");
        let word = toast_word(gpui::SharedString::from(id), label, colors, light)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |_this, _event, _window, cx| {
                cx.stop_propagation();
                let app = app.clone();
                let undo = undo.clone();
                let toast_id = toast_id.clone();
                cx.defer(move |cx| {
                    undo.run(cx);
                    let _ = app.update(cx, |app, cx| {
                        app.remove_gpui_app_toast(&toast_id, cx);
                    });
                });
            }));
        behind_divider(word, colors)
    }

    /// A part someone waits for: its mark on a card no larger than itself.
    fn render_first_use_part(
        &self,
        toast: &GpuiAppToast,
        action: &GpuiAppToastAction,
        colors: &GpuiAppToastColors,
        light: bool,
        frosted: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let app = self.app.clone();
        let action = action.clone();
        let hover_id = toast.id.clone();
        let mark = part_mark(
            format!("{}-mark", toast.id),
            &PartMark {
                says: toast.title.clone(),
                failed: !toast.in_progress(),
            },
            16.0,
            colors.title,
            GpuiAppToastLevel::Error.dot_color(light).into(),
            move |_, cx| {
                let app = app.clone();
                let action = action.clone();
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| app.run_gpui_app_toast_action(&action, cx));
                });
            },
        );
        div()
            .w_full()
            .flex()
            .justify_center()
            .pt(px(GPUI_APP_TOAST_CLOSE_OUTSET))
            .child(
                div()
                    .id(format!("ghostex-gpui-app-toast-wrapper-{}", toast.id))
                    .flex_none()
                    .occlude()
                    // Typing with the pointer on it is no leaving.
                    .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        this.set_hovered_toast(&hover_id, *hovered, cx);
                    }))
                    .child(toast_surface(colors, light, frosted).p(px(5.0)).child(mark)),
            )
            .into_any_element()
    }

    /// The lines of a toast whose text is cut: a click opens or closes them (`set_open`), and Tab
    /// reaches them.
    fn render_text_press(
        &self,
        toast_id: &str,
        open: bool,
        light: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let toast_id = toast_id.to_string();
        let ring = crate::app::window::native_modal_kit::ui_focus_ring_inset(chrome_ink());
        let label = if open { "Show less" } else { "Show more" };
        text_press(format!("ghostex-gpui-app-toast-open-{toast_id}"), light)
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(label).to_owned())
            .aria_expanded(open)
            .when_some(self.keyboard.texts.get(&toast_id), |press, text| {
                press.track_focus(text)
            })
            .focus_visible(move |press| press.shadow(ring.clone()))
            // The chat box keeps the keyboard.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_open(&toast_id, !open, cx);
            }))
            .into_any_element()
    }

    /// The × over the card's corner, shown while the toast is hovered.
    fn render_close_button(
        &self,
        toast_id: String,
        light: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let app = self.app.clone();
        div()
            .id(format!("ghostex-gpui-app-toast-dismiss-{toast_id}"))
            .absolute()
            .map(|button| {
                if super::round_close_button::close_buttons_on_left() {
                    button.left_0()
                } else {
                    button.right_0()
                }
            })
            .top(px(GPUI_APP_TOAST_CLOSE_TOP_INSET))
            .flex()
            .size(px(GPUI_APP_TOAST_CLOSE_SIZE))
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(gpui_app_toast_close_button_border_color(light))
            .bg(gpui_app_toast_close_button_color(light))
            .text_color(gpui_app_toast_close_button_icon_color(light))
            .cursor_default()
            .hover(move |this| this.bg(gpui_app_toast_close_button_hover_color(light)))
            .role(gpui::Role::Button)
            .aria_label("Dismiss toast")
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip("Dismiss toast").build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |_this, _event: &MouseUpEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let app = app.clone();
                    let toast_id = toast_id.clone();
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |app, cx| {
                            app.remove_gpui_app_toast(&toast_id, cx);
                        });
                    });
                }),
            )
            .child(super::round_close_button::round_close_x_icon(
                1.0,
                gpui_app_toast_close_button_icon_color(light),
            ))
            .into_any_element()
    }
}

/// Live formatted hotkey label for a switch-request toast button, read from settings and the
/// hotkey catalog on both desktop and gpui-web.
pub(crate) fn switch_request_hotkey_chord(action_id: &str) -> Option<String> {
    let default_key = ghostex_settings_catalog::hotkey_definition(action_id)?.default_key;
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    let key = snapshot
        .object()
        .get("hotkeys")
        .and_then(serde_json::Value::as_object)
        .and_then(|hotkeys| hotkeys.get(action_id))
        .and_then(serde_json::Value::as_str)
        .unwrap_or(default_key)
        .trim();
    (!key.is_empty()).then(|| key.to_string())
}

fn switch_request_hotkey_label(action_id: &str) -> Option<String> {
    let chord = switch_request_hotkey_chord(action_id)?;
    let platform = {
        #[cfg(ghostex_web)]
        {
            if crate::terminal_element::uses_macos_text_editing() {
                ghostex_settings_catalog::Platform::MacOs
            } else {
                ghostex_settings_catalog::Platform::Linux
            }
        }
        #[cfg(not(ghostex_web))]
        {
            ghostex_settings_catalog::Platform::current()
        }
    };
    let label = ghostex_settings_catalog::hotkey_label(&chord, platform);
    (!label.trim().is_empty()).then_some(label)
}

pub(crate) use super::round_close_button::{
    gpui_app_toast_close_button_border_color, gpui_app_toast_close_button_color,
    gpui_app_toast_close_button_hover_color, gpui_app_toast_close_button_icon_color,
};

impl Render for GpuiAppToastWindow {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let here = Window::window_handle(window).window_id();
        self.note_place((here, self.compact_sidebar.get()), cx);
        for id in self.cut.keys().chain(&self.open) {
            if !self.keyboard.texts.contains_key(id) {
                let text = cx.focus_handle().tab_index(0).tab_stop(true);
                self.keyboard.texts.insert(id.clone(), text);
            }
        }
        // Moving the keyboard draws the window again, so this sees it come and go.
        let on_one = (self.keyboard.texts.values()).any(|text| text.is_focused(window));
        if self.keyboard.on_one != on_one {
            self.keyboard.on_one = on_one;
            self.tell_hold(cx);
        }
        let hovered_toast_id = self.hovered_toast_id.clone();
        let light = chrome_uses_light_appearance();
        let colors = GpuiAppToastColors::resolve(light);
        let frosted = floating_glass_active(window);
        // The × overhangs the card's top-left corner on macOS (CDXC:AppModal 2026-11-10 in
        // window/round_close_button.rs), so each card leaves its outset on that side.
        let close_on_left = super::round_close_button::close_buttons_on_left();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(GPUI_APP_TOAST_WRAPPER_GAP))
            .children(self.toasts.iter().map(|toast| {
                if let Some(action @ GpuiAppToastAction::FirstUsePart { .. }) = &toast.action {
                    return self.render_first_use_part(toast, action, &colors, light, frosted, cx);
                }
                let toast_id = toast.id.clone();
                let hover_toast_id = toast.id.clone();
                let hovered = hovered_toast_id.as_deref() == Some(toast.id.as_str());
                // Masked in Broadcast mode, as `render_body` does; Copy details keeps the real text.
                let description = toast
                    .description
                    .as_deref()
                    .map(ghostex_i18n::tr_sent)
                    .map(crate::app::screenshot_mode::masked_string);
                let truncate_description_from_start =
                    toast.id == GPUI_SESSION_CHAT_FILE_OPENING_TOAST_ID;
                let dot = toast_dot(toast.level, light);
                let indicator = if toast.in_progress() {
                    // The chat agent fleet's working pulse (native_chat/agent_fleet.rs).
                    dot.with_throttled_animation(
                        gpui::ElementId::Name(format!("app-toast-working-{toast_id}").into()),
                        std::time::Duration::from_millis(1600),
                        |dot, phase| {
                            let progress = if phase < 0.5 {
                                phase * 2.0
                            } else {
                                (1.0 - phase) * 2.0
                            };
                            dot.opacity(1.0 - 0.65 * progress)
                        },
                    )
                    .into_any_element()
                } else {
                    dot.into_any_element()
                };
                let compact = self.compact_sidebar.get();
                let open = !self.measured_closed.get() && self.open.contains(&toast.id);
                // Beside a button they get one line each, ending in …, until the toast is opened.
                let has_button =
                    !compact && matches!(toast.action, Some(GpuiAppToastAction::ChatUndo(_)));
                let line = |line: gpui::Div| match (open, has_button) {
                    (true, _) => line,
                    (false, true) => one_line(line),
                    (false, false) if compact => line.text_ellipsis().line_clamp(2),
                    // Only a raw error is longer, which would reach past the window's top.
                    (false, false) => line.text_ellipsis().line_clamp(GPUI_APP_TOAST_MAX_LINES),
                };
                div()
                    .id(format!("ghostex-gpui-app-toast-wrapper-{toast_id}"))
                    .relative()
                    .w_full()
                    .pt(px(GPUI_APP_TOAST_CLOSE_OUTSET))
                    .map(|wrapper| {
                        if close_on_left {
                            wrapper.pl(px(GPUI_APP_TOAST_CLOSE_OUTSET))
                        } else {
                            wrapper.pr(px(GPUI_APP_TOAST_CLOSE_OUTSET))
                        }
                    })
                    .occlude()
                    // Typing with the pointer on it is no leaving.
                    .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        this.set_hovered_toast(&hover_toast_id, *hovered, cx);
                    }))
                    .child({
                        let card = if compact {
                            toast_surface_compact(&colors, light, frosted)
                        } else {
                            toast_surface(&colors, light, frosted)
                        };
                        let card = if let Some(GpuiAppToastAction::SwitchRequest(sr)) =
                            &toast.action
                        {
                            card.child(
                                self.render_switch_request_toast_content(
                                    toast, sr, &colors, light, cx,
                                ),
                            )
                            .child(Self::render_switch_request_countdown_bar(toast, sr, light))
                        } else {
                            // The sidebar's toasts say their detail only when they are opened.
                            let hides_detail = compact && description.is_some();
                            let arrow_line = self
                                .cut
                                .get(&toast.id)
                                .map(|line| if hides_detail && open { 1 } else { *line });
                            let mut texts = Vec::new();
                            let mut text = |line: gpui::Div, words: String, from_start: bool| {
                                let arrow = arrow_line == Some(texts.len());
                                // The arrow also stands after a line that isn't cut itself.
                                let words = match arrow && (open || from_start || hides_detail) {
                                    true => more_room(&words),
                                    false => words,
                                };
                                let line = match arrow && !open && !from_start {
                                    true => line.text_overflow(gpui::TextOverflow::Truncate(
                                        more_room("…").into(),
                                    )),
                                    false => line,
                                };
                                let text = gpui::StyledText::new(words.clone());
                                let layout = text.layout().clone();
                                texts.push((layout.clone(), words));
                                line.child(text).when(arrow, |line| {
                                    line.child(more_arrow(layout, open, &colors))
                                })
                            };
                            let title = text(
                                line(toast_title_line(&colors)),
                                crate::app::screenshot_mode::masked_string(ghostex_i18n::tr_sent(
                                    &toast.title,
                                )),
                                false,
                            );
                            let detail = description.filter(|_| open || !compact);
                            let detail = detail.map(|description| {
                                let detail = toast_detail_line(&colors);
                                let from_start = truncate_description_from_start && !open;
                                let detail = if from_start {
                                    detail
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_start()
                                } else {
                                    line(detail)
                                };
                                text(detail, description, from_start)
                            });
                            let press = (open || self.cut.contains_key(&toast.id))
                                .then(|| self.render_text_press(&toast.id, open, light, cx));
                            // What was cut is only known once the text has its room.
                            let (view, id) = (cx.entity(), toast.id.clone());
                            let seen = (!open).then(|| {
                                gpui::canvas(
                                    move |_, _, cx| {
                                        let cut = (texts.iter())
                                            .rposition(|(layout, words)| layout.text() != *words);
                                        let cut = if hides_detail { Some(0) } else { cut };
                                        cx.defer(move |cx| {
                                            view.update(cx, |this, cx| this.note_cut(&id, cut, cx));
                                        });
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_0()
                            });
                            let most = window.viewport_size().height * 0.6;
                            let undo = match &toast.action {
                                Some(GpuiAppToastAction::ChatUndo(undo)) => Some(&**undo),
                                _ => None,
                            };
                            let row = if compact {
                                let undo = undo.filter(|undo| !undo.is_over()).map(|undo| {
                                    self.render_chat_undo_icon(
                                        toast.id.clone(),
                                        undo.clone(),
                                        &colors,
                                        light,
                                        cx,
                                    )
                                });
                                let left = sidebar_toast_left_column(indicator, undo, hovered);
                                let most = open.then_some(most);
                                sidebar_toast_row(&toast.id, left, press, title, detail, most)
                            } else {
                                let undo = undo.map(|undo| {
                                    self.render_chat_undo_word(
                                        toast.id.clone(),
                                        undo.clone(),
                                        &colors,
                                        light,
                                        cx,
                                    )
                                });
                                match press {
                                    Some(press) if open => open_toast_row(
                                        &toast.id, indicator, press, title, detail, undo, most,
                                    ),
                                    press => toast_row(indicator, press, title, detail, undo),
                                }
                            };
                            card.child(row).children(seen)
                        };
                        card.children(
                            toast
                                .undo_clock()
                                .map(|clock| toast_countdown(clock, light, compact)),
                        )
                    })
                    .when(hovered, |toast_element| {
                        toast_element.child(self.render_close_button(toast_id, light, cx))
                    })
                    .into_any_element()
            }))
    }
}

#[cfg(test)]
mod repeat_tests {
    use super::*;

    fn toast(id: &str, level: GpuiAppToastLevel, title: &str, description: &str) -> GpuiAppToast {
        GpuiAppToast {
            id: id.to_string(),
            level,
            title: title.to_string(),
            description: Some(description.to_string()),
            copy_text: None,
            action: None,
            loading: false,
            persistent: false,
            duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
            epoch: 0,
        }
    }

    const TITLE: &str = "Account unavailable";
    const TEXT: &str =
        "“Fix login” (Claude) is on Claude account 3 (Work), which was removed from Ghostex.";

    #[test]
    fn the_same_warning_raised_while_shown_takes_the_shown_card() {
        let mut recent = Vec::new();
        let start = web_time::Instant::now();
        let first = gpui_app_toast_without_repeats_at(
            &mut recent,
            &[],
            toast("a", GpuiAppToastLevel::Warning, TITLE, TEXT),
            start,
        )
        .expect("the first one shows");
        let shown = vec![first];
        let repeat = gpui_app_toast_without_repeats_at(
            &mut recent,
            &shown,
            toast(
                "b",
                GpuiAppToastLevel::Warning,
                TITLE,
                &format!("  {TEXT} "),
            ),
            start + std::time::Duration::from_secs(2),
        )
        .expect("a repeat refreshes the card");
        assert_eq!(
            repeat.id, "a",
            "it replaces the shown toast instead of stacking"
        );
    }

    #[test]
    fn a_warning_repeated_after_it_closed_stays_quiet_until_it_stops_repeating() {
        let mut recent = Vec::new();
        let start = web_time::Instant::now();
        let at = |seconds| start + std::time::Duration::from_secs(seconds);
        let raise = |recent: &mut Vec<_>, id: &str, seconds| {
            gpui_app_toast_without_repeats_at(
                recent,
                &[],
                toast(id, GpuiAppToastLevel::Warning, TITLE, TEXT),
                at(seconds),
            )
        };
        assert!(raise(&mut recent, "a", 0).is_some());
        // Dismissed; the same refusal every 3 seconds stays quiet for as long as it repeats.
        for (index, seconds) in [3, 6, 9, 12, 15, 18].into_iter().enumerate() {
            assert!(
                raise(&mut recent, &format!("r{index}"), seconds).is_none(),
                "repeat at {seconds}s"
            );
        }
        // Raised again long after the last repeat: the user sees it once more.
        assert!(raise(&mut recent, "later", 60).is_some());
        // A different message is never held back.
        assert!(
            gpui_app_toast_without_repeats_at(
                &mut recent,
                &[],
                toast(
                    "other",
                    GpuiAppToastLevel::Warning,
                    TITLE,
                    "Something else."
                ),
                at(61),
            )
            .is_some()
        );
    }

    #[test]
    fn the_result_of_a_click_in_settings_always_shows_and_there_is_one() {
        let mut recent = Vec::new();
        let start = web_time::Instant::now();
        let mut raise = |shown: &[GpuiAppToast], text: &str, seconds| {
            gpui_app_toast_without_repeats_at(
                &mut recent,
                shown,
                toast(
                    GPUI_SETTINGS_RESULT_TOAST_ID,
                    GpuiAppToastLevel::Error,
                    TITLE,
                    text,
                ),
                start + std::time::Duration::from_secs(seconds),
            )
            .map(|toast| toast.id)
        };
        let result = || Some(GPUI_SETTINGS_RESULT_TOAST_ID.to_string());
        assert_eq!(raise(&[], TEXT, 0), result());
        // Closed, and the same save fails again.
        assert_eq!(raise(&[], TEXT, 3), result());
        // Another result while it stands takes its place.
        let standing = toast(
            GPUI_SETTINGS_RESULT_TOAST_ID,
            GpuiAppToastLevel::Error,
            TITLE,
            TEXT,
        );
        assert_eq!(raise(&[standing], "Something else.", 4), result());
        // The app says the same thing already: still one card.
        let other = toast("app", GpuiAppToastLevel::Error, TITLE, TEXT);
        assert_eq!(raise(&[other], TEXT, 5), Some("app".to_string()));
    }

    #[test]
    fn info_and_progress_toasts_are_not_held_back() {
        let mut recent = Vec::new();
        let start = web_time::Instant::now();
        let copied = || toast("c", GpuiAppToastLevel::Success, "Copied", "");
        assert!(gpui_app_toast_without_repeats_at(&mut recent, &[], copied(), start).is_some());
        assert!(
            gpui_app_toast_without_repeats_at(
                &mut recent,
                &[],
                GpuiAppToast {
                    id: "c2".to_string(),
                    ..copied()
                },
                start + std::time::Duration::from_secs(1),
            )
            .is_some()
        );
        let mut progress = toast("p", GpuiAppToastLevel::Info, "Committing", "");
        progress.persistent = true;
        let shown = vec![progress.clone()];
        let again = gpui_app_toast_without_repeats_at(
            &mut recent,
            &shown,
            GpuiAppToast {
                id: "p2".to_string(),
                ..progress
            },
            start,
        )
        .expect("progress toasts update by their own id");
        assert_eq!(again.id, "p2");
    }

    #[cfg(feature = "modal-demo-snapshot")]
    #[gpui::test]
    fn a_toast_that_changes_windows_no_longer_waits_for_the_pointer(cx: &mut gpui::TestAppContext) {
        let stack = cx.update(|cx| {
            cx.new(|_| GpuiAppToastWindow {
                app: gpui::WeakEntity::new_invalid(),
                toasts: vec![toast("a", GpuiAppToastLevel::Error, TITLE, TEXT)],
                hovered_toast_id: None,
                hovered_switch_button: None,
                above: Default::default(),
                over_settings: true,
                drawn_in: None,
                open: Vec::new(),
                cut: Default::default(),
                measured_closed: Default::default(),
                escape: None,
                keyboard: Default::default(),
                compact_sidebar: Default::default(),
            })
        });
        let hovered = |over_settings: bool, cx: &mut gpui::TestAppContext| {
            stack.update(cx, |stack, cx| {
                stack.set_hovered_toast("a", true, cx);
                stack.drawn_by_settings(over_settings, cx);
                stack.hovered_toast_id.is_some()
            })
        };
        // Another toast came or went: the pointer is still on this one.
        assert!(hovered(true, cx));
        assert!(!hovered(false, cx), "Settings closed");
        assert!(!hovered(true, cx), "Settings opened");
        let hovered = |window: u64, in_sidebar: bool, cx: &mut gpui::TestAppContext| {
            stack.update(cx, |stack, cx| {
                stack.set_hovered_toast("a", true, cx);
                stack.note_place((window.into(), in_sidebar), cx);
                stack.hovered_toast_id.is_some()
            })
        };
        hovered(1, false, cx);
        assert!(hovered(1, false, cx));
        assert!(!hovered(1, true, cx), "from the rail into the sidebar");
        assert!(!hovered(1, false, cx), "and back");
        assert!(!hovered(2, false, cx), "into another window");
    }
}
