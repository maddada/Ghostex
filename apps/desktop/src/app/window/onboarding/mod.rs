//! Native GPUI Onboarding: the streamlined Day-0 flow (Agents, Permissions, Preferences, Start chatting)
//! with Native Chat as the default for all new users and zero terminal-based chat choices.
//!
//! CDXC:Onboarding 2026-11-24 DECISION:
//! User: "pls make native chat default for all new useres and dont even offerthem anything about
//! terminal based chat which we're taking out soon". Streamlined from 5 panels to 3 Day-0 steps:
//! 1. Agents (auto-detect CLIs, 1-click pick/install, live account sign-in check)
//! 2. Permissions (added 2026-12-06: the three permission levels, permissions_step.rs)
//! 3. Preferences (inline Experience preset, optional phone pairing, Appearance/Theme + Native Chat preview)
//! 4. Start chatting (open or add a project and preview Native Chat + Prompt Queueing)
//!
//! Telemetry (`onboarding.step`): emits `started` in `new()`, `cli_detected` once in
//! `receive_agent_hook_status()` after a completed scan finds an installed CLI, `completed` in
//! `finish()`, and `skipped` in `leave()` through `OnboardingCommand::TelemetryStep`.
//! SEE-ALSO: apps/desktop/src/app/onboarding_modal_lifecycle.rs (open, first-run gating, host commands), apps/desktop/src/bin/native_modal_demo/onboarding.rs (standalone preview), apps/desktop/src/assets/onboarding.rs (icons and pictures).
mod agent_cli;
mod agents;
mod backdrop;
mod background_notice;
mod extension;
mod first_chat;
pub(crate) mod fonts;
mod get_started;
mod import_chats;
mod install_guide;
mod interact;
mod intro_video;
mod intro_web_view;
pub(crate) mod model;
mod permissions_step;
mod primitives;
mod scan_log;
mod setup_failure_card;
mod sign_in;
mod stage;
mod text;

pub(crate) use agent_cli::AgentCliRequest;
pub(crate) use model::{CatalogAgent, OnboardingSettings, ThemeSwatchPreset, ThemeTable};

use agent_cli::CliRows;
use agents::AgentsPanelState;
use first_chat::FirstChatState;
use get_started::GetStartedState;
use gpui::StyledImage as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, ObjectFit, ParentElement as _, Render, RenderImage, Styled as _, Window, div,
    img, px,
};
use model::{ComputerUseState, DetectedAgent, FlowState};
use primitives::*;
use serde_json::{Map, Value};
use stage::*;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

static STILL_FRAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// WHY: the headless preview (native_modal_demo, `GHOSTEX_NATIVE_MODAL_DEMO_HEADLESS=1`) runs on
/// gpui's test clock, which never goes idle while every frame asks for the next one and the
/// backdrop keeps painting, so its snapshot never came. It turns both off and draws one still frame.
pub(crate) fn set_still_frames() {
    STILL_FRAMES.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn still_frames() -> bool {
    STILL_FRAMES.load(std::sync::atomic::Ordering::Relaxed)
}

/// CDXC:Onboarding 2026-09-11 WHY:
/// The onboarding renders a 1672x941 stage scaled to fit its window, so the frame keeps that aspect ratio at a size that still fits a 1440x900 screen with the menu bar and Dock.
pub(crate) const ONBOARDING_MODAL_WIDTH: f32 = 1400.0;
pub(crate) const ONBOARDING_MODAL_HEIGHT: f32 = 788.0;

/// Panel shown when the window opens (1-6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InitialPanel {
    Panel(usize),
}

/// What the app opens the onboarding with.
pub(crate) struct OnboardingConfig {
    /// The automatic first-run open: turns Browser + Files on once (CDXC:Onboarding 2026-09-11 DECISION in contract.ts).
    pub(crate) first_run: bool,
    /// The sidebar already lists a project: the last panel ends with Finish and the window may close.
    pub(crate) has_projects: bool,
    pub(crate) settings: OnboardingSettings,
    pub(crate) catalog: Vec<CatalogAgent>,
    pub(crate) theme: ThemeTable,
    /// The system appearance, for which colours the look card shows first under System.
    pub(crate) system_light: bool,
    /// gxserver's agent CLI jobs are reachable; without it missing agents offer the Install guide only.
    pub(crate) cli_available: bool,
    pub(crate) initial_panel: InitialPanel,
    /// Open on the intro video page before Welcome (the automatic first run, once per install).
    pub(crate) intro_video: bool,
    /// Say on the Agents step that macOS will show a background activity notice for Ghostex's
    /// server (the automatic first run on macOS).
    pub(crate) background_notice: bool,
    /// Why this computer cannot show agent alerts, if it is known (Linux without notify-send,
    /// Windows with Ghostex's notifications off).
    pub(crate) notification_problem: Option<String>,
    /// Draws the window's backdrop for a set of settings, for the Appearance card's Window art
    /// tiles and the Native Chat preview (`window_art_style_preview` in the app).
    pub(crate) art_preview: ArtPreviewSource,
}

/// One picture of the window's backdrop as the settings would draw it: the artwork in its style on
/// the work area colour (`base`, 0xRRGGBB) under its dimming, and how much of that colour the
/// sidebar and the work area lay over it.
#[derive(Clone)]
pub(crate) struct ArtPreview {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) base: u32,
    pub(crate) sidebar: f32,
    pub(crate) work_area: f32,
}

/// Makes an [`ArtPreview`] for a settings object in the light (`true`) or dark appearance, or
/// `None` when they paint no artwork or while it is being drawn (every window redraws when it is
/// ready).
pub(crate) type ArtPreviewSource =
    Rc<dyn Fn(&Map<String, Value>, bool, &mut App) -> Option<ArtPreview>>;

/// Where the flow goes once it closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FinishTarget {
    /// Close only.
    None,
    /// Close and open a new Native Chat with this agent, its composer focused (Start chatting).
    Chat(String),
    /// Settings, optionally on one of its pages (`theme`).
    Settings(Option<&'static str>),
}

/// What the devices and look pages queued for after setup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AfterSetup {
    /// "Pair my phone after setup": the Connect a Device window.
    pub(crate) pair_phone: bool,
    /// "Add another computer after setup": Settings > Remote on its Add a computer dialog.
    pub(crate) add_computer: bool,
    /// "All options" on Make it yours: open the floating Theme Editor right after setup.
    pub(crate) open_theme_editor: bool,
}

/// Commands the onboarding sends to the app. Each maps to the bridge message the React page posted.
#[derive(Clone, Debug)]
pub(crate) enum OnboardingCommand {
    /// `updateSettingsPatch` with `source: firstLaunch:preferences`.
    UpdateSettings(Map<String, Value>),
    /// Open a native file picker for Themes > Artwork > Your image… (`setYourImage`).
    PickWindowArtImage {
        light: bool,
    },
    /// `requestAgentHookStatus`.
    RescanAgents,
    /// `requestGhostexCliStatus`.
    RequestCliStatus,
    /// `installAgentHooks`.
    InstallAgentHooks(Vec<String>),
    /// `installCuaDriver` when the driver is missing, then `installComputerUseSkill`.
    InstallComputerUse {
        install_driver: bool,
    },
    OpenAccessibilityPreferences,
    OpenScreenRecordingPreferences,
    OpenExternalUrl(String),
    /// `completeFirstLaunchSetup`, then open `FinishTarget` (and Add Project when the app has no
    /// project yet), and queue what the devices page asked for.
    Finish(FinishTarget, AfterSetup),
    /// Close without a project: setup is not marked finished, so it comes back on the next launch
    /// while there is still no project, and Add Project opens so the app is never an empty shell.
    Leave,
    /// The user left the intro video page: it is not shown again.
    IntroVideoSeen,
    /// `/api/agentSignIn` for the chosen agent: `status`, `start` (its own browser sign-in) or `cancel`.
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
    /// Retry on a failed setup step's card: the Settings command that runs it again.
    RetrySetupStep(&'static str),
    /// `/api/agentCliMaintenance` for one agent.
    AgentCli {
        request_id: u64,
        agent_id: String,
        request: AgentCliRequest,
    },
    /// Zero-PII onboarding funnel milestone (`onboarding.step`).
    TelemetryStep(&'static str),
}

pub(crate) type OnboardingHost = Rc<dyn Fn(OnboardingCommand, &mut App)>;

const KEY_CONTEXT: &str = "GxOnboarding";
gpui::actions!(
    gx_onboarding,
    [FocusNext, FocusPrevious, Activate, ActivateSpace]
);

/// A cross-faded pair of backdrop frames.
struct FrameSet {
    previous: Option<Arc<RenderImage>>,
    current: Option<Arc<RenderImage>>,
    swapped_at: Instant,
    fade: Duration,
}

impl FrameSet {
    fn new(fade: Duration) -> Self {
        Self {
            previous: None,
            current: None,
            swapped_at: Instant::now(),
            fade,
        }
    }

    /// Takes a new frame and hands back the one that can leave the sprite atlas.
    fn push(&mut self, image: Arc<RenderImage>, now: Instant) -> Option<Arc<RenderImage>> {
        let retired = self.previous.take();
        self.previous = self.current.take();
        self.current = Some(image);
        self.swapped_at = now;
        retired
    }

    fn layers(&self, now: Instant) -> Vec<(Arc<RenderImage>, f32)> {
        let mut layers = Vec::new();
        let t = (now.saturating_duration_since(self.swapped_at).as_secs_f32()
            / self.fade.as_secs_f32().max(1e-3))
        .clamp(0.0, 1.0);
        if let Some(previous) = &self.previous
            && t < 1.0
        {
            layers.push((previous.clone(), 1.0));
        }
        if let Some(current) = &self.current {
            layers.push((
                current.clone(),
                if self.previous.is_some() { t } else { 1.0 },
            ));
        }
        layers
    }

    fn drain(&mut self) -> Vec<Arc<RenderImage>> {
        [self.previous.take(), self.current.take()]
            .into_iter()
            .flatten()
            .collect()
    }
}

struct Toast {
    message: String,
    shown_at: Instant,
    /// A failure or warning: drawn with a warning mark instead of the check.
    warning: bool,
    /// A failed setup step's card: it stays until the user closes it or presses Retry.
    failure: Option<setup_failure_card::SetupFailureCard>,
}

/// The browser skill while the install Fast Computer & Browser use started runs.
#[derive(Clone, Copy)]
struct BrowserSkillPending {
    /// Installed (true) or removed (false) once the run ends.
    target: bool,
    deadline: Instant,
}

pub(crate) struct GpuiOnboardingWindow {
    host: OnboardingHost,
    focus_handle: FocusHandle,
    first_run: bool,
    background_notice: bool,
    has_projects: bool,
    catalog: Vec<CatalogAgent>,
    theme: model::ThemeTable,
    system_light: bool,
    cli_available: bool,
    notification_problem: Option<String>,
    art_preview: ArtPreviewSource,
    settings: OnboardingSettings,
    panel: usize,
    flow: FlowState,
    /// When the current panel (or the finished screen) mounted: the scene's fade-in and every
    /// demo clock count from here.
    scene_started: Instant,
    opened_at: Instant,
    transitions: Transitions,
    toast: Option<Toast>,
    agents: Vec<DetectedAgent>,
    /// Bumped with every new detection payload, the way React sees a new `agents` array.
    agents_revision: u64,
    agents_loading: bool,
    /// Latches `onboarding.step` (`cli_detected`) to at most once per onboarding window open.
    cli_detected_reported: bool,
    hook_status: Option<Value>,
    cli_status: Option<Value>,
    computer_use_install_requested: bool,
    computer_use_install_deadline: Option<Instant>,
    browser_skill_pending: Option<BrowserSkillPending>,
    cli_rows: CliRows,
    next_request_id: u64,
    agents_panel: AgentsPanelState,
    get_started: GetStartedState,
    first_chat: FirstChatState,
    /// Step 2, Import chats, and whether it shows (import_chats.rs).
    import_step: import_chats::ImportStepState,
    /// The Permissions step (permissions_step.rs).
    permissions_step: permissions_step::PermissionsStepState,
    /// `MoreMenu` open on the Workspace preview.
    menu_open: bool,
    workspace_menu_opened: Instant,
    /// When a press outside the demo workspace's ⋯ menu closed it: that press's click on the ⋯
    /// button is the closing half of a toggle and must not reopen it.
    workspace_menu_dismissed: Option<Instant>,
    veil: FrameSet,
    nebula: FrameSet,
    vignette: Option<Arc<RenderImage>>,
    grain: Option<Arc<RenderImage>>,
    closed: bool,
    /// Keyboard focus: which control holds it, the tab order and each control's action.
    focus: interact::FocusState,
    /// The Install guide list's scroll position, for its scrollbar.
    guide_scroll: gpui::ScrollHandle,
    /// The intro video page, while it is the page shown (intro_video.rs).
    intro: Option<intro_video::IntroVideo>,
    /// The chosen agent's sign-in, read on the Agents panel (sign_in.rs).
    sign_in: sign_in::SignInState,
    /// The box for the code the sign-in page shows (sign_in.rs).
    sign_in_code: sign_in::SignInCodeField,
}

impl GpuiOnboardingWindow {
    pub(crate) fn new(
        config: OnboardingConfig,
        host: OnboardingHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        fonts::register(cx);
        // Tab / Enter / Space are bound in the onboarding's own key context so they outrank any
        // app-wide binding for the same keys (the window root's focus cycling).
        static KEYS: std::sync::Once = std::sync::Once::new();
        KEYS.call_once(|| {
            cx.bind_keys([
                gpui::KeyBinding::new("tab", FocusNext, Some(KEY_CONTEXT)),
                gpui::KeyBinding::new("shift-tab", FocusPrevious, Some(KEY_CONTEXT)),
                gpui::KeyBinding::new("enter", Activate, Some(KEY_CONTEXT)),
                gpui::KeyBinding::new("space", ActivateSpace, Some(KEY_CONTEXT)),
            ]);
        });
        interact::reset();
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let now = Instant::now();
        let InitialPanel::Panel(panel) = config.initial_panel;
        let panel = panel.clamp(1, PANEL_COUNT);
        let vignette = backdrop::render_vignette();
        let intro_video = config.intro_video;
        let mut this = Self {
            host,
            focus_handle,
            first_run: config.first_run,
            background_notice: config.background_notice,
            has_projects: config.has_projects,
            catalog: config.catalog,
            theme: config.theme,
            system_light: config.system_light,
            cli_available: config.cli_available,
            notification_problem: config.notification_problem,
            art_preview: config.art_preview,
            settings: config.settings,
            panel,
            flow: FlowState::default(),
            scene_started: now,
            opened_at: now,
            transitions: Transitions::default(),
            toast: None,
            agents: Vec::new(),
            agents_revision: 0,
            agents_loading: false,
            cli_detected_reported: false,
            hook_status: None,
            cli_status: None,
            computer_use_install_requested: false,
            computer_use_install_deadline: None,
            browser_skill_pending: None,
            cli_rows: CliRows::default(),
            next_request_id: 1,
            agents_panel: AgentsPanelState::new(now),
            get_started: GetStartedState::default(),
            first_chat: FirstChatState::new(now),
            import_step: import_chats::ImportStepState::new(),
            permissions_step: Default::default(),
            menu_open: false,
            workspace_menu_opened: now,
            workspace_menu_dismissed: None,
            veil: FrameSet::new(Duration::from_millis(1000 / 12)),
            nebula: FrameSet::new(Duration::from_millis(500)),
            vignette: pixels_to_image(vignette),
            grain: None,
            closed: false,
            focus: interact::FocusState::default(),
            guide_scroll: gpui::ScrollHandle::new(),
            intro: None,
            sign_in: sign_in::SignInState::default(),
            sign_in_code: sign_in::SignInCodeField::default(),
        };
        this.get_started.reset(&this.settings, this.system_light);
        // CDXC:Onboarding 2026-09-11 DECISION:
        // User: "if it's first run ever browser/docs is actually applied as default enabled; for regular current users if they revisit the onboarding by clicking on the setup button in the tips dropdown this shouldn't happen."
        // CDXC:Onboarding 2026-11-24 DECISION:
        // Brand-new users start straight in Native Chat (`preferredAgentInterface = "chat"`) with
        // the Regular experience preset (`chatComposerTerminalButton = false`), while preserving
        // any explicit preference an existing user already saved.
        if this.first_run {
            let mut patch = model::views_patch(&[
                (model::ViewKey::Browser, true),
                (model::ViewKey::Docs, true),
                (model::ViewKey::Code, false),
                (model::ViewKey::Kanban, false),
                (model::ViewKey::Automate, false),
            ]);
            // CDXC:Onboarding 2026-11-11 DECISION:
            // User, on the first-run page (step 8, Workspace): "keep this but make spaces enabled by default". A first run turns Spaces on, as it turns Browser and Files on; the setting's own default stays off, so nobody who already uses Ghostex finds Spaces turned on by an update.
            patch.insert("sidebarSpacesEnabled".to_string(), Value::Bool(true));
            if !this.settings.preferred_interface_explicit {
                patch.insert(
                    "preferredAgentInterface".to_string(),
                    Value::String("chat".to_string()),
                );
                let mut candidate = serde_json::Map::new();
                candidate.insert(
                    "preferredAgentInterface".to_string(),
                    Value::String("chat".to_string()),
                );
                candidate.insert(
                    "agentSessionMode".to_string(),
                    Value::Object(this.settings.agent_session_mode.clone()),
                );
                if ghostex_settings_catalog::apply_fresh_install_native_defaults(&mut candidate)
                    && let Some(modes) = candidate.remove("agentSessionMode")
                {
                    patch.insert("agentSessionMode".to_string(), modes);
                }
            }
            for (key, value) in ghostex_settings_catalog::experience::writes_all(
                ghostex_settings_catalog::experience::FIRST_RUN_PRESET,
            ) {
                patch.insert(key.to_string(), value);
            }
            this.update_settings(patch, cx);
        }
        // The page only exposes a rescan, so detection and the CLI status are asked for on open.
        this.agents_loading = true;
        this.send(OnboardingCommand::TelemetryStep("started"), cx);
        this.send(OnboardingCommand::RescanAgents, cx);
        this.send(OnboardingCommand::RequestCliStatus, cx);
        // Whether step 2 (Import chats) shows depends on what gxserver finds on this computer; the
        // first run never shows it, so it asks nothing.
        if !this.first_run {
            this.count_import_chats(true, cx);
        }
        this.mount_panel(now, cx);
        this.start_backdrop(cx);
        if intro_video {
            this.start_intro_video();
        }
        this
    }

    fn send(&self, command: OnboardingCommand, cx: &mut App) {
        (self.host)(command, cx);
    }

    /// Writes a settings patch and shows it at once (the host echoes the saved settings back).
    fn update_settings(&mut self, patch: Map<String, Value>, cx: &mut Context<Self>) {
        self.settings.apply_patch(&patch);
        self.send(OnboardingCommand::UpdateSettings(patch), cx);
        cx.notify();
    }

    fn next_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id += 1;
        id
    }

    /// `go(next)`: switch panel.
    fn go(&mut self, next: usize, cx: &mut Context<Self>) {
        let mut next = next.clamp(1, PANEL_COUNT);
        // Import chats is skipped, both ways, where no app with chats was found.
        if next == IMPORT_PANEL && !self.import_shown() {
            next = if self.panel > IMPORT_PANEL {
                AGENTS_PANEL
            } else {
                PERMISSIONS_PANEL
            };
        }
        let changed = next != self.panel;
        if changed && self.panel == AGENTS_PANEL {
            self.save_shown_default_agent(cx);
        }
        if changed && self.panel == PERMISSIONS_PANEL {
            self.save_shown_permission_level(cx);
        }
        if changed && self.panel == PREFERENCES_PANEL {
            self.keep_experience(cx);
            self.persist_analytics_choice(cx);
        }
        self.panel = next;
        if changed {
            self.scene_started = Instant::now();
            self.menu_open = false;
            self.mount_panel(self.scene_started, cx);
            self.focus.anchor.set(interact::TabAnchor::PanelStart);
        }
        cx.notify();
    }

    /// The panels this onboarding shows, in order: Import chats only where an app has chats, and
    /// never on the automatic first run (CDXC:ChatImport 2026-12-06 in stage.rs).
    fn visible_panels(&self) -> Vec<usize> {
        (1..=PANEL_COUNT)
            .filter(|panel| *panel != IMPORT_PANEL || self.import_shown())
            .collect()
    }

    /// Whether Import chats is one of the steps: a reopen from Tips > Setup on a computer where an
    /// app has chats. The first run leaves it to the sidebar's import card and ☰ Import Chats.
    fn import_shown(&self) -> bool {
        !self.first_run && self.import_step.available()
    }

    /// `panel`'s place among the panels shown, from 1: the "Step N" and "0N / 0M" numbers.
    pub(super) fn step_number(&self, panel: usize) -> usize {
        self.visible_panels()
            .iter()
            .position(|shown| *shown == panel)
            .map_or(panel, |index| index + 1)
    }

    /// Resets the local state of the panel that is now shown, the way React remounts it.
    fn mount_panel(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.cli_rows.clear();
        match self.panel {
            AGENTS_PANEL => self.mount_agents_panel(now, cx),
            IMPORT_PANEL => {}
            PERMISSIONS_PANEL => self.mount_permissions_step(),
            PREFERENCES_PANEL => self.get_started.reset(&self.settings, self.system_light),
            _ => self.first_chat = FirstChatState::new(now),
        }
    }

    fn show_toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some(Toast {
            message: message.into(),
            shown_at: Instant::now(),
            warning: false,
            failure: None,
        });
        cx.notify();
    }

    fn show_warning_toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.toast = Some(Toast {
            message: message.into(),
            shown_at: Instant::now(),
            warning: true,
            failure: None,
        });
        cx.notify();
    }

    /// An app toast raised while the onboarding is open (an install's progress or outcome).
    ///
    /// CDXC:Onboarding 2026-10-28 WHY:
    /// App toasts sit at the bottom centre of the main window, and the onboarding is centred over
    /// that window, so on a screen the onboarding nearly fills they covered its Next and Open
    /// Ghostex buttons. While the onboarding is open they show in its own toast at the top of the
    /// stage instead.
    pub(crate) fn receive_app_toast(
        &mut self,
        level: &str,
        title: &str,
        description: &str,
        cx: &mut Context<Self>,
    ) {
        let title = title.trim();
        let description = description.trim();
        let message = if description.is_empty() || description == title {
            title.to_string()
        } else {
            format!("{title}: {description}")
        };
        if matches!(level, "warning" | "error") {
            self.show_warning_toast(message, cx);
        } else {
            self.show_toast(message, cx);
        }
    }

    /// `finishOnboarding`: record completion, close, and queue what the devices page's switches asked for.
    fn finish(&mut self, target: FinishTarget, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.save_shown_default_agent(cx);
        self.persist_analytics_choice(cx);
        self.closed = true;
        let after = AfterSetup {
            pair_phone: self.flow.phone_queued,
            add_computer: self.flow.computer_queued,
            open_theme_editor: self.flow.theme_editor_queued,
        };
        self.send(OnboardingCommand::TelemetryStep("completed"), cx);
        self.send(OnboardingCommand::Finish(target, after), cx);
    }

    /// CDXC:Onboarding 2026-11-21 DECISION:
    /// User (Q4369): setup saves the default agent it shows. The Agents step marks the first
    /// installed agent as the default when the stored one (Codex out of the box) isn't installed,
    /// but only a click on a row saved it, so Next and Finish left Codex as the default on a
    /// computer without Codex and Ask Ghostex AI started on it. Leaving the step, and finishing
    /// setup, now save the default the step shows. Waits for the agent scan, so a partial list
    /// never replaces a default that is installed.
    fn save_shown_default_agent(&mut self, cx: &mut Context<Self>) {
        if self.agents.is_empty() || self.agents_loading {
            return;
        }
        let Some(shown) = model::default_agent_id(&self.settings, &self.agents) else {
            return;
        };
        if shown == self.settings.default_prompt_agent_id {
            return;
        }
        let mut patch = Map::new();
        patch.insert("defaultPromptAgentId".into(), Value::String(shown));
        self.update_settings(patch, cx);
    }

    /// Closing without a project (the window's close control, or skipping setup on Get started).
    ///
    /// CDXC:Onboarding 2026-10-28 WHY:
    /// Skipping setup with no project used to record setup as finished and drop the user into an
    /// empty app, and the window had no close control until a project existed. Leaving now keeps
    /// setup unfinished (it returns on the next launch while there is still no project) and opens
    /// Add Project, which works from a typed path everywhere; only finishing with a project, or
    /// closing once one exists, counts as done.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.send(OnboardingCommand::TelemetryStep("skipped"), cx);
        self.send(OnboardingCommand::Leave, cx);
    }

    /// The computer's appearance, pushed whenever it changes. On Linux the desktop portal answers
    /// after the window may already be open, so the value read at open can be the light default.
    pub(crate) fn set_system_light(&mut self, system_light: bool, cx: &mut Context<Self>) {
        if self.system_light == system_light {
            return;
        }
        self.system_light = system_light;
        self.get_started
            .system_appearance_changed(&self.settings, system_light);
        cx.notify();
    }

    pub(crate) fn has_projects(&self) -> bool {
        self.has_projects
    }

    /// The window's close control: finishes setup once a project exists, otherwise leaves it.
    pub(crate) fn close_from_chrome(&mut self, cx: &mut Context<Self>) {
        if self.has_projects {
            self.finish(FinishTarget::None, cx);
        } else {
            self.leave(cx);
        }
    }

    fn popup_open(&self) -> bool {
        self.agents_panel.guide_open
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        if self.panel == AGENTS_PANEL && self.agents_panel.guide_open {
            self.agents_panel.guide_open = false;
            self.cli_rows.clear_lazy();
        }
        cx.notify();
    }

    fn computer_use_state(&self) -> ComputerUseState {
        model::computer_use_state(
            self.cli_status.as_ref(),
            self.computer_use_install_requested,
        )
    }

    fn browser_skill_installed(&self) -> bool {
        self.cli_status
            .as_ref()
            .and_then(|status| status.get("browserSkillInstalled"))
            .and_then(Value::as_bool)
            == Some(true)
    }

    /// What the browser skill switch shows: where a running install or removal is headed, or
    /// what is installed.
    fn browser_skill_shown_on(&self) -> bool {
        self.browser_skill_pending
            .map_or_else(|| self.browser_skill_installed(), |pending| pending.target)
    }

    /// The status shows the install landed. It runs beside Fast Computer & Browser use, whose
    /// own toast (what the computer asks for) stays up; only a failure says anything.
    fn settle_browser_skill(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.browser_skill_pending else {
            return;
        };
        if self.browser_skill_installed() != pending.target {
            return;
        }
        self.browser_skill_pending = None;
        cx.notify();
    }

    // Host replies ---------------------------------------------------------------------------

    /// An `agentHookStatus` payload (a partial of the progressive walk, the final one, or an install reply).
    pub(crate) fn receive_agent_hook_status(&mut self, payload: Value, cx: &mut Context<Self>) {
        let complete = payload.get("complete").and_then(Value::as_bool) != Some(false);
        let agents = model::detected_agents_from_hook_status(&payload, &self.catalog);
        self.hook_status = Some(payload);
        let previous_loading = self.agents_loading;
        self.agents = agents;
        self.agents_revision += 1;
        if complete {
            self.agents_loading = false;
            if !self.cli_detected_reported && self.agents.iter().any(|agent| agent.installed) {
                self.cli_detected_reported = true;
                self.send(OnboardingCommand::TelemetryStep("cli_detected"), cx);
            }
        }
        self.after_agents_changed(previous_loading, cx);
        cx.notify();
    }

    /// A `ghostexCliStatus` payload.
    pub(crate) fn receive_cli_status(&mut self, payload: Value, cx: &mut Context<Self>) {
        let installed = |key: &str| payload.get(key).and_then(Value::as_bool) == Some(true);
        if installed("cuaDriverInstalled") && installed("computerUseSkillInstalled") {
            self.computer_use_install_requested = false;
            self.computer_use_install_deadline = None;
        }
        self.cli_status = Some(payload);
        self.settle_browser_skill(cx);
        cx.notify();
    }

    /// A `settingsActionStatus` payload: the Computer Use install's outcome.
    pub(crate) fn receive_settings_action_status(
        &mut self,
        payload: &Value,
        cx: &mut Context<Self>,
    ) {
        let action = payload.get("action").and_then(Value::as_str);
        let available = payload.get("available").and_then(Value::as_bool) == Some(true);
        let message = payload
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|message| !message.is_empty());
        let details = payload
            .get("details")
            .and_then(Value::as_str)
            .map(str::to_string);
        // The browser skill and Computer Use run quietly (no app toast): a failure is said here,
        // with why, Retry and Copy details (CDXC:Onboarding 2026-12-08 in setup_failure.rs).
        if action == Some("installBrowserUseSkill") && self.browser_skill_pending.is_some() {
            if !available {
                self.browser_skill_pending = None;
                self.receive_setup_failure(
                    "Browser skill install failed",
                    message.unwrap_or("The browser skill could not be added."),
                    details,
                    Some("installBrowserUseSkill"),
                    cx,
                );
            }
            cx.notify();
            return;
        }
        if !self.computer_use_install_requested {
            return;
        }
        if action == Some("installComputerUseSkill") && !available {
            self.receive_setup_failure(
                "Cua Driver skill install failed",
                message.unwrap_or("Computer Use could not be installed."),
                details,
                Some("installComputerUseSkill"),
                cx,
            );
        }
        match action {
            // The Trycua installer's exit; a failure ends "installing" (the app already toasts it).
            Some("installCuaDriver") if !available => {
                self.computer_use_install_requested = false;
                self.computer_use_install_deadline = None;
            }
            Some("installComputerUseSkill") => {
                self.computer_use_install_deadline = None;
                if !available {
                    self.computer_use_install_requested = false;
                }
            }
            _ => return,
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

    // Time ------------------------------------------------------------------------------------

    /// Runs everything that waits on the clock: the scan log reveal, the "Connected" hold, the
    /// agent CLI polls and the toast.
    fn tick(&mut self, now: Instant, cx: &mut Context<Self>) {
        if let Some(toast) = &self.toast
            && toast.failure.is_none()
            && now.saturating_duration_since(toast.shown_at)
                >= Duration::from_millis(if toast.warning {
                    TOAST_MS * 3
                } else {
                    TOAST_MS
                })
        {
            self.toast = None;
        }
        if let Some(pending) = self.browser_skill_pending
            && now >= pending.deadline
        {
            self.browser_skill_pending = None;
        }
        if let Some(deadline) = self.computer_use_install_deadline
            && now >= deadline
        {
            // CDXC:Onboarding 2026-09-28 WHY: the React host rejected the skill install after 150 s without an answer; the same deadline ends "installing" here.
            self.computer_use_install_deadline = None;
            self.computer_use_install_requested = false;
        }
        self.tick_cli_rows(now, cx);
        self.tick_intro_video(cx);
        if self.panel == AGENTS_PANEL {
            self.tick_agents(now, cx);
            self.tick_sign_in(now, cx);
        }
    }

    fn start_backdrop(&mut self, cx: &mut Context<Self>) {
        let background = cx.background_executor().clone();
        let opened_at = self.opened_at;
        cx.spawn(async move |this, cx| {
            let grain = background
                .spawn(async move { backdrop::render_grain().and_then(pixels_to_image) })
                .await;
            if this
                .update(cx, |this, cx| {
                    this.grain = grain;
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            let mut last_nebula: Option<Instant> = None;
            loop {
                let frame_started = Instant::now();
                let veil_time = frame_started
                    .saturating_duration_since(opened_at)
                    .as_secs_f32()
                    * 0.6;
                let veil = background
                    .spawn(async move {
                        pixels_to_image(backdrop::render_veil(veil_time, VEIL_SATURATION))
                    })
                    .await;
                let nebula = if last_nebula.is_none_or(|at| {
                    frame_started.saturating_duration_since(at) >= Duration::from_millis(500)
                }) {
                    last_nebula = Some(frame_started);
                    // The React clock starts 40 s in.
                    let t = 40.0
                        + frame_started
                            .saturating_duration_since(opened_at)
                            .as_secs_f32();
                    background
                        .spawn(async move { pixels_to_image(backdrop::render_nebula(t)) })
                        .await
                } else {
                    None
                };
                let alive = this.update(cx, |this, cx| {
                    let now = Instant::now();
                    let mut retired = Vec::new();
                    if let Some(veil) = veil {
                        retired.extend(this.veil.push(veil, now));
                    }
                    if let Some(nebula) = nebula {
                        retired.extend(this.nebula.push(nebula, now));
                    }
                    for image in retired {
                        cx.drop_image(image, None);
                    }
                    true
                });
                if !matches!(alive, Ok(true)) || still_frames() {
                    return;
                }
                let spent = frame_started.elapsed();
                let interval = Duration::from_millis(1000 / 12);
                if spent < interval {
                    cx.background_executor().timer(interval - spent).await;
                }
            }
        })
        .detach();
    }

    /// Releases the backdrop bitmaps from the sprite atlas; the lifecycle calls it before removing the window.
    pub(crate) fn release_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut images = self.veil.drain();
        images.extend(self.nebula.drain());
        images.extend(self.vignette.take());
        images.extend(self.grain.take());
        for image in images {
            let _ = window.drop_image(image.clone());
            cx.drop_image(image, None);
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The arrows move the caret in the sign-in code box, not between pages.
        if self.sign_in_code_focused(window, cx) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if key == "escape" && self.popup_open() {
            self.close_popup(cx);
            cx.stop_propagation();
            return;
        }
        if self.menu_open && key == "escape" {
            self.menu_open = false;
            cx.notify();
            return;
        }
        // Escape, like Continue, skips the intro video into setup (CDXC:Onboarding 2026-12-03 in intro_video.rs).
        if self.intro_video_active() && intro_video::leaves_intro_video(key, &modifiers) {
            self.leave_intro_video(cx);
            cx.stop_propagation();
            return;
        }
        if key != "right" && key != "left" {
            return;
        }
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.shift {
            return;
        }
        if self.intro_video_active() {
            cx.stop_propagation();
            return;
        }
        if self.popup_open() {
            return;
        }
        if self.slider_key(key == "right", cx) {
            cx.stop_propagation();
            return;
        }
        let next = if key == "right" {
            self.panel + 1
        } else {
            self.panel.saturating_sub(1).max(1)
        };
        self.go(next, cx);
        cx.stop_propagation();
    }

    // Chrome ----------------------------------------------------------------------------------

    fn divider_x(&self) -> f32 {
        PANEL_DIVIDER_X[self.panel - 1]
    }

    fn render_backdrop(&self, s: S, now: Instant, divider: f32) -> AnyElement {
        let layer = |image: Arc<RenderImage>, opacity: f32| {
            img(image)
                .absolute()
                .left_0()
                .top_0()
                .size_full()
                .object_fit(ObjectFit::Fill)
                .opacity(opacity)
        };
        let veil_offset = VEIL_LEFT - divider;
        div()
            .absolute()
            .left_0()
            .top_0()
            .w(s.px(STAGE_WIDTH))
            .h(s.px(STAGE_HEIGHT))
            .bg(hex(0x07080b))
            .children(
                self.nebula
                    .layers(now)
                    .into_iter()
                    .map(|(image, opacity)| layer(image, opacity)),
            )
            .when(divider < STAGE_WIDTH, |this| {
                this.child(
                    abs(
                        s,
                        divider,
                        0.0,
                        Some(STAGE_WIDTH - divider),
                        Some(STAGE_HEIGHT),
                    )
                    .overflow_hidden()
                    .child(
                        abs(
                            s,
                            veil_offset,
                            0.0,
                            Some(STAGE_WIDTH - VEIL_LEFT),
                            Some(STAGE_HEIGHT),
                        )
                        .children(
                            self.veil
                                .layers(now)
                                .into_iter()
                                .map(|(image, opacity)| layer(image, opacity)),
                        ),
                    ),
                )
            })
            .into_any_element()
    }

    fn render_overlays(&self, s: S) -> AnyElement {
        div()
            .absolute()
            .left_0()
            .top_0()
            .w(s.px(STAGE_WIDTH))
            .h(s.px(STAGE_HEIGHT))
            .overflow_hidden()
            .when_some(self.vignette.clone(), |this, vignette| {
                this.child(
                    img(vignette)
                        .absolute()
                        .left_0()
                        .top_0()
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                )
            })
            // `.grain`: the 160px noise tile repeated over the stage at 55%.
            .when_some(self.grain.clone(), |this, grain| {
                this.child(
                    img(grain)
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(s.px(backdrop::GRAIN_STAGE_SIZE.0))
                        .h(s.px(backdrop::GRAIN_STAGE_SIZE.1))
                        .opacity(0.55)
                        .object_fit(ObjectFit::Fill),
                )
            })
            .into_any_element()
    }

    fn render_chrome(&self, s: S, now: Instant, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let divider = self
            .transitions
            .value("divider", self.divider_x(), STAGE_MOVE, now);
        let lockup_x =
            self.transitions
                .value("lockup", PANEL_LOCKUP_X[self.panel - 1], STAGE_MOVE, now);
        let foot_right =
            self.transitions
                .value("foot-right", foot_right_x(self.panel), STAGE_MOVE, now);
        let mut elements = Vec::new();
        if self.divider_x() < STAGE_WIDTH || divider < STAGE_WIDTH - 0.5 {
            // `.divider`: a hairline graded 0.09 -> 0.045 (55%) -> 0.07 top to bottom.
            elements.push(
                abs(s, divider, 0.0, Some(1.0), Some(STAGE_HEIGHT))
                    .flex()
                    .flex_col()
                    .child(div().h(relative(0.55)).w_full().bg(gpui::linear_gradient(
                        180.0,
                        gpui::linear_color_stop(white(0.09), 0.0),
                        gpui::linear_color_stop(white(0.045), 1.0),
                    )))
                    .child(div().flex_1().w_full().bg(gpui::linear_gradient(
                        180.0,
                        gpui::linear_color_stop(white(0.045), 0.0),
                        gpui::linear_color_stop(white(0.07), 1.0),
                    )))
                    .into_any_element(),
            );
        }
        elements.push(
            abs(s, lockup_x - 9.0, 19.0, None, None)
                .flex()
                .items_center()
                .gap(s.px(12.0))
                .child(ghostex_logo(s, 34.0, false))
                .child(
                    sans(s, 17.0, 500.0, hex(0xe5e9f1))
                        .line_height(s.px(17.0))
                        .child(ghostex_i18n::tr("Ghostex")),
                )
                .into_any_element(),
        );
        elements.push(
            abs(s, STAGE_WIDTH - 46.0 - 120.0, 28.0, Some(120.0), None)
                .flex()
                .justify_end()
                .child(tracked_text(
                    s,
                    format!("{:02}", self.step_number(self.panel)),
                    fonts::PLEX_MONO,
                    400.0,
                    17.0,
                    17.0,
                    0.04,
                    hex(0x6a739a),
                ))
                .child(tracked_text(
                    s,
                    " ",
                    fonts::PLEX_MONO,
                    400.0,
                    17.0,
                    17.0,
                    0.04,
                    hex(0xeef1f7),
                ))
                .child(tracked_text(
                    s,
                    format!("/ 0{}", self.visible_panels().len()),
                    fonts::PLEX_MONO,
                    400.0,
                    17.0,
                    17.0,
                    0.04,
                    hex(0xd3d9e4),
                ))
                .into_any_element(),
        );
        elements.push(
            abs(
                s,
                FOOT_LEFT,
                FOOT_TOP,
                Some(foot_right - FOOT_LEFT),
                Some(FOOT_HEIGHT),
            )
            .flex()
            .items_center()
            // CDXC:Onboarding 2026-09-15 DECISION: User: "remove the back button from the first page". Back only renders from panel 2 on.
            .when(self.panel > 1, |this| {
                // `.back`: no transition of its own, so the host's 120ms button transition.
                let color = interact::hover_color(
                    "onboarding-back",
                    "color",
                    hex(0xdfe4ee),
                    gpui::white(),
                    interact::BUTTON_MS,
                );
                this.child(
                    self.control(
                        s,
                        div()
                            .id("onboarding-back")
                            .relative()
                            .flex()
                            .items_center()
                            .gap(s.px(13.0))
                            .h(s.px(44.0))
                            .cursor_pointer()
                            .text_color(color)
                            .child(icon(s, "arrowL", 18.0, 1.6, color))
                            .child(sans(s, 17.0, 400.0, color).child(ghostex_i18n::tr("Back"))),
                        "onboarding-back",
                        interact::Ring::new(0.0, 0.0),
                        interact::Keys::EnterSpace,
                        cx,
                        |this, _, cx| {
                            let previous = this.panel.saturating_sub(1).max(1);
                            this.go(previous, cx);
                        },
                    ),
                )
            })
            .into_any_element(),
        );
        elements
    }

    /// CDXC:Onboarding 2026-09-15 DECISION:
    /// User: "make the 5 progress dots appear on the top left of the right half of the modal". They sit just right of the divider; the full-width last panel has no right half, so there they stay centred. This moves the 2026-09-12 request to put "the stepper dots at the bottom to the top center" into the stage header.
    fn render_dots(&self, s: S, now: Instant, cx: &mut Context<Self>) -> AnyElement {
        let divider_target = self.divider_x();
        // Just right of the divider; the full-width last panel has no right half, so they centre there.
        let panels = self.visible_panels();
        let dots_width = panels
            .iter()
            .map(|panel| {
                self.transitions.value(
                    &format!("dot-w-{panel}"),
                    if *panel == self.panel { 22.0 } else { 6.0 },
                    (Duration::from_millis(300), Ease::Ease),
                    now,
                )
            })
            .collect::<Vec<_>>();
        let row_width: f32 = dots_width.iter().map(|width| width + 10.0).sum::<f32>()
            + 4.0 * (panels.len() as f32 - 1.0);
        let target_left = if divider_target < STAGE_WIDTH {
            divider_target + DOTS_INSET
        } else {
            STAGE_WIDTH / 2.0 - row_width / 2.0
        };
        let left = self
            .transitions
            .value("dots-left", target_left, STAGE_MOVE, now);
        abs(s, left, 27.0, None, None)
            .flex()
            .gap(s.px(4.0))
            .children(panels.iter().copied().enumerate().map(|(index, panel)| {
                let key = format!("onboarding-dot-{index}");
                let state = if panel == self.panel {
                    hex(0x8c98c2)
                } else if panel < self.panel {
                    hex(0x565e72)
                } else {
                    hex(0x363c49)
                };
                // `.dots button:hover i` outranks `.dots i.on`, so the current dot greys on hover too.
                let color = interact::hover_color(&key, "bg", state, hex(0x7c8598), 300);
                self.control(
                    s,
                    div()
                        .id(gpui::SharedString::from(key.clone()))
                        .relative()
                        .py(s.px(9.0))
                        .px(s.px(5.0))
                        .cursor_pointer()
                        .child(
                            div()
                                .w(s.px(dots_width[index]))
                                .h(s.px(6.0))
                                .rounded(s.px(3.0))
                                .bg(color),
                        ),
                    key,
                    interact::Ring::new(0.0, 0.0),
                    interact::Keys::EnterSpace,
                    cx,
                    move |this, _, cx| this.go(panel, cx),
                )
            }))
            .into_any_element()
    }

    fn render_toast(&self, s: S, now: Instant, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toast = self.toast.as_ref()?;
        if let Some(failure) = &toast.failure {
            return Some(self.render_setup_failure_card(s, now, toast, failure, cx));
        }
        let divider = self.divider_x();
        let center = if divider >= STAGE_WIDTH {
            STAGE_WIDTH / 2.0
        } else {
            divider + (STAGE_WIDTH - divider) / 2.0
        };
        let t = progress(
            toast.shown_at,
            now,
            Duration::from_millis(250),
            Ease::EaseOut,
        );
        Some(
            abs(
                s,
                center - 700.0,
                22.0 - 8.0 * (1.0 - t),
                Some(1400.0),
                None,
            )
            .flex()
            .justify_center()
            .opacity(t)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(s.px(9.0))
                    .py(s.px(10.0))
                    .px(s.px(16.0))
                    .rounded(s.px(10.0))
                    .bg(rgba(14, 18, 30, 0.96))
                    .border_1()
                    .border_color(rgba(100, 140, 255, 0.35))
                    .shadow(vec![shadow(black(0.45), 0.0, 12.0, 30.0, 0.0, s)])
                    .max_w(s.px(820.0))
                    .when(toast.warning, |this| {
                        this.border_color(rgba(255, 196, 107, 0.45))
                    })
                    .child(if toast.warning {
                        icon(s, "x", 15.0, 1.6, hex(0xffc46b))
                    } else {
                        icon(s, "checkCircle", 15.0, 1.6, hex(0x3be3a2))
                    })
                    .child(
                        sans(s, 13.5, 400.0, hex(0xeef1f7))
                            .min_w_0()
                            .child(toast.message.clone()),
                    ),
            )
            .into_any_element(),
        )
    }

    fn render_scene(
        &mut self,
        s: S,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let children: Vec<AnyElement> = if self.intro_video_active() {
            self.render_intro_video(s, now, cx)
        } else {
            match self.panel {
                AGENTS_PANEL => self.render_agents(s, now, window, cx),
                IMPORT_PANEL => self.render_import_chats(s, now, cx),
                PERMISSIONS_PANEL => self.render_permissions_step(s, now, cx),
                PREFERENCES_PANEL => self.render_get_started(s, now, cx),
                _ => self.render_first_chat(s, now, cx),
            }
        };
        // `gxob-sceneIn`: 0.4s, fading in from 6px lower.
        let t = progress(
            self.scene_started,
            now,
            Duration::from_millis(400),
            Ease::Bezier(0.2, 0.7, 0.2, 1.0),
        );
        div()
            .absolute()
            .left_0()
            .top(s.px(6.0 * (1.0 - t)))
            .w(s.px(STAGE_WIDTH))
            .h(s.px(STAGE_HEIGHT))
            .opacity(t)
            .children(children)
            .into_any_element()
    }
}

fn relative(value: f32) -> gpui::DefiniteLength {
    gpui::relative(value)
}

fn pixels_to_image(pixels: backdrop::BackdropPixels) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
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
        if !still_frames() {
            window.request_animation_frame();
        }
        interact::begin_frame();
        self.begin_focus_frame(window);
        let viewport = window.viewport_size();
        let scale =
            (viewport.width.as_f32() / STAGE_WIDTH).min(viewport.height.as_f32() / STAGE_HEIGHT);
        let s = S(scale);
        let stage_left = (viewport.width.as_f32() - STAGE_WIDTH * scale) / 2.0;
        let stage_top = (viewport.height.as_f32() - STAGE_HEIGHT * scale) / 2.0;
        // The intro video page spans the whole stage; the veil slides in when Welcome replaces it.
        let divider_target = if self.intro_video_active() {
            STAGE_WIDTH
        } else {
            self.divider_x()
        };
        let divider = self
            .transitions
            .value("veil-clip", divider_target, STAGE_MOVE, now);
        let backdrop = self.render_backdrop(s, now, divider);
        self.focus.set_group(interact::TabGroup::Back);
        let chrome = if self.intro_video_active() {
            self.render_intro_video_chrome(s, now)
        } else {
            self.render_chrome(s, now, cx)
        };
        self.focus.set_group(interact::TabGroup::Panel);
        let scene = self.render_scene(s, now, window, cx);
        self.focus.set_group(interact::TabGroup::Dots);
        let dots = (!self.intro_video_active()).then(|| self.render_dots(s, now, cx));
        let toast = self.render_toast(s, now, cx);
        let overlays = self.render_overlays(s);
        self.end_focus_frame(window, cx);
        div()
            .id("onboarding-root")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|this, _: &FocusNext, window, cx| this.move_focus(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusPrevious, window, cx| {
                    this.move_focus(true, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &Activate, window, cx| {
                if this.activate_focused(false, window, cx) {
                    return;
                }
                // Enter on the intro video page continues, as on a page whose only action is Continue.
                if this.intro_video_active() {
                    this.leave_intro_video(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &ActivateSpace, window, cx| {
                if !this.activate_focused(true, window, cx) {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_any_mouse_down(cx.listener(|this, _, _, _| this.focus.pointer_used()))
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(hex(0x040507))
            .font_family(fonts::dm_sans())
            .text_color(hex(0xeef1f7))
            .child(
                div()
                    .absolute()
                    .left(px(stage_left))
                    .top(px(stage_top))
                    .w(s.px(STAGE_WIDTH))
                    .h(s.px(STAGE_HEIGHT))
                    .overflow_hidden()
                    .child(backdrop)
                    .children(chrome)
                    .child(scene)
                    .children(dots)
                    .child(overlays)
                    .children(toast),
            )
    }
}

/// Entry points the preview binary uses to open a state partway through an interaction.
#[allow(dead_code)]
impl GpuiOnboardingWindow {
    pub(crate) fn preview_open_install_guide(&mut self, cx: &mut Context<Self>) {
        self.agents_panel.guide_open = true;
        self.agents_panel.guide_opened_at = Instant::now();
        cx.notify();
    }

    pub(crate) fn preview_right_tab(&mut self, tab: usize, cx: &mut Context<Self>) {
        self.agents_panel.right_tab = match tab {
            1 => agents::RightTab::Integration,
            _ => agents::RightTab::Scan,
        };
        self.agents_panel.right_tab_since = Instant::now();
        cx.notify();
    }

    pub(crate) fn preview_queue_devices(&mut self, cx: &mut Context<Self>) {
        self.flow.phone_queued = true;
        self.flow.computer_queued = true;
        cx.notify();
    }

    pub(crate) fn preview_settings_patch(
        &mut self,
        patch: Map<String, Value>,
        cx: &mut Context<Self>,
    ) {
        self.update_settings(patch, cx);
        self.get_started.reset(&self.settings, self.system_light);
    }
}

impl super::native_modal_kit::ModalCornerClose for GpuiOnboardingWindow {
    fn close_from_corner(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // Escape never closes onboarding (on the intro video page it only skips the video); the
        // corner button is the window's close.
        self.close_from_chrome(cx);
    }
}
