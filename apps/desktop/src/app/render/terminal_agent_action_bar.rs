// The agent action bar that sits directly below an agent session's terminal
// body, replacing the floating top-right overlay cluster that used to be
// painted inside `terminal_element.rs`.
//
// Design: docs/2026-08-25/chat-terminal-buttons/option-1-mockup.html, frame
// "Terminal view — bare bottom bar". It is the chat composer's footer row
// replayed below the terminal with no composer box around it, so flipping a
// session between Chat and Terminal keeps the same controls in the same place.
//
// Layout discipline (ai/ui-rules.md "Native layout and hit-testing"): the bar is a
// normal sibling of the terminal body inside the pane's vertical flex, not an
// overlay. The terminal never renders underneath it, so no transparent shield,
// hit-test override, or synthetic routing is involved. The one element that
// does overlap the terminal is the "More actions" popup menu — a normal
// dismiss-on-outside-press menu surface, like the titlebar's dropdown panels —
// and it occludes only its own visible rectangle.

mod account_flyout;
mod dictation;
mod flyout_host;
pub(crate) use dictation::TerminalDictation;
pub(crate) use flyout_host::drop_unseen_terminal_bar_hosts;
mod menu_width;
mod model_pill;
mod palette;
mod skills_flyout;

use palette::*;

use gpui::AnyElement;
use gpui::BoxShadow;
use gpui::ClipboardItem;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Rgba;
use gpui::Styled as _;
use gpui::Window;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui::rgb;
use gpui::svg;
use gpui_component::h_flex;
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::tooltip::ManagedTooltipPlacement;

use crate::app::core::*;
use crate::app::helpers::agents_hub::workspace_tab_visuals::*;
use crate::app::helpers::os_cli::notifications::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::sidebar::command_id_helpers::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::sidebar_bridge_messages::*;
use crate::app::model::terminal_mount_slots::*;
use crate::app::model::terminal_session_state::*;
use crate::app::model::workspace_tree::*;
use crate::shared_settings;
use crate::terminal_element;

/*
Geometry is derived from the chat composer (apps/desktop/src/app/native_chat/composer.rs)
so the shared controls land on the same pixels when a session flips between Chat
and Terminal. It was measured from the React chat, whose shape the native composer
kept:

  wrapper `max-w-3xl px-4 pb-3`
  box `rounded-3xl border px-4`

so the composer's action row is inset 16 + 1 + 16 = 33px from the pane's side
edges and its centre line sits 12 + 1 + 10 + 16 = 39px above the pane's bottom
edge. A 44px-tall bar therefore needs a 17px bottom inset to put its buttons on
that same centre line.

The bar draws the composer's own rounded border around itself and uses the
app appearance for its raised pill and controls. It is the same hairline pill, at the
same width and the same side inset — only as tall as the controls inside it,
because there is no message field here to give it height.
*/
/// Tailwind `max-w-3xl` (48rem), the width the chat column centres to.
const TERMINAL_AGENT_BAR_MAX_CONTENT_WIDTH: f32 = 768.0;
/// The chat wrapper's `px-4`, applied outside the centred column just like it is.
const TERMINAL_AGENT_BAR_OUTER_PADDING: f32 = 16.0;
/// The composer box's `px-4`; its 1px border is drawn here too, so the controls
/// keep the same 17px total inset from the pill's outer edge.
const TERMINAL_AGENT_BAR_INNER_PADDING: f32 = 16.0;
const TERMINAL_AGENT_BAR_HEIGHT: f32 = 44.0;
const TERMINAL_AGENT_BAR_BOTTOM_INSET: f32 = 17.0;
/// `size-7` in the chat footer.
const TERMINAL_AGENT_BAR_BUTTON_SIZE: f32 = 28.0;
/// 25% under the chat footer's original `size-8` (32px), matching Send.
const TERMINAL_AGENT_BAR_ACCENT_BUTTON_SIZE: f32 = 24.0;
/// Chat Send's corners, scaled with the 24px control (was 8px on 32px).
const TERMINAL_AGENT_BAR_ACCENT_BUTTON_RADIUS: f32 = 6.0;
/// `gap-1.5` in the chat footer's action group.
const TERMINAL_AGENT_BAR_BUTTON_GAP: f32 = 6.0;
const TERMINAL_AGENT_BAR_ICON_SIZE: f32 = 16.0;
const TERMINAL_AGENT_BAR_MENU_ICON_SIZE: f32 = 14.0;
const TERMINAL_AGENT_BAR_MENU_SHORTCUT_SIZE: f32 = 11.0;
/// The diameter of a ⋯ menu row's badge (`BADGE_SIZE` in the chat's menu).
const TERMINAL_AGENT_BAR_MENU_BADGE_SIZE: f32 = 14.0;
/// The ⋯ menu is as wide as its rows need (`menu_width.rs`), between these.
const TERMINAL_AGENT_BAR_MENU_MIN_WIDTH: f32 = 200.0;
const TERMINAL_AGENT_BAR_MENU_MAX_WIDTH: f32 = 360.0;
/// Distance from the ⋯ button's top edge up to the menu's bottom edge.
const TERMINAL_AGENT_BAR_MENU_GAP: f32 = 6.0;

/*
Every glyph below is the Tabler outline icon the chat footer used from
`@tabler/icons-react`, shipped here as an asset file under
`apps/desktop/assets/titlebar/` (the crate's established icon pattern; see
`apps/desktop/src/assets.rs`). The mapping is one-for-one with the React chat's
composer actions, which the native chat footer kept:

  IconDots        → dots.svg          IconNote        → note.svg
  IconStackPush   → stack-push.svg    IconPaperclip   → paperclip.svg
  IconMaximize    → maximize.svg      IconMinimize    → minimize.svg
  IconEdit        → edit.svg          IconEyeOff      → eye-off.svg
  IconClock       → clock.svg         IconClockCheck  → clock-check.svg
  IconPencil      → pencil.svg
  IconGitBranch   → git-branch.svg    IconRefresh     → refresh.svg
  IconFileExport  → file-export.svg   IconCopy        → copy.svg

Two glyphs are deliberately not a Tabler import on the chat side either: Sleep
uses `moon.svg`, which `SleepMoonIcon` in that same file copies verbatim, and
the surface toggle is mirrored — chat shows `IconTerminal2` for "Terminal View",
so the terminal shows the message bubble for "Chat View".
*/
const TERMINAL_AGENT_BAR_MORE_ACTIONS_ICON: &str = "titlebar/dots.svg";
const TERMINAL_AGENT_BAR_SESSION_NOTE_ICON: &str = "titlebar/note.svg";
const TERMINAL_AGENT_BAR_MAXIMIZE_ICON: &str = "titlebar/maximize.svg";
const TERMINAL_AGENT_BAR_EXIT_MAXIMIZE_ICON: &str = "titlebar/minimize.svg";
const TERMINAL_AGENT_BAR_VERBOSE_MODE_ICON: &str = "titlebar/eye-off.svg";
const TERMINAL_AGENT_BAR_PROMPT_EDITOR_ICON: &str = "titlebar/edit.svg";
const TERMINAL_AGENT_BAR_ATTACH_PATH_ICON: &str = "titlebar/paperclip.svg";
const TERMINAL_AGENT_BAR_RENAME_ICON: &str = "titlebar/pencil.svg";
const TERMINAL_AGENT_BAR_SLEEP_ICON: &str = "titlebar/moon.svg";
const TERMINAL_AGENT_BAR_DELAYED_ACTIONS_ICON: &str = "titlebar/clock-check.svg";
const TERMINAL_AGENT_BAR_CLOSE_AFTER_DONE_ICON: &str = "titlebar/clock.svg";
const TERMINAL_AGENT_BAR_FORK_ICON: &str = "titlebar/git-branch.svg";
const TERMINAL_AGENT_BAR_FULL_RELOAD_ICON: &str = "titlebar/refresh.svg";
const TERMINAL_AGENT_BAR_STASHED_PROMPTS_ICON: &str = "titlebar/stack-push.svg";
const TERMINAL_AGENT_BAR_CHAT_VIEW_ICON: &str = "titlebar/message-circle.svg";
const TERMINAL_AGENT_BAR_DICTATE_ICON: &str = "titlebar/microphone.svg";
const TERMINAL_AGENT_BAR_STOP_DICTATING_ICON: &str = "titlebar/player-stop.svg";
const TERMINAL_AGENT_BAR_TRANSCRIBING_ICON: &str = "titlebar/loader2.svg";
const TERMINAL_AGENT_BAR_EXPORT_TRANSCRIPT_ICON: &str = "titlebar/file-export.svg";
const TERMINAL_AGENT_BAR_SWITCH_ACCOUNT_ICON: &str = "titlebar/switch-horizontal.svg";
const TERMINAL_AGENT_BAR_SKILLS_ICON: &str = "titlebar/sparkles.svg";
const TERMINAL_AGENT_BAR_SUBMENU_CHEVRON_ICON: &str = "titlebar/chevron-right.svg";
/// The Switch Account flyout: bottom-aligned with the menu (its row sits near the window's bottom,
/// so a flyout hung from the row would run off it), slightly wider for agent names. It opens to
/// the RIGHT of the menu, like the chat menu's submenus, and to the left only when the window has
/// no room on the right (the menu hugs the right edge).
const TERMINAL_AGENT_BAR_ACCOUNT_SUBMENU_WIDTH: f32 = 220.0;
/// Room the flyout keeps clear of the window's right edge before it flips to the left.
const TERMINAL_AGENT_BAR_FLYOUT_WINDOW_MARGIN: f32 = 8.0;
const TERMINAL_AGENT_BAR_ACCOUNT_SUBMENU_GAP: f32 = 4.0;
const TERMINAL_AGENT_BAR_COPY_SESSION_ID_ICON: &str = "titlebar/copy.svg";

/// Which pane surface a bar belongs to. One variant today; it stays an enum because the popped-out
/// view window phase 4 adds is the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalAgentBarSurface {
    AgentsPane(WorkspacePaneId),
}

impl TerminalAgentBarSurface {
    fn element_id_suffix(self, session_id: TerminalSessionId) -> String {
        match self {
            Self::AgentsPane(pane_id) => format!("agents-{}-{}", pane_id.0, session_id.0),
        }
    }
}

/// One control on the bar or one row in its ⋯ menu. Every enabled variant routes
/// into the pre-existing `TerminalViewEvent` flow, so the actions the old
/// overlay cluster performed are unchanged.
///
/// `VerboseMode` is the one variant with no terminal behaviour at all. It is
/// here so the ⋯ menu is row-for-row the chat composer's menu, and it renders
/// disabled (see [`GhostexGpuiApp::terminal_agent_bar_action_disabled_reason`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalAgentBarAction {
    ToggleMenu,
    SessionNote,
    StashPrompt,
    StashedPrompts,
    AttachPath,
    Maximize,
    Dictate,
    ToggleChatView,
    PromptEditor,
    VerboseMode,
    DelayedActions,
    CloseAfterDone,
    Rename,
    Sleep,
    Fork,
    FullReload,
    /// CDXC:AgentProviders 2026-09-03: opens the same-family account flyout
    /// instead of emitting a terminal event; the pick is dispatched to the
    /// Rust store with the agent id (gx_store/terminal_lifecycle/runtime_actions.rs). Hidden when the session has no
    /// compatible account.
    SwitchAccount,
    /// Opens the Skills flyout (`skills_flyout.rs`).
    Skills,
    ExportTranscript,
}

impl TerminalAgentBarAction {
    fn id_slug(self) -> &'static str {
        match self {
            Self::ToggleMenu => "more-actions",
            Self::SessionNote => "session-note",
            Self::StashPrompt => "stash-prompt",
            Self::StashedPrompts => "stashed-prompts",
            Self::AttachPath => "attach-path",
            Self::Maximize => "maximize",
            Self::Dictate => "dictate",
            Self::ToggleChatView => "chat-view",
            Self::PromptEditor => "prompt-editor",
            Self::VerboseMode => "verbose-mode",
            Self::DelayedActions => "delayed-actions",
            Self::CloseAfterDone => "close-after-done",
            Self::Rename => "rename",
            Self::Sleep => "sleep",
            Self::Fork => "fork",
            Self::FullReload => "full-reload",
            Self::SwitchAccount => "switch-account",
            Self::Skills => "skills",
            Self::ExportTranscript => "export-transcript",
        }
    }

    /// Label plus the hotkey action id the shared tooltip resolver reads, so the
    /// bar shows the same "Label (⌘R)" strings the overlay cluster did.
    fn label_and_hotkey_action_id(self) -> (&'static str, &'static str) {
        match self {
            Self::ToggleMenu => ("More actions", "toggleAgentActions"),
            Self::SessionNote => ("Note", "sessionNote"),
            Self::StashPrompt => ("Stash Prompt", "stashPrompt"),
            Self::StashedPrompts => ("Saved prompts", "stashedPrompts"),
            Self::AttachPath => ("Attach a file or folder", "attachFileOrFolder"),
            Self::Maximize => (
                "Maximize pane",
                terminal_element::TERMINAL_OVERLAY_FOCUS_MODE_HOTKEY_ACTION_ID,
            ),
            Self::Dictate => ("Dictate", ""),
            Self::ToggleChatView => ("Chat View", "toggleChatView"),
            Self::PromptEditor => ("Prompt Editor", "promptEditor"),
            Self::VerboseMode => ("Verbose mode", ""),
            Self::DelayedActions => ("Delayed Send", "delayedSend"),
            Self::CloseAfterDone => ("Close After Done", "closeAfterDone"),
            Self::Rename => ("Rename", "renameActiveSession"),
            Self::Sleep => ("Sleep", "sleepFocusedSession"),
            Self::Fork => ("Fork", "forkSession"),
            Self::FullReload => ("Full Reload", "reloadSession"),
            Self::SwitchAccount => ("Switch Account", ""),
            Self::Skills => ("Skills", ""),
            Self::ExportTranscript => ("Export", "exportTranscript"),
        }
    }

    fn icon_path(self) -> &'static str {
        match self {
            Self::ToggleMenu => TERMINAL_AGENT_BAR_MORE_ACTIONS_ICON,
            Self::SessionNote => TERMINAL_AGENT_BAR_SESSION_NOTE_ICON,
            Self::StashPrompt => TERMINAL_AGENT_BAR_STASHED_PROMPTS_ICON,
            Self::StashedPrompts => TERMINAL_AGENT_BAR_STASHED_PROMPTS_ICON,
            Self::AttachPath => TERMINAL_AGENT_BAR_ATTACH_PATH_ICON,
            Self::Maximize => TERMINAL_AGENT_BAR_MAXIMIZE_ICON,
            Self::Dictate => TERMINAL_AGENT_BAR_DICTATE_ICON,
            Self::ToggleChatView => TERMINAL_AGENT_BAR_CHAT_VIEW_ICON,
            Self::PromptEditor => TERMINAL_AGENT_BAR_PROMPT_EDITOR_ICON,
            Self::VerboseMode => TERMINAL_AGENT_BAR_VERBOSE_MODE_ICON,
            Self::DelayedActions => TERMINAL_AGENT_BAR_DELAYED_ACTIONS_ICON,
            Self::CloseAfterDone => TERMINAL_AGENT_BAR_CLOSE_AFTER_DONE_ICON,
            Self::Rename => TERMINAL_AGENT_BAR_RENAME_ICON,
            Self::Sleep => TERMINAL_AGENT_BAR_SLEEP_ICON,
            Self::Fork => TERMINAL_AGENT_BAR_FORK_ICON,
            Self::FullReload => TERMINAL_AGENT_BAR_FULL_RELOAD_ICON,
            Self::SwitchAccount => TERMINAL_AGENT_BAR_SWITCH_ACCOUNT_ICON,
            Self::Skills => TERMINAL_AGENT_BAR_SKILLS_ICON,
            Self::ExportTranscript => TERMINAL_AGENT_BAR_EXPORT_TRANSCRIPT_ICON,
        }
    }

    /// A row that opens a flyout beside the menu instead of acting, drawn with a chevron.
    fn opens_flyout(self) -> bool {
        matches!(self, Self::SwitchAccount | Self::Skills)
    }

    fn icon_size(self) -> f32 {
        match self {
            Self::PromptEditor => 13.5,
            _ => TERMINAL_AGENT_BAR_ICON_SIZE,
        }
    }

    fn request(self) -> Option<terminal_element::TerminalAgentActionRequest> {
        use terminal_element::TerminalAgentActionRequest as Request;

        match self {
            Self::SessionNote => Some(Request::SessionNote),
            Self::StashPrompt => Some(Request::StashPrompt),
            Self::StashedPrompts => Some(Request::StashedPrompts),
            Self::ToggleChatView => Some(Request::ToggleChatView),
            Self::DelayedActions => Some(Request::DelayedActions),
            Self::CloseAfterDone => Some(Request::CloseAfterDone),
            Self::Rename => Some(Request::Rename),
            Self::Sleep => Some(Request::Sleep),
            Self::Fork => Some(Request::Fork),
            Self::FullReload => Some(Request::FullReload),
            Self::ExportTranscript => Some(Request::ExportTranscript),
            Self::ToggleMenu
            | Self::AttachPath
            | Self::Maximize
            | Self::Dictate
            | Self::PromptEditor
            | Self::SwitchAccount
            | Self::Skills
            | Self::VerboseMode => None,
        }
    }
}

/*
The ⋯ menu, top to bottom. It is the chat composer's menu row for row, in the
same order, with the same icons and the same shortcut column; see
`apps/desktop/src/app/native_chat/actions.rs`, whose expanded menu
renders a "Chat" group of Verbose mode and Delayed actions, then the host's
Close After Done action, then the host's "Agent" group, then the host's
remaining actions in host-list order under no heading at all. The headings themselves come from
[`terminal_agent_bar_menu_group_heading`], keyed off the row that opens each
block. Prompt editor is intentionally absent because its accent button is always
visible immediately beside the menu. Saved prompts is the one terminal-only row (see
the decision on `render_terminal_agent_action_bar`); Session note, Skills, Stash prompt
and Export are in the chat's order.
*/
const TERMINAL_AGENT_BAR_MENU_ROWS: &[Option<TerminalAgentBarAction>] = &[
    Some(TerminalAgentBarAction::VerboseMode),
    Some(TerminalAgentBarAction::DelayedActions),
    Some(TerminalAgentBarAction::CloseAfterDone),
    Some(TerminalAgentBarAction::SessionNote),
    None,
    Some(TerminalAgentBarAction::Rename),
    Some(TerminalAgentBarAction::Sleep),
    Some(TerminalAgentBarAction::Fork),
    // Full reload sits directly above Switch Account, which is Full reload
    // under another same-family agent configuration; both above Export.
    Some(TerminalAgentBarAction::FullReload),
    Some(TerminalAgentBarAction::SwitchAccount),
    None,
    // Second from the bottom, as in the chat's More actions menu.
    Some(TerminalAgentBarAction::Skills),
    Some(TerminalAgentBarAction::StashPrompt),
    Some(TerminalAgentBarAction::StashedPrompts),
    Some(TerminalAgentBarAction::ExportTranscript),
];

impl GhostexGpuiApp {
    pub(crate) fn agents_sidebar_session_for_terminal(
        &self,
        session_id: TerminalSessionId,
    ) -> Option<&GpuiSidebarWorkspaceTabSession> {
        let key = match self.agents_chat_local_key_for_session(session_id) {
            Some(key) => GpuiWorkspaceTerminalSessionKey::Local(key),
            None => GpuiWorkspaceTerminalSessionKey::Remote(
                self.agents_chat_remote_key_for_session(session_id)?,
            ),
        };
        self.sidebar_gxserver_presentation_focus_state
            .active_project_tab_sessions
            .as_deref()?
            .iter()
            .find(|session| session.key == key)
    }

    /// The Agents-view pane bar. `None` for panes that are not showing an agent
    /// session's terminal, which is also every pane whose body is a chat
    /// surface (the chat composer carries these controls itself) or a native
    /// libghostty view (a GPUI-painted popup cannot draw above an AppKit host).
    pub(crate) fn render_agents_pane_terminal_agent_action_bar(
        &self,
        leaf: &WorkspaceLeaf,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let session_id = leaf.tab_group.active_session_id()?;
        self.render_terminal_agent_action_bar(
            TerminalAgentBarSurface::AgentsPane(leaf.pane_id),
            session_id,
            cx,
        )
    }

    /// CDXC:SessionChat 2026-10-29 DECISION:
    /// User: "Please unify the order of the buttons shown at the bottom right here for the terminal view and the chat view. Let's take the chat view as the source of truth." and then "also please make the shown sessions and the ones placed inside the More Actions menu match, there's more buttons on terminal side currently".
    /// The bar shows what the chat composer shows, in its order (`native_chat/toolbar.rs`, `COMPOSER_CONTROLS`, then Dictate, then Send): More, Attach, Maximize, the view toggle (Chat View here, where the chat has Terminal View), Dictate, and the main action last (Prompt editor, in Send's slot). Everything else is a ⋯ menu row in the chat menu's order (`TERMINAL_AGENT_BAR_MENU_ROWS`): Session note after Close After Done, where the chat folds its toolbar controls, and Stash prompt after Skills, with the note's "1" and the stash count as a badge after the row's label (the chat's Stash prompt row does the same). Saved prompts is a terminal-only row under Stash prompt: the chat opens them from Stash prompt when its box is empty, and a terminal cannot see its prompt box.
    /// User, on the chat's More menu getting the note too (Q729, "Yes, add it"): the chat's menu gets a Session note row after Close After Done, opening the same note dialog as this one, with the same "1" badge, on the computer and the phone (`native_chat/actions.rs`, the phone's `composer/menus.ts`). So both menus now carry it; only Saved prompts stays terminal-only.
    fn render_terminal_agent_action_bar(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        if self.agents_chat_mode_sessions.contains(&session_id) {
            return None;
        }
        // CDXC:Terminal 2026-09-25 WHY:
        // The bar's data (agent name, icon, session id) and a respawned viewer can lag a frame behind a session switch. Rendering no bar for that frame grew the terminal body by the bar's height, which resized the session grid and ran the whole claim, dump and redraw pipeline twice per switch.
        // A running session whose bar has rendered once in this project reserves the bar's height with an invisible spacer while its data lags. Sleeping and other non-running bodies never reserve it, and a project switch forgets the set because session ids are project-local.
        let reserve_bar = self.terminal_agent_bar_sessions.contains(&session_id)
            && self
                .agents_workspace
                .session(session_id)
                .is_some_and(|session| {
                    session.presentation_state == TerminalSessionPresentationState::Running
                });
        if !self.agents_gpui_engine_terminals.contains_key(&session_id) {
            return reserve_bar.then(|| Self::reserved_terminal_agent_bar(surface, session_id));
        }
        let Some(presentation_session) = self.agents_sidebar_session_for_terminal(session_id)
        else {
            return reserve_bar.then(|| Self::reserved_terminal_agent_bar(surface, session_id));
        };
        let agent_name = terminal_agent_bar_agent_name(presentation_session);
        let agent_session_id = presentation_session
            .agent_session_id
            .as_deref()
            .map(str::trim)
            .filter(|agent_session_id| !agent_session_id.is_empty());
        if agent_name.is_none()
            && presentation_session.agent_icon.is_none()
            && agent_session_id.is_none()
        {
            return reserve_bar.then(|| Self::reserved_terminal_agent_bar(surface, session_id));
        }
        // While agents in the terminal are hidden (CDXC:Experience 2026-12-27 in
        // packages/settings-catalog/src/agents_in_terminal.rs), an agent the user typed into a
        // terminal of their own is just that terminal. An open chat of an agent that only runs in a
        // terminal keeps its bar until it is closed.
        if presentation_session
            .agent_icon
            .as_deref()
            .is_some_and(|icon| {
                let settings = shared_settings::shared_sidebar_settings_snapshot();
                !ghostex_settings_catalog::agents_in_terminal::shown(settings.object())
                    && ghostex_settings_catalog::agents_in_terminal::runs_native(
                        settings.object(),
                        icon,
                    ) == Some(true)
            })
        {
            return None;
        }
        if !self.terminal_agent_bar_sessions.contains(&session_id) {
            // Rendering only reads the app; the set is updated right after this frame.
            let app = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, _| {
                    app.terminal_agent_bar_sessions.insert(session_id);
                });
            });
        }
        let full_session_id = agent_session_id.map(str::to_string);
        let menu_open = self.agents_terminal_action_bar_menu_session == Some(session_id);
        let suffix = surface.element_id_suffix(session_id);

        Some(
            h_flex()
                .id(format!("ghostex-gpui-terminal-agent-bar-{suffix}"))
                .flex_shrink_0()
                .w_full()
                .justify_center()
                .px(px(TERMINAL_AGENT_BAR_OUTER_PADDING))
                .pb(px(TERMINAL_AGENT_BAR_BOTTOM_INSET))
                .child(
                    h_flex()
                        .w_full()
                        .max_w(px(TERMINAL_AGENT_BAR_MAX_CONTENT_WIDTH
                            - 2.0 * TERMINAL_AGENT_BAR_OUTER_PADDING))
                        .h(px(TERMINAL_AGENT_BAR_HEIGHT))
                        .px(px(TERMINAL_AGENT_BAR_INNER_PADDING))
                        .rounded_full()
                        .border_1()
                        .border_color(terminal_agent_bar_border_color())
                        .bg(terminal_agent_bar_background())
                        .items_center()
                        .gap(px(TERMINAL_AGENT_BAR_BUTTON_GAP))
                        .when_some(full_session_id, |this, full_session_id| {
                            this.child(terminal_agent_bar_session_id(full_session_id, &suffix, cx))
                        })
                        .when_some(
                            self.render_terminal_agent_bar_model_pill(session_id, &suffix, cx),
                            |this, pill| this.child(pill),
                        )
                        .child(div().flex_1().min_w_0())
                        .child(self.render_terminal_agent_bar_menu_anchor(
                            surface, session_id, menu_open, &suffix, cx,
                        ))
                        .child(self.render_terminal_agent_bar_icon_button(
                            surface,
                            session_id,
                            TerminalAgentBarAction::AttachPath,
                            &suffix,
                            None,
                            cx,
                        ))
                        .child(self.render_terminal_agent_bar_icon_button(
                            surface,
                            session_id,
                            TerminalAgentBarAction::Maximize,
                            &suffix,
                            None,
                            cx,
                        ))
                        .child(self.render_terminal_agent_bar_icon_button(
                            surface,
                            session_id,
                            TerminalAgentBarAction::ToggleChatView,
                            &suffix,
                            agent_name.as_deref(),
                            cx,
                        ))
                        .when(dictation::TERMINAL_DICTATION, |this| {
                            this.child(self.render_terminal_agent_bar_icon_button(
                                surface,
                                session_id,
                                TerminalAgentBarAction::Dictate,
                                &suffix,
                                None,
                                cx,
                            ))
                        })
                        .child(terminal_agent_bar_accent_button(
                            surface,
                            session_id,
                            TerminalAgentBarAction::PromptEditor,
                            &suffix,
                            self.configured_tooltip_delay(),
                            cx,
                        )),
                )
                .into_any_element(),
        )
    }

    /*
    What a control looks like right now. Maximize varies with pane state, and
    Chat View varies with agent support and session readiness; the rest resolve
    to their static label/icon. Keeping all of them on one path means a control
    can never be drawn enabled while its handler refuses to run it, which is the
    failure the old hard-coded `is_enabled` list invited.

    Maximize is the workspace's reversible pane Focus mode.
    */
    fn terminal_agent_bar_action_state(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        action: TerminalAgentBarAction,
        agent_name: Option<&str>,
    ) -> TerminalAgentBarActionState {
        let (label, hotkey_action_id) = action.label_and_hotkey_action_id();
        let mut state = TerminalAgentBarActionState {
            disabled_reason: None,
            hotkey_action_id,
            icon_path: action.icon_path(),
            label,
            tooltip_override: None,
        };
        match action {
            TerminalAgentBarAction::VerboseMode => {
                // Verbose mode chooses how much of a turn the chat transcript
                // renders. A terminal shows the agent's own output verbatim, so
                // there is nothing for it to expand or collapse.
                state.disabled_reason = Some("chat view only".to_string());
            }
            TerminalAgentBarAction::ToggleChatView => {
                if self
                    .agents_session_chat_transcript_agent(session_id)
                    .is_none()
                {
                    let agent_name = agent_name.unwrap_or("This agent");
                    let in_box = self.agents_session_chat_view_unavailable(session_id);
                    state.disabled_reason = Some(if in_box {
                        format!(
                            "{agent_name} runs in a cloud box\nChat View needs the agent on this computer"
                        )
                    } else {
                        format!(
                            "{agent_name} isn't supported by Ghostex Chat View yet\nOnly {} are supported\nPlease request other agents on X or the Discord",
                            ghostex_gx_core::protocol::session_chat_agent_names_text()
                        )
                    });
                } else if !self.agents_session_chat_eligible(session_id) {
                    // CDXC:AgentHooks 2026-09-03: the session id Chat
                    // View needs arrives through the agent's Ghostex hook, so
                    // "not eligible" means that hook has not reported — either
                    // it is not installed or the CLI is not running it. Say
                    // that, instead of telling a user whose hooks are installed
                    // to install them.
                    let agent_name = agent_name.unwrap_or("this agent");
                    state.tooltip_override = Some(format!(
                        "{agent_name} hasn't reported its session to Ghostex yet\nChat View needs the {agent_name} hooks installed and running\nClick to check them in Settings > Agents"
                    ));
                }
            }
            TerminalAgentBarAction::Dictate => match self.terminal_dictation_state(session_id) {
                dictation::TerminalDictationState::Recording => {
                    state.icon_path = TERMINAL_AGENT_BAR_STOP_DICTATING_ICON;
                    state.label = "Stop dictating";
                }
                dictation::TerminalDictationState::Transcribing => {
                    state.icon_path = TERMINAL_AGENT_BAR_TRANSCRIBING_ICON;
                    state.label = "Transcribing… click to cancel (the recording is kept)";
                }
                dictation::TerminalDictationState::Idle => {
                    state.label = "Dictate (right-click: Transcribe previous)";
                }
            },
            TerminalAgentBarAction::Maximize => {
                let TerminalAgentBarSurface::AgentsPane(pane_id) = surface;
                if self.agents_workspace.focus_mode_pane == Some(pane_id) {
                    state.icon_path = TERMINAL_AGENT_BAR_EXIT_MAXIMIZE_ICON;
                    state.label = "Exit maximize";
                } else if self.agents_workspace.focus_mode_eligible_leaf_count() <= 1 {
                    state.disabled_reason = Some("Session is not in a split pane".to_string());
                }
            }
            _ => {}
        }
        state
    }

    fn terminal_agent_bar_action_enabled(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        action: TerminalAgentBarAction,
    ) -> bool {
        let agent_name = self
            .agents_sidebar_session_for_terminal(session_id)
            .and_then(terminal_agent_bar_agent_name);
        self.terminal_agent_bar_action_state(surface, session_id, action, agent_name.as_deref())
            .disabled_reason
            .is_none()
    }

    /// The ⋯ button plus, when open, its popup menu. The menu is an absolutely
    /// positioned child of this 28px anchor, exactly like the design
    /// reference's `.menu-anchor`, so it opens upward from the button with no
    /// coordinate arithmetic and stays clipped to the pane.
    fn render_terminal_agent_bar_menu_anchor(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        menu_open: bool,
        suffix: &str,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .flex_shrink_0()
            .size(px(TERMINAL_AGENT_BAR_BUTTON_SIZE))
            .child(self.render_terminal_agent_bar_icon_button(
                surface,
                session_id,
                TerminalAgentBarAction::ToggleMenu,
                suffix,
                None,
                cx,
            ))
            .when(menu_open, |this| {
                // Dismissal lives on the anchor, not the menu: the ⋯ button is
                // inside the anchor, so its own click never counts as an
                // outside press and the toggle keeps working. The menu and its
                // flyout are drawn outside the 28px anchor, so GPUI reports a
                // press on them as outside too, in the capture phase, before
                // the row's own handler: the Switch Account row, which must
                // keep the menu up, closed it. A press inside the menu or the
                // flyout is therefore not a dismissal; the rows close the menu
                // themselves when they should.
                let menu_bounds = self.agents_terminal_action_bar_menu_measure.clone();
                let flyout_bounds = TerminalBarPopupBounds::default();
                let (inside_menu, inside_flyout) = (menu_bounds.clone(), flyout_bounds.clone());
                this.on_mouse_down_out(cx.listener(
                    move |this, event: &MouseDownEvent, _window, cx| {
                        if inside_menu.get().0.contains(&event.position)
                            || inside_flyout.get().contains(&event.position)
                        {
                            return;
                        }
                        this.close_terminal_agent_action_bar_menu(cx);
                    },
                ))
                .child(self.render_terminal_agent_bar_menu(
                    surface,
                    session_id,
                    suffix,
                    &menu_bounds,
                    &flyout_bounds,
                    cx,
                ))
            })
            .into_any_element()
    }

    fn render_terminal_agent_bar_menu(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        suffix: &str,
        menu_bounds: &TerminalBarMenuMeasure,
        flyout_bounds: &TerminalBarPopupBounds,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        // Where the menu was last painted and how wide the window was: the flyout opens to the
        // right unless it would run past the window's right edge. Nothing is measured on the
        // frame the menu first opens, and the flyout cannot be open yet, so it starts on the right.
        let (painted_menu, window_width) = menu_bounds.get();
        let menu_width = self.terminal_agent_bar_menu_width(
            surface,
            session_id,
            self.terminal_agent_bar_has_switch_account(session_id),
            cx,
        );
        // Under window glass this copy is invisible and holds the menu's place, size and
        // click-away bounds, and the menu draws in a frosted host of its own
        // (CDXC:AppModal 2026-10-29 in terminal_agent_action_bar/flyout_host.rs).
        let host = flyout_host::terminal_bar_menu_host_probe(surface, session_id, suffix, cx);
        let mut menu = div()
            .id(format!("ghostex-gpui-terminal-agent-bar-menu-{suffix}"))
            .absolute()
            .right_0()
            .bottom(px(
                TERMINAL_AGENT_BAR_BUTTON_SIZE + TERMINAL_AGENT_BAR_MENU_GAP
            ))
            .w(px(menu_width))
            .font_family(crate::ui_fonts::UI_FONT)
            .flex()
            .flex_col()
            .p(px(5.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(terminal_agent_bar_menu_border())
            .map(|menu| {
                // Over an art theme the menu shows the blurred artwork under its colour
                // (helpers/floating_glass.rs).
                match terminal_agent_bar_menu_backdrop() {
                    Some(backdrop) => menu.bg(gpui::transparent_black()).child(backdrop),
                    None => menu.bg(terminal_agent_bar_menu_background()),
                }
            })
            .shadow(vec![
                BoxShadow::new(
                    px(0.0),
                    px(10.0),
                    Rgba {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.45,
                    }
                    .into(),
                )
                .blur_radius(px(22.0)),
            ])
            .occlude()
            .child(terminal_agent_bar_menu_probe(menu_bounds))
            .children(
                self.render_terminal_agent_bar_menu_rows(surface, session_id, suffix, None, cx),
            )
            .when_some(host, |this, host| this.opacity(0.0).child(host));
        if let Some(flyout) = self.render_terminal_agent_bar_inline_flyout(
            surface,
            session_id,
            menu_width,
            painted_menu,
            window_width,
            flyout_bounds,
            suffix,
            cx,
        ) {
            menu = menu.child(flyout);
        }
        menu.into_any_element()
    }

    /// Whether the ⋯ menu has a Switch Account row. The chat's menu rule: Claude and Codex
    /// sessions switch between saved accounts, every other agent between the daemon's
    /// switchable-agent rows.
    fn terminal_agent_bar_has_switch_account(&self, session_id: TerminalSessionId) -> bool {
        self.terminal_agent_bar_account_target(session_id).is_some()
            || self
                .agents_sidebar_session_for_terminal(session_id)
                .is_some_and(|session| !session.switchable_agents.is_empty())
    }

    /// The ⋯ menu's rows, group labels and separators. `hosted_parent` is the bar's window when
    /// they draw in the menu's frosted host.
    fn render_terminal_agent_bar_menu_rows(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        suffix: &str,
        hosted_parent: Option<gpui::AnyWindowHandle>,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let is_orchestrator = self
            .agents_sidebar_session_for_terminal(session_id)
            .is_some_and(|session| session.is_orchestrator);
        let has_switch_account = self.terminal_agent_bar_has_switch_account(session_id);
        // A Native chat offers no Sleep (CDXC:SessionSleep 2026-11-27 in focus/agents_tab_actions.rs).
        let native_chat = self
            .agents_chat_local_key_for_session(session_id)
            .is_some_and(|key| {
                self.gx_store
                    .core
                    .presentation()
                    .is_native_chat_local_session(&key.project_id, &key.session_id)
            });
        let mut rows = Vec::new();
        for row in TERMINAL_AGENT_BAR_MENU_ROWS {
            match row {
                Some(action) => {
                    if *action == TerminalAgentBarAction::Sleep && native_chat {
                        continue;
                    }
                    if *action == TerminalAgentBarAction::SwitchAccount && !has_switch_account {
                        continue;
                    }
                    if *action == TerminalAgentBarAction::CloseAfterDone && is_orchestrator {
                        continue;
                    }
                    if *action == TerminalAgentBarAction::SessionNote
                        && !crate::app::session_notes::session_notes_on()
                    {
                        continue;
                    }
                    // The two Staff picks while off (CDXC:DelayedSend 2026-11-28 in the catalog).
                    if *action == TerminalAgentBarAction::DelayedActions
                        && !crate::app::delayed_actions::delayed_send_on()
                    {
                        continue;
                    }
                    if *action == TerminalAgentBarAction::CloseAfterDone
                        && !crate::app::delayed_actions::close_after_done_on()
                    {
                        continue;
                    }
                    if let Some(heading) = terminal_agent_bar_menu_group_heading(*action) {
                        rows.push(terminal_agent_bar_menu_group_label(heading));
                    }
                    rows.push(self.render_terminal_agent_bar_menu_item(
                        surface,
                        session_id,
                        *action,
                        suffix,
                        hosted_parent,
                        cx,
                    ));
                }
                None => rows.push(if hosted_parent.is_some() {
                    div()
                        .h(px(1.0))
                        .mx(px(4.0))
                        .my(px(5.0))
                        .bg(titlebar_popup_menu_border_color())
                        .into_any_element()
                } else {
                    terminal_agent_bar_menu_separator()
                }),
            }
        }
        rows
    }

    /// Invisible spacer with the bar's exact layout height: while the bar's
    /// data lags behind the selection, the terminal body keeps its row count
    /// instead of growing for one frame and reflowing the session grid.
    fn reserved_terminal_agent_bar(
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
    ) -> AnyElement {
        let suffix = surface.element_id_suffix(session_id);
        h_flex()
            .id(format!("ghostex-gpui-terminal-agent-bar-reserved-{suffix}"))
            .flex_shrink_0()
            .w_full()
            .justify_center()
            .px(px(TERMINAL_AGENT_BAR_OUTER_PADDING))
            .pb(px(TERMINAL_AGENT_BAR_BOTTOM_INSET))
            .child(
                h_flex()
                    .w_full()
                    .max_w(px(TERMINAL_AGENT_BAR_MAX_CONTENT_WIDTH
                        - 2.0 * TERMINAL_AGENT_BAR_OUTER_PADDING))
                    .h(px(TERMINAL_AGENT_BAR_HEIGHT)),
            )
            .into_any_element()
    }

    pub(crate) fn toggle_terminal_agent_action_bar_menu(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.agents_terminal_action_bar_menu_session =
            (self.agents_terminal_action_bar_menu_session != Some(session_id))
                .then_some(session_id);
        self.agents_terminal_action_bar_account_submenu_open = false;
        self.agents_terminal_action_bar_account_page = None;
        self.agents_terminal_action_bar_skills = None;
        flyout_host::hide_terminal_bar_hosts(cx);
        cx.notify();
    }

    pub(crate) fn close_terminal_agent_action_bar_menu(&mut self, cx: &mut gpui::Context<Self>) {
        self.agents_terminal_action_bar_account_submenu_open = false;
        self.agents_terminal_action_bar_account_page = None;
        self.agents_terminal_action_bar_skills = None;
        flyout_host::hide_terminal_bar_hosts(cx);
        if self
            .agents_terminal_action_bar_menu_session
            .take()
            .is_some()
        {
            cx.notify();
        }
    }

    /// The Switch Account flyout: one row per compatible account. Picking one
    /// closes the menu and hands the agent id to the Rust store
    /// (gx_store/terminal_lifecycle/runtime_actions.rs), which
    /// asks gxserver to rewrite the row and then runs its Full reload.
    fn render_terminal_agent_bar_account_submenu(
        &self,
        session_id: TerminalSessionId,
        switchable_agents: &[GpuiSwitchableSessionAgent],
        place: &flyout_host::FlyoutPlace,
        suffix: &str,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let hover = place.hover();
        let mut submenu = place.frame(
            format!("ghostex-gpui-terminal-agent-bar-account-submenu-{suffix}"),
            TERMINAL_AGENT_BAR_ACCOUNT_SUBMENU_WIDTH,
        );
        for (index, agent) in switchable_agents.iter().enumerate() {
            let agent_id = agent.agent_id.clone();
            let icon = agent
                .icon
                .and_then(workspace_tab_agent_icon_path)
                .map(|icon_path| {
                    svg()
                        .flex_shrink_0()
                        .size(px(TERMINAL_AGENT_BAR_MENU_ICON_SIZE))
                        .path(icon_path)
                        .text_color(rgb(workspace_tab_agent_icon_accent_color(
                            agent.icon.unwrap_or_default(),
                        )))
                        .into_any_element()
                })
                .unwrap_or_else(|| {
                    terminal_agent_bar_icon(
                        TERMINAL_AGENT_BAR_SWITCH_ACCOUNT_ICON,
                        TERMINAL_AGENT_BAR_MENU_ICON_SIZE,
                        terminal_agent_bar_icon_color(),
                    )
                });
            submenu = submenu.child(
                h_flex()
                    .id(format!(
                        "ghostex-gpui-terminal-agent-bar-account-{index}-{suffix}"
                    ))
                    .w_full()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .cursor_default()
                    .text_size(px(13.0))
                    .text_color(terminal_agent_bar_menu_text_color())
                    .hover(move |this| this.bg(hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.close_terminal_agent_action_bar_menu(cx);
                            let _ = this.dispatch_gpui_workspace_terminal_switch_account(
                                session_id, &agent_id, cx,
                            );
                            cx.notify();
                        }),
                    )
                    .child(icon)
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(agent.name.clone()),
                    ),
            );
        }
        submenu.into_any_element()
    }

    /// Every bar control runs through here. The pane is focused first because
    /// each downstream handler is scoped to the focused Agents session, and the
    /// action itself is emitted on the session's own `TerminalView` so it takes
    /// the exact route the removed overlay buttons took.
    fn perform_terminal_agent_bar_action(
        &mut self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        action: TerminalAgentBarAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        // The bar's own click handlers stop propagation before the managed
        // tooltip's hide-on-click runs, and a control that leaves the tree
        // (Chat View swaps the whole pane) never reports a hover-leave, so its
        // tooltip would stay on screen over the next view.
        gpui_component::Root::hide_tooltip(window, cx);
        if action == TerminalAgentBarAction::ToggleMenu {
            self.toggle_terminal_agent_action_bar_menu(session_id, cx);
            return;
        }
        if action == TerminalAgentBarAction::Skills {
            self.toggle_terminal_agent_bar_skills(session_id, cx);
            return;
        }
        // The Switch Account row only opens its flyout; the menu stays up so
        // the account rows have somewhere to be.
        if action == TerminalAgentBarAction::SwitchAccount {
            let open = !self.agents_terminal_action_bar_account_submenu_open;
            self.agents_terminal_action_bar_account_submenu_open = open;
            self.agents_terminal_action_bar_account_page = None;
            self.agents_terminal_action_bar_skills = None;
            if open && let Some(target) = self.terminal_agent_bar_account_target(session_id) {
                self.open_terminal_agent_bar_account_page(target, cx);
            }
            cx.notify();
            return;
        }
        self.close_terminal_agent_action_bar_menu(cx);
        if action == TerminalAgentBarAction::ToggleChatView
            && self
                .agents_session_chat_transcript_agent(session_id)
                .is_some()
            && !self.agents_session_chat_eligible(session_id)
        {
            let agent_name = self
                .agents_sidebar_session_for_terminal(session_id)
                .and_then(terminal_agent_bar_agent_name)
                .unwrap_or_else(|| "this agent".to_string());
            /*
            CDXC:AgentScreenDetection 2026-10-06 WHY:
            "Not eligible" usually means the agent's hook has not reported its
            conversation, but an agent that died before reporting lands here too
            and the hooks page is the wrong remedy for a corpse. One bounded
            readSessionChat decides: a session whose terminal carries a notice
            (it exited, it is stuck on a login) opens in chat to show that
            card; everything else keeps the hooks education path.
            */
            self.probe_agents_chat_notice_admission(session_id, agent_name, window, cx);
            return;
        }
        if !self.terminal_agent_bar_action_enabled(surface, session_id, action) {
            return;
        }

        // Dictation listens in the app and pastes into the terminal when it ends
        // (`dictation.rs`), so it is not a `TerminalViewEvent` either.
        if action == TerminalAgentBarAction::Dictate {
            self.toggle_terminal_dictation(session_id, window, cx);
            return;
        }

        // Focus mode is a workspace-layout action rather than something the
        // session's terminal performs, so it never becomes a `TerminalViewEvent`.
        if action == TerminalAgentBarAction::Maximize {
            self.perform_terminal_agent_bar_maximize_action(surface, session_id, window, cx);
            return;
        }

        let TerminalAgentBarSurface::AgentsPane(pane_id) = surface;
        self.focus_agents_terminal_mount_slot(
            AgentsTerminalBodyMountSlotId {
                pane_id,
                session_id,
            },
            window,
            cx,
        );

        let Some(view) = self
            .agents_gpui_engine_terminals
            .get(&session_id)
            .map(|record| record.view.clone())
        else {
            return;
        };
        let event = match action {
            TerminalAgentBarAction::AttachPath => {
                terminal_element::TerminalViewEvent::AttachPathsRequested
            }
            TerminalAgentBarAction::PromptEditor => {
                terminal_element::TerminalViewEvent::PromptEditorShortcutRequested
            }
            other => {
                let Some(request) = other.request() else {
                    return;
                };
                terminal_element::TerminalViewEvent::AgentActionRequested(request)
            }
        };
        view.update(cx, |_view, cx| cx.emit(event));
        cx.notify();
    }

    fn perform_terminal_agent_bar_maximize_action(
        &mut self,
        surface: TerminalAgentBarSurface,
        _session_id: TerminalSessionId,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let TerminalAgentBarSurface::AgentsPane(pane_id) = surface;
        self.toggle_agents_focus_mode_for_pane(pane_id, cx);
    }
}

/// The label, glyph and availability of one control at render time.
#[derive(Clone)]
struct TerminalAgentBarActionState {
    /// `None` when the control works here; otherwise the reason or complete
    /// disabled tooltip, so an inert control never leaves the user guessing.
    disabled_reason: Option<String>,
    hotkey_action_id: &'static str,
    icon_path: &'static str,
    label: &'static str,
    tooltip_override: Option<String>,
}

impl GhostexGpuiApp {
    /// A `size-7` round ghost button, the chat footer's `icon-sm` shape. A
    /// disabled action keeps the slot and the tooltip but gets no hover
    /// background and no click handler at all, so it cannot be pressed and
    /// cannot be reached from a stray propagation path either.
    fn render_terminal_agent_bar_icon_button(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        action: TerminalAgentBarAction,
        suffix: &str,
        agent_name: Option<&str>,
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) -> AnyElement {
        let state = self.terminal_agent_bar_action_state(surface, session_id, action, agent_name);
        let enabled = state.disabled_reason.is_none();
        terminal_agent_bar_button_base(action, &state, suffix, self.configured_tooltip_delay())
            .size(px(TERMINAL_AGENT_BAR_BUTTON_SIZE))
            .when(enabled, |this| {
                this.hover(|this| this.bg(terminal_agent_bar_button_hover_background()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.perform_terminal_agent_bar_action(
                                surface, session_id, action, window, cx,
                            );
                        }),
                    )
            })
            .when(
                action == TerminalAgentBarAction::Dictate && enabled,
                |this| {
                    this.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.transcribe_previous_terminal_dictation(session_id, window, cx);
                        }),
                    )
                },
            )
            .child(terminal_agent_bar_icon(
                state.icon_path,
                action.icon_size(),
                if enabled {
                    terminal_agent_bar_icon_color()
                } else {
                    terminal_agent_bar_disabled_icon_color()
                },
            ))
            .into_any_element()
    }

    /// One ⋯ menu row: glyph, label, and the action's effective shortcut in a
    /// right-aligned column, the way the chat composer's `DropdownMenuShortcut`
    /// renders it.
    fn render_terminal_agent_bar_menu_item(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        action: TerminalAgentBarAction,
        suffix: &str,
        hosted_parent: Option<gpui::AnyWindowHandle>,
        cx: &mut gpui::Context<GhostexGpuiApp>,
    ) -> AnyElement {
        let state = self.terminal_agent_bar_action_state(surface, session_id, action, None);
        // The frosted menus' ink wash in the menu's frosted host, the bar menu's solid hover here.
        let hover: gpui::Hsla = if hosted_parent.is_some() {
            titlebar_popup_menu_hover_color()
        } else {
            terminal_agent_bar_hover_background().into()
        };
        let enabled = state.disabled_reason.is_none();
        let shortcut = enabled
            .then(|| terminal_element::terminal_overlay_hotkey_label(state.hotkey_action_id))
            .flatten();
        let icon_color = if enabled {
            terminal_agent_bar_icon_color()
        } else {
            terminal_agent_bar_disabled_icon_color()
        };
        // What the bar's own buttons used to carry: the session note's presence and the stash count.
        let session = self.agents_sidebar_session_for_terminal(session_id);
        let badge = match action {
            TerminalAgentBarAction::SessionNote => session
                .is_some_and(|session| session.has_session_note)
                .then(|| "1".to_string()),
            TerminalAgentBarAction::StashPrompt => session
                .map(|session| session.stashed_prompt_count)
                .filter(|count| *count > 0)
                .map(|count| count.min(9).to_string()),
            _ => None,
        };
        h_flex()
            .id(format!(
                "ghostex-gpui-terminal-agent-bar-menu-{}-{suffix}",
                action.id_slug()
            ))
            .w_full()
            .items_center()
            .gap(px(9.0))
            .px(px(9.0))
            .py(px(6.0))
            .rounded(px(7.0))
            .cursor_default()
            .text_size(px(13.0))
            .text_color(if enabled {
                terminal_agent_bar_menu_text_color()
            } else {
                terminal_agent_bar_disabled_icon_color()
            })
            .when(enabled, |this| {
                this.hover(move |this| this.bg(hover)).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        flyout_host::run_in_terminal_bar_window(
                            this,
                            hosted_parent,
                            window,
                            cx,
                            move |this, window, cx| {
                                this.perform_terminal_agent_bar_action(
                                    surface, session_id, action, window, cx,
                                );
                            },
                        );
                    }),
                )
            })
            .child(terminal_agent_bar_icon(
                state.icon_path,
                TERMINAL_AGENT_BAR_MENU_ICON_SIZE,
                icon_color,
            ))
            .child(state.label)
            .when_some(badge, |this, badge| {
                this.child(terminal_agent_bar_menu_row_badge(badge))
            })
            .child(div().flex_1().min_w_0())
            .when_some(shortcut, |this, shortcut| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(TERMINAL_AGENT_BAR_MENU_SHORTCUT_SIZE))
                        .text_color(terminal_agent_bar_session_id_color())
                        .child(shortcut),
                )
            })
            .when(action.opens_flyout(), |this| {
                // Submenu affordance; points left because that is where the
                // flyout opens.
                this.child(terminal_agent_bar_icon(
                    TERMINAL_AGENT_BAR_SUBMENU_CHEVRON_ICON,
                    12.0,
                    terminal_agent_bar_session_id_color(),
                ))
            })
            .into_any_element()
    }
}

/// The session id the agent runs under, plus a Copy affordance. Both halves are
/// one click target — the id text is the obvious thing to aim at, and the icon
/// is the obvious thing to aim at, so neither may be dead.
fn terminal_agent_bar_session_id(
    full_session_id: String,
    suffix: &str,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) -> AnyElement {
    let group = format!("ghostex-gpui-terminal-agent-bar-id-group-{suffix}");
    let copy_session_id = full_session_id.clone();
    h_flex()
        .id(format!("ghostex-gpui-terminal-agent-bar-id-{suffix}"))
        .group(group.clone())
        .min_w_0()
        .items_center()
        .gap(px(5.0))
        .overflow_hidden()
        .cursor_default()
        .managed_tooltip(move |window, cx| {
            crate::app::screenshot_mode::tooltip("Click to copy")
                .text_center()
                .build(window, cx)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_this, _event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                gpui_copy_to_clipboard(ClipboardItem::new_string(copy_session_id.clone()), cx);
            }),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.0))
                .text_color(terminal_agent_bar_session_id_color())
                .group_hover(group.clone(), |this| {
                    this.text_color(terminal_agent_bar_session_id_hover_color())
                })
                .child(full_session_id),
        )
        .child(
            // Same 28px round ghost shape and colors as the action buttons on
            // the right, so the copy control reads as one of them.
            div()
                .flex_shrink_0()
                .size(px(TERMINAL_AGENT_BAR_BUTTON_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .group_hover(group, |this| {
                    this.bg(terminal_agent_bar_button_hover_background())
                })
                .child(
                    svg()
                        .flex_shrink_0()
                        .size(px(TERMINAL_AGENT_BAR_ICON_SIZE))
                        .path(TERMINAL_AGENT_BAR_COPY_SESSION_ID_ICON)
                        .text_color(terminal_agent_bar_icon_color()),
                ),
        )
        .into_any_element()
}

/// The Send button's twin: same 24px filled shape, 6px corners, dark glyph.
/// Prompt editor takes that slot because it is the terminal's "put text into
/// the session" control, so chat muscle memory stays harmless.
fn terminal_agent_bar_accent_button(
    surface: TerminalAgentBarSurface,
    session_id: TerminalSessionId,
    action: TerminalAgentBarAction,
    suffix: &str,
    tooltip_delay: std::time::Duration,
    cx: &mut gpui::Context<GhostexGpuiApp>,
) -> AnyElement {
    let (label, hotkey_action_id) = action.label_and_hotkey_action_id();
    let state = TerminalAgentBarActionState {
        disabled_reason: None,
        hotkey_action_id,
        icon_path: action.icon_path(),
        label,
        tooltip_override: None,
    };
    terminal_agent_bar_button_base(action, &state, suffix, tooltip_delay)
        .size(px(TERMINAL_AGENT_BAR_ACCENT_BUTTON_SIZE))
        .rounded(px(TERMINAL_AGENT_BAR_ACCENT_BUTTON_RADIUS))
        .bg(terminal_agent_bar_accent_background())
        .hover(|this| this.bg(terminal_agent_bar_accent_hover_background()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                this.perform_terminal_agent_bar_action(surface, session_id, action, window, cx);
            }),
        )
        .child(
            svg()
                .flex_shrink_0()
                .size(px(action.icon_size()))
                .path(action.icon_path())
                .text_color(terminal_agent_bar_accent_icon_color()),
        )
        .into_any_element()
}

fn terminal_agent_bar_button_base(
    action: TerminalAgentBarAction,
    state: &TerminalAgentBarActionState,
    suffix: &str,
    tooltip_delay: std::time::Duration,
) -> gpui::Stateful<gpui::Div> {
    // A disabled control names why it is inert instead of leaving the user to
    // guess, and drops the shortcut: naming a chord that would do nothing here
    // is worse than naming none.
    let tooltip = match state.tooltip_override.as_deref() {
        Some(tooltip) => tooltip.to_string(),
        None => match state.disabled_reason.as_deref() {
            Some(reason)
                if action == TerminalAgentBarAction::Maximize
                    || action == TerminalAgentBarAction::ToggleChatView =>
            {
                reason.to_string()
            }
            Some(reason) => format!("{} ({reason})", state.label),
            None => terminal_element::terminal_overlay_tooltip(state.label, state.hotkey_action_id),
        },
    };
    div()
        .id(format!(
            "ghostex-gpui-terminal-agent-bar-{}-{suffix}",
            action.id_slug()
        ))
        .relative()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_default()
        .managed_discrete_tooltip_with_placement(
            ManagedTooltipPlacement::Auto,
            tooltip_delay,
            move |window, cx| {
                crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
            },
        )
}

fn terminal_agent_bar_agent_name(session: &GpuiSidebarWorkspaceTabSession) -> Option<String> {
    if let Some(icon) = session.agent_icon
        && let Some(agent) = gpui_default_sidebar_agent_by_icon(icon)
    {
        return Some(agent.name.to_string());
    }
    let agent_name = session.agent_name.as_deref()?.trim();
    if agent_name.is_empty() {
        return None;
    }
    let normalized_agent_name = agent_name.to_ascii_lowercase();
    Some(
        gpui_default_sidebar_agent_by_id(normalized_agent_name.as_str())
            .map(|agent| agent.name.to_string())
            .unwrap_or_else(|| agent_name.to_string()),
    )
}

/// The filled circle after a ⋯ menu row's label, like the chat menu's Stash prompt count
/// (`native_chat/option_menu/render.rs`).
fn terminal_agent_bar_menu_row_badge(label: String) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .size(px(TERMINAL_AGENT_BAR_MENU_BADGE_SIZE))
        .justify_center()
        .rounded_full()
        .bg(terminal_agent_bar_indicator_background())
        .text_size(px(11.0))
        .line_height(px(10.0))
        .text_color(terminal_agent_bar_accent_icon_color())
        .child(label)
        .into_any_element()
}

/// Which heading, if any, introduces the block this row starts.
///
/// The chat composer's dots menu names exactly two of its blocks — "Chat" over
/// the chat-surface actions (Verbose mode, Delayed actions, Close After Done)
/// and "Agent" over the host's session actions, and leaves its trailing
/// host-action block unnamed;
/// see `apps/desktop/src/app/native_chat/actions.rs`. This menu
/// mirrors that, so Export transcript stays under a bare separator here too.
fn terminal_agent_bar_menu_group_heading(action: TerminalAgentBarAction) -> Option<&'static str> {
    match action {
        TerminalAgentBarAction::VerboseMode => Some("Chat"),
        TerminalAgentBarAction::Rename => Some("Agent"),
        _ => None,
    }
}

/// A heading row: text only, in the menu's flex column beside the item rows. It
/// carries no `id`, no hover style and no mouse handler, so it can never be
/// hovered, focused or clicked the way an item row can.
///
/// Sentence case at 11px against the menu's 13px rows keeps the same quiet
/// relationship `DropdownMenuLabel`'s `text-xs text-muted-foreground` has to the
/// web menu's `text-sm` rows.
fn terminal_agent_bar_menu_group_label(label: &'static str) -> AnyElement {
    div()
        .px(px(9.0))
        .pt(px(5.0))
        .pb(px(3.0))
        .text_size(px(11.0))
        .text_color(terminal_agent_bar_session_id_color())
        .child(label)
        .into_any_element()
}

/// Where a popup of the ⋯ menu was last painted, so the anchor's dismissal can tell a press on it
/// from a press elsewhere.
type TerminalBarPopupBounds = std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>;

/// Where the ⋯ menu was last painted and the window's width then. Kept on the app, so the next
/// render knows which side of the menu has room for the flyout.
pub(crate) type TerminalBarMenuMeasure =
    std::rc::Rc<std::cell::Cell<(gpui::Bounds<gpui::Pixels>, gpui::Pixels)>>;

/// An invisible child that records the menu's painted bounds and the window's width.
fn terminal_agent_bar_menu_probe(measure: &TerminalBarMenuMeasure) -> AnyElement {
    let measure = measure.clone();
    gpui::canvas(
        move |painted, window, _| measure.set((painted, window.viewport_size().width)),
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// An invisible child that records its parent's painted bounds.
fn terminal_agent_bar_popup_bounds_probe(bounds: &TerminalBarPopupBounds) -> AnyElement {
    let bounds = bounds.clone();
    gpui::canvas(move |painted, _, _| bounds.set(painted), |_, _, _, _| {})
        .absolute()
        .size_full()
        .into_any_element()
}

fn terminal_agent_bar_menu_separator() -> AnyElement {
    div()
        .h(px(1.0))
        .mx(px(4.0))
        .my(px(5.0))
        .bg(terminal_agent_bar_menu_separator_color())
        .into_any_element()
}

fn terminal_agent_bar_icon(path: &'static str, icon_size: f32, color: Rgba) -> AnyElement {
    svg()
        .flex_shrink_0()
        .size(px(icon_size))
        .path(path)
        .text_color(color)
        .into_any_element()
}

/// The blurred-artwork backdrop the ⋯ menu and its flyouts draw behind themselves over an art
/// theme (helpers/floating_glass.rs), or `None` to keep the menu's own fill.
pub(crate) fn terminal_agent_bar_menu_backdrop() -> Option<AnyElement> {
    crate::app::helpers::floating_glass_backdrop(
        gpui::Corners::all(px(10.0)),
        terminal_agent_bar_menu_background().into(),
        crate::app::helpers::chrome_uses_light_appearance(),
    )
}
