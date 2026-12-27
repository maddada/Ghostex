//! Native GPUI Onboarding: Welcome, the look, pick your agents (Setting your agents up, sign in),
//! Permissions, Bring your chats to Ghostex, You're all set. One window in the look of Settings and
//! the other app dialogs.
//!
//! CDXC:Onboarding 2026-12-27 DECISION:
//! User, shown new ways to start: "let's just simplify the current onboarding ... i just want a nice onboarding and i think current almost there". On the "Today's setup, made shorter" Live page (Q3176) they kept: Permissions shows only what is still needed (Ghostex for agents hides once installed), Bring your chats lists only apps that have chats and is skipped when none has; and from the page before it: the phone is asked for later, in the sidebar's Getting started card, not here; only the agents they pick are on; How Ghostex works no longer opens by itself (it is in the sidebar menu's Ghostex rows). Sign in stays also when signed in, "cuz of claude swap later/codex swap ... we have to tell them u can use as many calude/codex accounts as u want and switch between them as u like". Permissions stay early "so ppls agents dont get blocked later while working". Supersedes the phone step and the four-app chats list of the 2026-12-10 decision below.
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the "Onboarding: today vs the reference flow" Live page: "I want the EXACT same flow", then "Build this flow" with every step kept as proposed (Q1166 to Q1178). The flow follows the reference app's onboarding step for step, in Ghostex's own name, icon, words and look: Welcome (with the intro video as a card, Q1183 "Video card", playing in a popup, Q1184), Customize how Ghostex looks, the agent screens (pick with a star for the default agent, set up, sign in), Integrations & Permissions (Ghostex for agents, macOS permissions in a sheet with Grant…, the drag into System Settings, Granted, and a pointer at the Notifications banner; How agents ask as one row), Bring your chats to Ghostex (CDXC:Onboarding 2026-12-10 in migrate.rs), Ghostex on your phone (with the download QR sheet), and You're all set with three keys from the user's keymap. Supersedes the parts of the 2026-12-09 decision below that dropped the Welcome page, the intro video and the theme picker; the calm look (neutral fills, no blue, explanations behind info icons) stays.
//!
//! CDXC:Onboarding 2026-12-09 DECISION:
//! User (onboarding v2 brief; the old flow had "too much on each screen, too much text, too many buttons, overly blue colours, and a right-side split panel with Ghostex graphics"): onboarding is four focused screens with few, big buttons: pick one of four agents as big cards (Next installs it when it is missing, on a "Setting your agents up" screen), sign in to it (its login starts by itself), how agents ask, and You're all set. Explanations sit behind an info icon that shows when the card or row is hovered. No split panel, no artwork, no blue: dark neutral surfaces, cards, buttons and type from `native_modal_kit`, as in Settings and the sidebar. No theme picker: once setup closes, a popup asks "Change how Ghostex looks?" and Yes opens the floating Theme Editor; then a short Live page explains the Ghostex way of working (app/onboarding_wrap_up.rs). More settings opens Settings while onboarding stays where it was (app/native_app_modal_lifecycle.rs). Supersedes the split stage, backdrop, progress dots and lockup (2026-09-12, 2026-09-15), the Welcome and Workspace pages, the intro video (2026-10-01, 2026-12-03), the Preferences step with its look card and Experience preset (2026-09-23 to 2026-11-25), Import chats on a reopen (CDXC:ChatImport 2026-12-06; ☰ Import Chats stays) and the 2026-11-24 streamlined flow.
//!
//! Telemetry (`onboarding.step`): `started` in `new()`, `cli_detected` once after a completed scan
//! finds an installed CLI, `completed` in `finish()`, and `skipped` in `leave()`, the last two with
//! the screen setup ended on.
//! SEE-ALSO: apps/desktop/src/app/onboarding_modal_lifecycle.rs (open, first-run gating, host commands), apps/desktop/src/app/onboarding_wrap_up.rs (the look question and the Live page after setup), apps/desktop/src/bin/native_modal_demo/onboarding.rs (standalone preview).
mod agent_cli;
mod air;
mod finish_step;
mod integrations;
mod intro_web_view;
mod look_step;
mod migrate;
pub(crate) mod model;
mod permissions_step;
mod pick;
mod progress;
pub(crate) use progress::SetupProgress;
mod setting_up;
mod sign_in;
mod terminal_row;
mod ui;
mod welcome;

pub(crate) use agent_cli::AgentCliRequest;
pub(crate) use air::{AIR_START_HEIGHT, AIR_START_WIDTH, AirFace, DrawAirFace, FirstProject};
pub(crate) use finish_step::KEYS as DONE_KEY_ACTIONS;
pub(crate) use integrations::{MacPermission, MacPermissionState};
pub(crate) use model::OnboardingSettings;

use super::native_modal_kit::ModalPalette;
use super::native_modal_kit::words::tr_text;
use agent_cli::CliRows;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, Styled as _, Window, div, px,
};
use model::{AgentFace, DetectedAgent, MoreAgent};
use serde_json::{Map, Value};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// CDXC:Onboarding 2026-12-09 WHY: one column of big cards needs no wide stage; the window is a
/// little larger than Settings' dialogs and shrinks to fit a small screen (the lifecycle's
/// `gpui_onboarding_window_size`).
pub(crate) const ONBOARDING_MODAL_WIDTH: f32 = 900.0;
pub(crate) const ONBOARDING_MODAL_HEIGHT: f32 = 700.0;

/// What the app opens the onboarding with.
pub(crate) struct OnboardingConfig {
    pub(crate) resume: Option<SetupProgress>,
    pub(crate) save_progress: Option<fn(Option<SetupProgress>)>,
    /// The automatic first-run open: turns Browser + Files on once (CDXC:Onboarding 2026-09-11 DECISION below).
    pub(crate) first_run: bool,
    /// The sidebar already lists a project: You're all set ends in a chat.
    pub(crate) has_projects: bool,
    pub(crate) settings: OnboardingSettings,
    pub(crate) palette: ModalPalette,
    /// gxserver's agent CLI jobs are reachable.
    pub(crate) cli_available: bool,
    /// Say on the first screen that macOS will show a background activity notice for Ghostex's
    /// server (the automatic first run on macOS).
    pub(crate) background_notice: bool,
    /// Integrations & Permissions offers macOS's permissions (macOS only).
    pub(crate) macos_permissions: bool,
    /// The intro video plays in a popup inside the window (macOS and Windows have a system web
    /// view; Linux opens it in the browser).
    pub(crate) video_popup: bool,
    /// You're all set's three keys as the user's keymap labels them (finish_step.rs `KEYS`).
    pub(crate) done_keys: Vec<Option<String>>,
    /// Gx Air's first start instead of setup (air.rs), with the app's way to draw its faces.
    pub(crate) air: Option<DrawAirFace>,
}

/// Where the flow goes once it closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FinishTarget {
    /// Close only (Add Project opens when there is no project).
    None,
    /// Close and open a new Native Chat with this agent, its composer focused (Start chatting).
    Chat(String),
}

/// Commands the onboarding sends to the app.
#[derive(Clone, Debug)]
pub(crate) enum OnboardingCommand {
    /// `updateSettingsPatch` with `source: firstLaunch:preferences`.
    UpdateSettings(Map<String, Value>),
    /// Whether there is a project by now.
    ReadProjects,
    /// `requestAgentHookStatus`.
    RescanAgents,
    /// `readSidebarHud { includeAgentRoster }`, for the More agents list.
    ReadAgentRoster,
    /// `installAgentHooks`.
    InstallAgentHooks(Vec<String>),
    /// Turns the picked agents on for new chats (`setSidebarAgentsEnabled`), as Settings > Agents
    /// does.
    EnableAgents(Vec<String>),
    /// Turns agents off for new chats: the installed ones a first setup did not pick.
    DisableAgents(Vec<String>),
    /// Settings on its Accounts page; setup waits behind it (app/onboarding_wrap_up.rs).
    OpenAccounts,
    OpenExternalUrl(String),
    /// `completeFirstLaunchSetup`, then open `FinishTarget` (and Add Project when the app has no
    /// project yet).
    Finish(FinishTarget),
    /// Applies a built-in theme of Settings > Themes (`/api/theme`), the way its tile does, with
    /// `background` (one of its backgrounds; None: the one it starts with) and `overrides` (the
    /// look screen's Artwork switch) over its changes.
    ApplyTheme {
        id: String,
        background: Option<String>,
        overrides: Map<String, Value>,
    },
    /// Sets `windowArt` / `windowArtLight` to these values (the look screen's Artwork switch when
    /// no theme was picked there).
    SetArtwork(Map<String, Value>),
    /// Asks the host for the state of macOS's permissions (`receive_mac_permissions`).
    ReadMacPermissions(u64),
    /// Grant… on one permission row: macOS's own request where it has one, then its Privacy
    /// pane, with an independent drag guide beside System Settings.
    GrantMacPermission(MacPermission),
    /// `/api/scanImportableChats` with these params (Bring your chats; `receive_chat_scan`).
    ScanChats(Value),
    /// `/api/startChatImport` with these params (`receive_chat_import`).
    ImportChats(Value),
    /// Closing with the X before a project exists keeps first-run progress and opens Add Project.
    Leave,
    /// `/api/agentSignIn` for one picked agent: `status`, `check`, `start` (its own browser
    /// sign-in) or `cancel`.
    AgentSignIn {
        agent_id: String,
        operation: &'static str,
    },
    /// `/api/agentSignInCode`: the code the agent's sign-in page showed, for its running login
    /// `sign_in_id`.
    AgentSignInCode {
        agent_id: String,
        sign_in_id: String,
        code: sign_in::SignInCode,
    },
    /// Run in terminal beside a failed agent install: a Main Hub terminal with its command typed in
    /// (server/src/shown_commands/installs.rs).
    OpenShownCommandTerminal(String),
    /// `/api/agentCliMaintenance` for one agent.
    AgentCli {
        request_id: u64,
        agent_id: String,
        request: AgentCliRequest,
    },
    /// Gx Air's first start: makes the project with its coordinator and closes the window.
    MakeFirstProject(FirstProject),
    /// Gx Air's first start: the window that connects this computer with another one.
    ConnectComputer,
    /// Zero-PII onboarding funnel milestone (`onboarding.step`), with the screen setup ended on
    /// for `completed` and `skipped`.
    TelemetryStep(&'static str, Option<&'static str>),
}

pub(crate) type OnboardingHost = Rc<dyn Fn(OnboardingCommand, &mut App)>;

const KEY_CONTEXT: &str = "GxOnboarding";
gpui::actions!(gx_onboarding, [FocusNext, FocusPrevious]);

/// The screens, in order. Setting your agents up shows only while a picked agent needs an install
/// or Ghostex's helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Screen {
    Welcome,
    Look,
    Pick,
    SettingUp,
    SignIn,
    Integrations,
    Migrate,
    /// `phone` was a screen before this one until 2026-12-27; setup left there resumes here.
    #[serde(alias = "phone")]
    Done,
    /// What would you like to do first? (Gx Air, air.rs).
    First,
}

impl Screen {
    /// Its name in `onboarding.step` (`ONBOARDING_SCREENS` in server/src/telemetry/taxonomy.rs).
    fn telemetry_name(self) -> &'static str {
        match self {
            Self::Welcome => "welcome",
            Self::Look => "look",
            Self::Pick => "pick_agents",
            Self::SettingUp => "agent_setup",
            Self::SignIn => "agent_sign_in",
            Self::Integrations => "integrations",
            Self::Migrate => "import_chats",
            Self::Done | Self::First => "done",
        }
    }
}

/// A line at the bottom of the screen: an install's progress or outcome the app raised while
/// onboarding is open.
///
/// CDXC:Onboarding 2026-10-28 WHY:
/// App toasts sit at the bottom centre of the main window, and the onboarding is centred over
/// that window, so they covered its buttons. While the onboarding is open they show inside it.
struct Notice {
    text: String,
    warning: bool,
    shown_at: Instant,
}

const NOTICE_TIME: Duration = Duration::from_millis(4000);

impl Notice {
    /// When the notice goes away on its own.
    fn ends_at(&self) -> Instant {
        self.shown_at
            + if self.warning {
                NOTICE_TIME * 3
            } else {
                NOTICE_TIME
            }
    }
}

pub(crate) struct GpuiOnboardingWindow {
    save_progress: Option<fn(Option<SetupProgress>)>,
    host: OnboardingHost,
    focus_handle: FocusHandle,
    palette: ModalPalette,
    first_run: bool,
    background_notice: bool,
    has_projects: bool,
    cli_available: bool,
    settings: OnboardingSettings,
    screen: Screen,
    /// The agents picked on the first screen (the four cards and More agents), in the order they
    /// were picked. The first is the default agent new chats start with (pick.rs).
    picked: Vec<String>,
    /// The user picked or unpicked a card: a scan landing later no longer moves the pick.
    picked_by_user: bool,
    /// Every other agent Ghostex supports (model.rs), once gxserver's roster has answered.
    more_agents: Option<Vec<MoreAgent>>,
    /// The first screen shows the More agents list instead of the four cards.
    more_open: bool,
    agents: Vec<DetectedAgent>,
    agents_loading: bool,
    /// Latches `onboarding.step` (`cli_detected`) to at most once per onboarding window open.
    cli_detected_reported: bool,
    cli_rows: CliRows,
    next_request_id: u64,
    setup: setting_up::SetupState,
    /// The sign-in of the picked agent Sign in shows now (sign_in.rs).
    sign_in: sign_in::SignInState,
    /// Which of the agents Sign in walks through it shows now (sign_in.rs `sign_in_agents`).
    sign_in_index: usize,
    /// The box for the code the sign-in page shows (sign_in.rs).
    sign_in_code: sign_in::SignInCodeField,
    permissions_step: permissions_step::PermissionsStepState,
    macos_permissions: bool,
    video_popup: bool,
    done_keys: Vec<Option<String>>,
    /// The intro video's popup is open (welcome.rs).
    video_open: bool,
    /// The system web view the popup plays the video in.
    intro_view: Option<Rc<intro_web_view::IntroWebView>>,
    look: look_step::LookState,
    integrations: integrations::IntegrationsState,
    chats: migrate::ChatsState,
    notice: Option<Notice>,
    /// Redraws the window when the next thing it waits for is due (`wake_when_due`).
    clock: Option<(Instant, gpui::Task<()>)>,
    closed: bool,
    air: Option<air::AirStart>,
}

impl GpuiOnboardingWindow {
    pub(crate) fn new(
        config: OnboardingConfig,
        host: OnboardingHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        static KEYS: std::sync::Once = std::sync::Once::new();
        KEYS.call_once(|| {
            cx.bind_keys([
                gpui::KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
                gpui::KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
            ]);
        });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let macos_permissions = config.macos_permissions;
        let video_popup = config.video_popup;
        let done_keys = config.done_keys;
        let picked = vec![
            model::offered_agent(&config.settings.default_agent_id)
                .map_or("claude", |agent| agent.agent_id)
                .to_string(),
        ];
        let screen = match config.air {
            Some(_) => Screen::First,
            None => Screen::Welcome,
        };
        let mut this = Self {
            save_progress: config.save_progress,
            host,
            focus_handle,
            palette: config.palette,
            first_run: config.first_run,
            background_notice: config.background_notice,
            has_projects: config.has_projects,
            cli_available: config.cli_available,
            settings: config.settings,
            screen,
            picked,
            picked_by_user: false,
            more_agents: None,
            more_open: false,
            agents: Vec::new(),
            agents_loading: true,
            cli_detected_reported: false,
            cli_rows: CliRows::default(),
            next_request_id: 1,
            setup: Default::default(),
            sign_in: Default::default(),
            sign_in_index: 0,
            sign_in_code: Default::default(),
            permissions_step: Default::default(),
            macos_permissions,
            video_popup,
            done_keys,
            video_open: false,
            intro_view: None,
            look: Default::default(),
            integrations: Default::default(),
            chats: Default::default(),
            notice: None,
            clock: None,
            closed: false,
            air: config.air.map(air::AirStart::new),
        };
        if let Some(saved) = config.resume {
            this.restore(saved, cx);
        } else {
            if this.first_run {
                this.apply_first_run_defaults(cx);
            }
            this.send(OnboardingCommand::TelemetryStep("started", None), cx);
        }
        this.checkpoint();
        this.send(OnboardingCommand::RescanAgents, cx);
        this.send(OnboardingCommand::ReadAgentRoster, cx);
        if this.macos_permissions {
            cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                if window.is_window_active() && this.screen == Screen::Integrations && !this.closed
                {
                    this.return_to_permissions(cx);
                }
            })
            .detach();
        }
        this
    }

    /// CDXC:Onboarding 2026-09-11 DECISION:
    /// User: "if it's first run ever browser/docs is actually applied as default enabled; for regular current users if they revisit the onboarding by clicking on the setup button in the tips dropdown this shouldn't happen."
    ///
    /// CDXC:Onboarding 2026-11-24 DECISION:
    /// User: "pls make native chat default for all new useres and dont even offerthem anything about terminal based chat which we're taking out soon". Brand-new users start straight in Native Chat (`preferredAgentInterface = "chat"`) with agents in the terminal hidden (CDXC:Experience 2026-12-27 in packages/settings-catalog/src/agents_in_terminal.rs; Pick your agents asks, and skipping the setup counts as Rarely), while any explicit preference an existing user already saved is kept.
    ///
    /// CDXC:Spaces 2026-12-12 DECISION:
    /// User: "no need for spaces to be enabled by default". Only a brand-new profile starts
    /// with Spaces off. Desktop or gxserver seeds it before sync, alongside Native mode.
    /// Setup must never overwrite a saved or synced choice, including when resuming.
    fn apply_first_run_defaults(&mut self, cx: &mut Context<Self>) {
        let mut patch = model::views_patch(&[
            (model::ViewKey::Browser, true),
            (model::ViewKey::Docs, true),
            (model::ViewKey::Code, false),
            (model::ViewKey::Kanban, false),
            (model::ViewKey::Automate, true),
        ]);
        if !self.settings.preferred_interface_explicit {
            patch.insert(
                "preferredAgentInterface".to_string(),
                Value::String("chat".to_string()),
            );
            let mut candidate = Map::new();
            candidate.insert(
                "preferredAgentInterface".to_string(),
                Value::String("chat".to_string()),
            );
            candidate.insert(
                "agentSessionMode".to_string(),
                Value::Object(self.settings.agent_session_mode.clone()),
            );
            if ghostex_settings_catalog::apply_fresh_install_native_defaults(&mut candidate)
                && let Some(modes) = candidate.remove("agentSessionMode")
            {
                patch.insert("agentSessionMode".to_string(), modes);
            }
        }
        // Skipping the setup leaves agents in the terminal hidden; an answer already saved stays.
        if self.settings.agents_in_terminal.is_none() {
            patch.insert(
                ghostex_settings_catalog::agents_in_terminal::KEY.to_string(),
                Value::from(ghostex_settings_catalog::agents_in_terminal::Answer::Rarely.id()),
            );
        }
        self.update_settings(patch, cx);
    }

    fn send(&self, command: OnboardingCommand, cx: &mut App) {
        // The funnel counts setup, which Gx Air's first start is not.
        if self.air.is_some() && matches!(command, OnboardingCommand::TelemetryStep(..)) {
            return;
        }
        (self.host)(command, cx);
    }

    /// Writes a settings patch and shows it at once (the host echoes the saved settings back).
    fn update_settings(&mut self, patch: Map<String, Value>, cx: &mut Context<Self>) {
        self.settings.apply_patch(&patch);
        self.send(OnboardingCommand::UpdateSettings(patch), cx);
        cx.notify();
    }

    fn update_one(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let mut patch = Map::new();
        patch.insert(key.to_string(), value);
        self.update_settings(patch, cx);
    }

    fn next_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id += 1;
        id
    }

    /// Shows `screen`, saving what the screen being left picked.
    fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        if screen == self.screen {
            return;
        }
        if self.screen == Screen::Integrations {
            self.save_shown_permission_level(cx);
            self.reset_permissions_sheet();
        }
        if self.screen == Screen::Welcome {
            self.close_intro_video(cx);
        }
        if self.screen == Screen::SignIn {
            self.leave_sign_in(cx);
        }
        if self.screen == Screen::SettingUp {
            self.leave_setup();
        }
        self.screen = screen;
        // The very first start can open setup before gxserver has made "No project", which counts.
        if !self.has_projects && self.air.is_none() {
            self.send(OnboardingCommand::ReadProjects, cx);
        }
        match screen {
            Screen::SignIn => self.enter_sign_in(cx),
            Screen::Integrations => {
                self.mount_permissions_step();
                self.enter_integrations(cx);
            }
            Screen::Migrate => self.enter_migrate(cx),
            _ => {}
        }
        self.checkpoint();
        self.notice = None;
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        let previous = match self.screen {
            Screen::Welcome => return,
            Screen::Look => Screen::Welcome,
            // The More agents list goes back to the four cards.
            Screen::Pick => {
                if self.more_open {
                    self.more_open = false;
                    self.checkpoint();
                    cx.notify();
                    return;
                }
                if self.air.is_some() {
                    return;
                }
                Screen::Look
            }
            // Sign in goes back through the agents it walked before going back to the first screen.
            Screen::SignIn if self.sign_in_index > 0 => {
                self.sign_in_index -= 1;
                self.checkpoint();
                self.leave_sign_in(cx);
                self.enter_sign_in(cx);
                cx.notify();
                return;
            }
            Screen::SettingUp | Screen::SignIn | Screen::First => Screen::Pick,
            // With every picked agent left out there was no Sign in; Back goes to Pick.
            Screen::Integrations if self.sign_in_agents().is_empty() => Screen::Pick,
            Screen::Integrations => Screen::SignIn,
            Screen::Migrate => Screen::Integrations,
            Screen::Done if self.chats_found() == Some(false) => Screen::Integrations,
            Screen::Done => Screen::Migrate,
        };
        self.go(previous, cx);
    }

    /// An app toast raised while the onboarding is open (an install's progress or outcome).
    pub(crate) fn receive_app_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        let title = title.trim();
        let description = description.trim();
        let text = if description.is_empty() || description == title {
            title.to_string()
        } else {
            format!("{title}: {description}")
        };
        self.notice = Some(Notice {
            text,
            warning: matches!(level, "warning" | "error"),
            shown_at: Instant::now(),
        });
        cx.notify();
    }

    /// A failed setup step's card, shown as a line at the bottom of the screen.
    pub(crate) fn receive_setup_failure(
        &mut self,
        title: &str,
        reason: &str,
        _details: Option<String>,
        _retry: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.receive_app_toast("error", title, reason, cx);
    }

    /// `finishOnboarding`: record completion, close, and queue what setup asked for.
    fn finish(&mut self, target: FinishTarget, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        if let Some(save) = self.save_progress {
            save(None);
        }
        self.persist_analytics_choice(cx);
        if self.screen == Screen::Integrations {
            self.save_shown_permission_level(cx);
        }
        self.close_intro_video(cx);
        self.reset_permissions_sheet();
        self.closed = true;
        self.turn_off_unpicked_agents(cx);
        self.send(
            OnboardingCommand::TelemetryStep("completed", Some(self.screen.telemetry_name())),
            cx,
        );
        self.send(OnboardingCommand::Finish(target), cx);
    }

    /// Persist `analyticsEnabled` explicitly when finishing setup so gxserver's pre-onboarding
    /// flush hold always releases with the user's choice on disk.
    fn persist_analytics_choice(&mut self, cx: &mut Context<Self>) {
        self.update_one(
            "analyticsEnabled",
            Value::Bool(self.settings.analytics_enabled),
            cx,
        );
    }

    /// Closing without a project (the window's close control before a project exists).
    ///
    /// CDXC:Onboarding 2026-10-28 WHY:
    /// Closing with no project keeps setup unfinished and opens Add Project so the
    /// user never lands in an empty app.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.close_intro_video(cx);
        self.reset_permissions_sheet();
        self.closed = true;
        self.send(
            OnboardingCommand::TelemetryStep("skipped", Some(self.screen.telemetry_name())),
            cx,
        );
        self.send(OnboardingCommand::Leave, cx);
    }

    /// The app's palette changed (the appearance or the theme).
    pub(crate) fn set_palette(&mut self, palette: ModalPalette, cx: &mut Context<Self>) {
        self.palette = palette;
        cx.notify();
    }

    pub(crate) fn has_projects(&self) -> bool {
        self.has_projects
    }

    /// A new user's setup: only its last screen closes it.
    fn must_finish(&self) -> bool {
        self.first_run && self.air.is_none()
    }

    /// The window's close control: finishes setup once a project exists, otherwise leaves it.
    ///
    /// CDXC:Onboarding 2026-12-27 DECISION:
    /// User, on the first setup: "pls remove skip for now, they have to do this onboarding". So a first setup has no Skip and no X, and the window manager's close does nothing; quitting brings it back at the same screen on the next start. A setup opened again later still closes.
    pub(crate) fn close_from_chrome(&mut self, cx: &mut Context<Self>) {
        if self.must_finish() {
            return;
        }
        if self.has_projects {
            self.finish(FinishTarget::None, cx);
        } else {
            self.leave(cx);
        }
    }

    // Host replies ---------------------------------------------------------------------------

    pub(crate) fn receive_has_projects(&mut self, has_projects: bool, cx: &mut Context<Self>) {
        // An older answer can come in last.
        self.has_projects |= has_projects;
        cx.notify();
    }

    /// An `agentHookStatus` payload (a partial of the progressive walk, the final one, or an install reply).
    pub(crate) fn receive_agent_hook_status(&mut self, payload: Value, cx: &mut Context<Self>) {
        let complete = payload.get("complete").and_then(Value::as_bool) != Some(false);
        self.agents = model::detected_agents_from_hook_status(&payload);
        if complete {
            self.agents_loading = false;
            if !self.cli_detected_reported && self.agents.iter().any(|agent| agent.installed) {
                self.cli_detected_reported = true;
                self.send(OnboardingCommand::TelemetryStep("cli_detected", None), cx);
            }
            self.pick_installed_when_untouched();
            self.checkpoint();
            self.air_scanned(cx);
        }
        self.advance_setup(complete, cx);
        // The scan answers once per agent; the first two screens draw nothing of it.
        if !matches!(self.screen, Screen::Welcome | Screen::Look) {
            cx.notify();
        }
    }

    /// A `readSidebarHud { includeAgentRoster }` answer (`None` when it failed). A default agent
    /// that is one of the More agents becomes the pick, until the user picks themselves, on the
    /// same terms as a card (pick.rs `pick_installed_when_untouched`).
    pub(crate) fn receive_agent_roster(&mut self, answer: Option<Value>, cx: &mut Context<Self>) {
        let Some(more) = answer.as_ref().and_then(model::more_agents_from_hud_answer) else {
            return;
        };
        self.more_agents = Some(more);
        let default = self.settings.default_agent_id.clone();
        if !self.picked_by_user
            && self.more_agent(&default).is_some()
            && (self.agents_loading || self.agent(&default).is_some_and(|agent| agent.installed))
        {
            self.picked = vec![default];
            self.checkpoint();
        }
        cx.notify();
    }

    /// Saved settings, echoed back after a write or changed elsewhere.
    pub(crate) fn receive_settings(
        &mut self,
        settings: OnboardingSettings,
        cx: &mut Context<Self>,
    ) {
        if self.settings != settings {
            self.settings = settings;
            cx.notify();
        }
    }

    /// An `/api/agentCliMaintenance` answer.
    pub(crate) fn receive_agent_cli_result(
        &mut self,
        request_id: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        self.handle_cli_result(request_id, result, cx);
        cx.notify();
    }

    fn rescan_agents(&mut self, cx: &mut Context<Self>) {
        self.agents_loading = true;
        self.send(OnboardingCommand::RescanAgents, cx);
        cx.notify();
    }

    fn agent(&self, agent_id: &str) -> Option<&DetectedAgent> {
        self.agents.iter().find(|agent| agent.agent_id == agent_id)
    }

    /// The name and logo of an agent the first screen offers (a card or a More agent).
    fn face(&self, agent_id: &str) -> AgentFace {
        if let Some(agent) = model::offered_agent(agent_id) {
            return AgentFace::offered(agent);
        }
        self.more_agent(agent_id).map_or_else(
            || AgentFace {
                name: agent_id.to_string(),
                icon: "acp".to_string(),
                brand: None,
            },
            AgentFace::more,
        )
    }

    fn more_agent(&self, agent_id: &str) -> Option<&MoreAgent> {
        self.more_agents
            .as_deref()?
            .iter()
            .find(|agent| agent.agent_id == agent_id)
    }

    // Time ------------------------------------------------------------------------------------

    /// Runs everything that waits on the clock: the agent CLI polls, the sign-in polls, the
    /// setup's wait for Ghostex's helper, and the bottom line.
    fn tick(&mut self, now: Instant, cx: &mut Context<Self>) {
        if let Some(notice) = &self.notice
            && now >= notice.ends_at()
        {
            self.notice = None;
        }
        self.tick_cli_rows(now, cx);
        self.tick_setup(now, cx);
        if self.screen == Screen::SignIn {
            self.tick_sign_in(now, cx);
        }
        if self.screen == Screen::Integrations {
            self.tick_integrations(now, cx);
        }
    }

    /// When `tick` next has something to do, if anything waits on the clock.
    fn next_due(&self) -> Option<Instant> {
        [
            self.notice.as_ref().map(Notice::ends_at),
            self.setup.due(),
            self.cli_rows.next_poll(),
            (self.screen == Screen::SignIn)
                .then(|| self.sign_in.due())
                .flatten(),
            (self.screen == Screen::Integrations)
                .then(|| self.integrations.due())
                .flatten(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Draws the window again when `tick` next has something to do.
    ///
    /// CDXC:Onboarding 2026-12-26 WHY:
    /// The window used to ask for every display frame while anything waited on the clock, so a notice, an install or a browser sign-in, which look at the time once a second or less, redrew it nonstop: harmless on a graphics card, several processor cores without one.
    fn wake_when_due(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(due) = self.next_due() else {
            self.clock = None;
            return;
        };
        if self.clock.as_ref().is_some_and(|(at, _)| *at == due) {
            return;
        }
        let wait = due.saturating_duration_since(now);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.clock = None;
                cx.notify();
            });
        });
        self.clock = Some((due, task));
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        if key == "escape" && self.permissions_step.notice_open {
            self.close_skip_notice(cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" && self.close_top_sheet(cx) {
            cx.stop_propagation();
            return;
        }
        if self.sign_in_code_focused(window, cx) || self.first_words_focused(window, cx) {
            return;
        }
        match self.screen {
            Screen::Pick if matches!(key, "left" | "right" | "up" | "down") => {
                self.move_pick_focus(key, window, cx);
                cx.stop_propagation();
            }
            Screen::Integrations
                if matches!(key, "left" | "right")
                    && !self.permissions_step.notice_open
                    && !self.integrations.sheet_open =>
            {
                self.move_permission_pick(key == "right", cx);
                cx.stop_propagation();
            }
            // Enter with nothing else focused presses the screen's main button.
            _ if key == "enter" && self.focus_handle.is_focused(window) => {
                self.press_primary(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    /// The screen's main button.
    fn press_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Welcome => self.go(Screen::Look, cx),
            Screen::Look => self.go(Screen::Pick, cx),
            Screen::Pick => self.start_setup(cx),
            Screen::SettingUp => {
                if self.setup.offline() {
                    self.skip_remaining_setup(cx);
                } else if self.setup.failed() || self.setup.phase == setting_up::Phase::Paused {
                    self.retry_setup(cx);
                }
            }
            Screen::SignIn => {
                if self.sign_in_ready() {
                    self.sign_in_next(cx);
                }
            }
            Screen::Integrations => {
                if !self.permissions_step.notice_open && !self.integrations.sheet_open {
                    self.go_to_chats(cx);
                }
            }
            Screen::Migrate => self.continue_from_chats(cx),
            Screen::Done => self.start_chatting(cx),
            Screen::First => self.send_first_words(cx),
        }
        let _ = window;
    }

    fn render_notice(&self) -> Option<AnyElement> {
        let notice = self.notice.as_ref()?;
        let p = &self.palette;
        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(gpui::Hsla::from(if notice.warning {
                    p.foreground
                } else {
                    p.muted
                }))
                .when(notice.warning, |this| {
                    this.child(ui::status_mark(p, ui::Mark::Warning, 15.0))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(tr_text(notice.text.clone())),
                )
                .into_any_element(),
        )
    }
}

impl Focusable for GpuiOnboardingWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for GpuiOnboardingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        self.tick(now, cx);
        self.wake_when_due(now, cx);
        let p = self.palette;
        let (body, footer) = match self.screen {
            Screen::Welcome => self.render_welcome(cx),
            Screen::Look => self.render_look(cx),
            Screen::Pick if self.air.is_some() => self.render_air_pick(cx),
            Screen::Pick => self.render_pick(cx),
            Screen::SettingUp => self.render_setting_up(cx),
            Screen::SignIn if self.air.is_some() => self.render_air_sign_in(window, cx),
            Screen::SignIn => self.render_sign_in(window, cx),
            Screen::Integrations => self.render_integrations(cx),
            Screen::Migrate => self.render_migrate(cx),
            Screen::Done => self.render_done(cx),
            Screen::First => self.render_first(window, cx),
        };
        let overlay = match self.screen {
            Screen::Integrations if self.permissions_step.notice_open => {
                Some(self.render_skip_notice(cx))
            }
            Screen::Integrations if self.integrations.sheet_open => {
                Some(self.render_permissions_sheet(cx))
            }
            Screen::Welcome if self.video_open => Some(self.render_video_popup(window, cx)),
            _ => None,
        };
        let pointer = self.render_notification_pointer();
        let centred = self.air.is_some() && self.screen != Screen::SettingUp;
        div()
            .id("onboarding-root")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(gpui::Hsla::from(p.surface))
            .font_family(super::native_modal_kit::MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(gpui::Hsla::from(p.foreground))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .when(centred, |page| page.justify_center())
                    .px(px(48.0))
                    .pt(px(36.0))
                    .pb(px(28.0))
                    .children(self.screen_icon(window).map(|icon| {
                        div()
                            .flex_none()
                            .mb(px(16.0))
                            .child(icon)
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(760.0))
                            .when(!centred, |page| page.flex_1())
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(body),
                    )
                    .children(self.render_notice().map(|notice| {
                        div()
                            .w_full()
                            .max_w(px(760.0))
                            .pt(px(12.0))
                            .child(notice)
                            .into_any_element()
                    }))
                    .child(div().w_full().max_w(px(760.0)).pt(px(20.0)).child(footer)),
            )
            .children(overlay)
            .children(pointer)
    }
}

impl GpuiOnboardingWindow {
    /// The large icon over the screen's title.
    fn screen_icon(&self, window: &Window) -> Option<AnyElement> {
        if let Some(ghost) = self.air_ghost() {
            return Some(ghost);
        }
        let p = &self.palette;
        Some(match self.screen {
            Screen::Welcome if window.viewport_size().height < px(welcome::ICON_FROM) => {
                return None;
            }
            Screen::Welcome => ui::app_icon(p, 88.0, false),
            Screen::Look => ui::step_icon(p, "modals/settings/palette.svg"),
            Screen::Pick => ui::step_icon(p, "modals/settings/sparkles.svg"),
            Screen::SignIn => ui::step_icon(p, "modals/settings/key.svg"),
            Screen::Integrations => ui::step_icon(p, "modals/settings/puzzle.svg"),
            Screen::Migrate => ui::step_icon(p, "modals/settings/arrow-up-right.svg"),
            Screen::Done => ui::app_icon(p, 80.0, true),
            // Setting your agents up shows the agent's own logo.
            Screen::SettingUp | Screen::First => return None,
        })
    }
}

/// The footer row, centred: the round Back arrow (from the second screen on), then the screen's
/// buttons, the main one last.
///
/// CDXC:Onboarding 2026-09-15 DECISION: User: "remove the back button from the first page". Back
/// shows from the second screen on.
fn footer_row(back: Option<AnyElement>, right: Vec<AnyElement>) -> AnyElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .children(back)
        .children(right)
        .into_any_element()
}

/// Entry points the preview binary uses to open a state partway through the flow.
#[allow(dead_code)]
impl GpuiOnboardingWindow {
    pub(crate) fn preview_screen(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.go(screen, cx);
    }

    pub(crate) fn preview_pick(&mut self, agent_ids: &[&str], cx: &mut Context<Self>) {
        self.picked = agent_ids.iter().map(|id| id.to_string()).collect();
        self.picked_by_user = true;
        cx.notify();
    }

    pub(crate) fn preview_open_more(&mut self, cx: &mut Context<Self>) {
        self.more_open = true;
        cx.notify();
    }

    pub(crate) fn preview_next(&mut self, cx: &mut Context<Self>) {
        self.start_setup(cx);
    }

    /// Preview: a relaunch on Setting your agents up, waiting for Continue.
    #[allow(dead_code)]
    pub(crate) fn preview_setup_paused(&mut self, cx: &mut Context<Self>) {
        self.setup.agent_id = self.picked.first().cloned().unwrap_or_default();
        self.setup.waiting = self.picked.iter().skip(1).cloned().collect();
        self.setup.phase = setting_up::Phase::Paused;
        self.go(Screen::SettingUp, cx);
    }

    /// Preview: Set up agents later on the offline screen.
    #[allow(dead_code)]
    pub(crate) fn preview_set_up_later(&mut self, cx: &mut Context<Self>) {
        if self.setup.offline() {
            self.skip_remaining_setup(cx);
        }
    }
}

impl super::native_modal_kit::ModalCornerClose for GpuiOnboardingWindow {
    fn close_from_corner(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // Escape never closes onboarding; the corner button is the window's close.
        self.close_from_chrome(cx);
    }

    fn shows_corner_close(&self, _cx: &gpui::App) -> bool {
        !self.must_finish()
    }
}
