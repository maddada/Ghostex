// C1 wave-4 deferred split: apps/desktop/src/app/os_integration.rs (~3.6k
// lines) further divided into responsibility-scoped submodules, pure move
// (the only edit from the original app/os_integration.rs body is wrapping
// each group of `impl GhostexGpuiApp` methods in its own impl block;
// multiple impl blocks for the same type across files is the established
// pattern used by every sibling file in apps/desktop/src/app/). This file holds the first-run onboarding marker persistence, the onboarding kickoff flow, and the Windows first-run distribution setup UI.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: updater, first-run onboarding, gxserver bootstrap, OS shells, keep-awake

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use crate::app::helpers::*;
use crate::app::window::*;
use crate::*;

#[cfg(target_os = "windows")]
use gpui::AnyElement;
#[cfg(target_os = "windows")]
use gpui::FontWeight;
#[cfg(target_os = "windows")]
use gpui::MouseButton;
#[cfg(target_os = "windows")]
use gpui::MouseUpEvent;
#[cfg(target_os = "windows")]
use gpui::div;
#[cfg(target_os = "windows")]
use gpui::relative;
#[cfg(target_os = "windows")]
use gpui::rgba;
#[cfg(target_os = "windows")]
use gpui_component::h_flex;
#[cfg(target_os = "windows")]
use gpui_component::v_flex;

impl GhostexGpuiApp {
    /// GPUI port of the macOS sidebar-mount first-run block
    /// (`openTipsAndTricksOnFirstLaunch` + `showOSIntegrationOnboardingOnFirstLaunch`,
    /// native-sidebar.tsx): current shipped macOS consumes the legacy tips and
    /// Highlighted Features markers WITHOUT opening those surfaces (the
    /// Discover→firstLaunchSetup auto chain was superseded 2026-06-18), opens
    /// the onboarding modal once per first-launch-setup revision, and shows
    /// a once-forever OS Integration toast.
    /// CDXC:Onboarding 2026-08-18: writes one first-run marker
    /// off the foreground thread, re-reading the file first so a concurrent
    /// writer of a different field is not clobbered by this pass's snapshot.
    pub(crate) fn persist_gpui_first_run_onboarding_marker(
        &self,
        marker: GpuiFirstRunOnboardingMarker,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.background_executor()
            .spawn(async move {
                let mut state = load_gpui_first_run_onboarding_state();
                match marker {
                    GpuiFirstRunOnboardingMarker::FirstLaunchSetupSeen => {
                        if state.first_launch_setup_seen_revision.as_deref()
                            == Some(GPUI_FIRST_LAUNCH_SETUP_SEEN_REVISION)
                        {
                            return;
                        }
                        state.first_launch_setup_seen_revision =
                            Some(GPUI_FIRST_LAUNCH_SETUP_SEEN_REVISION.to_string());
                    }
                    GpuiFirstRunOnboardingMarker::FirstLaunchSetupNotShown => {
                        if state.first_launch_setup_seen_revision.is_none() {
                            return;
                        }
                        state.first_launch_setup_seen_revision = None;
                    }
                    GpuiFirstRunOnboardingMarker::OsIntegrationOnboardingSeen => {
                        if state.os_integration_onboarding_seen {
                            return;
                        }
                        state.os_integration_onboarding_seen = true;
                    }
                    GpuiFirstRunOnboardingMarker::IntroVideoSeen => {
                        if state.intro_video_seen {
                            return;
                        }
                        state.intro_video_seen = true;
                    }
                }
                persist_gpui_first_run_onboarding_state(&state);
            })
            .detach();
    }

    pub(crate) fn start_gpui_first_run_onboarding(&mut self, cx: &mut gpui::Context<Self>) {
        #[cfg(target_os = "windows")]
        if self.windows_first_run_setup_state != GpuiWindowsFirstRunSetupState::Ready {
            return;
        }
        /*
        CDXC:Onboarding 2026-08-18:
        The first-launch-setup and OS-integration markers are persisted only
        after their surface is really shown (below), so the persisted flags no
        longer dedupe the callers that start onboarding. Latch the pass in
        memory instead, after every early-return guard, so the gxserver
        bootstrap, CEF init, and daemon-respawn entry points can each try to
        start onboarding while only the first one that gets past the guards
        runs it.
        */
        if self.first_run_onboarding_started {
            return;
        }
        self.first_run_onboarding_started = true;
        let active_project_id = self.gpui_app_modal_active_project_id();
        let background = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (show_os_integration_toast, first_launch_setup_sidebar_state) = background
                .spawn(async move {
                    let mut state = load_gpui_first_run_onboarding_state();
                    let mut changed = false;
                    if !state.tips_and_tricks_seen {
                        state.tips_and_tricks_seen = true;
                        changed = true;
                    }
                    if state.highlighted_features_seen_revision.as_deref()
                        != Some(GPUI_HIGHLIGHTED_FEATURES_SEEN_REVISION)
                    {
                        state.highlighted_features_seen_revision =
                            Some(GPUI_HIGHLIGHTED_FEATURES_SEEN_REVISION.to_string());
                        changed = true;
                    }
                    /*
                    CDXC:Onboarding 2026-08-18:
                    The first-launch-setup and OS-integration markers describe
                    surfaces the user is supposed to see, so they are persisted
                    from the foreground block below once the toast is really
                    posted and the modal window really exists. Marking them here
                    burned first-run onboarding whenever the pass reached this
                    point and the UI never appeared (no sidebar-owned window,
                    a failed modal open, or an app exit in between). The two
                    legacy markers above show nothing at all, so they stay
                    consumed on this pass.

                    CDXC:Onboarding 2026-08-19:
                    First run raises exactly ONE modal. The tutorial video used
                    to be its own window opened before (Windows) or instead of
                    (everywhere else) the setup modal; it is the setup modal's
                    first page now. Two markers still gate it, and they mean
                    different things: the revision marker says "this revision's
                    setup was presented", written when the window exists, so a
                    future revision bump shows it again; `complete` says the
                    user successfully finished setup, written only after the
                    first project starts, so an interrupted setup comes back
                    on the next launch.
                    */
                    let show_os_integration_toast = !state.os_integration_onboarding_seen;
                    if changed {
                        persist_gpui_first_run_onboarding_state(&state);
                    }
                    let sidebar_state = gpui_app_modal_sidebar_state_message_for_active_project_id(
                        active_project_id.as_deref(),
                    );
                    /*
                    CDXC:Onboarding 2026-10-28 WHY:
                    Leaving setup without a project (its close control, or skipping on Get
                    started) keeps it unfinished and opens Add Project. A setup left that way
                    comes back only while there is still no project: someone who then added one
                    through Add Project is not walked through the five panels again.
                    */
                    let has_projects = sidebar_state
                        .get("hud")
                        .and_then(|hud| hud.get("projectSettingsProjects"))
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|projects| !projects.is_empty());
                    let needs_first_launch_setup = state.first_launch_setup_seen_revision.as_deref()
                        != Some(GPUI_FIRST_LAUNCH_SETUP_SEEN_REVISION)
                        || (!state.first_launch_setup_complete && !has_projects);
                    /*
                    CDXC:Onboarding 2026-12-06 DECISION:
                    User (approved `trim_onboarding`): the automatic first run no longer opens on
                    the intro video; setup starts on the Agents step, so a new user reaches a
                    chat in three short steps. Supersedes the 2026-11-11 "keep the vid" note
                    below (the toast part of it still holds). The video page itself stays
                    (window/onboarding/intro_video.rs) for the preview and a later link.
                    */
                    let show_intro_video = false;
                    let first_launch_setup_sidebar_state =
                        needs_first_launch_setup.then(|| (sidebar_state, show_intro_video));
                    (show_os_integration_toast, first_launch_setup_sidebar_state)
                })
                .await;
            if !show_os_integration_toast && first_launch_setup_sidebar_state.is_none() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                // CDXC:Onboarding 2026-09-28 WHY: the onboarding is a native window now (window/onboarding/), so first run no longer starts or downloads the CEF runtime to show it; this supersedes the CDXC:CefRuntime 2026-09-19 wait for CEF here.
                /*
                CDXC:Onboarding 2026-11-11 DECISION:
                User, on the first-run page (step 5, the intro video with a toast over it): "remove the toast. keep the vid. use can skip watching the vid if he wants". When setup opens, the OS Integration toast is not shown (it is still marked seen, so it never lands on a later launch either); a computer that already finished setup and never saw it still gets it.
                */
                if show_os_integration_toast && first_launch_setup_sidebar_state.is_none() {
                    this.upsert_gpui_app_toast(
                        GpuiAppToast {
                            copy_text: None,
                            id: "gpui-os-integration-onboarding".to_string(),
                            level: GpuiAppToastLevel::from_raw(Some("info")),
                            title: "Default Apps available".to_string(),
                            description: Some(
                                "Open Settings > Default Apps to set Ghostex as your editor or terminal target."
                                    .to_string(),
                            ),
                            loading: false,
                            persistent: false,
                            duration_ms: GPUI_APP_TOAST_DEFAULT_DURATION_MS,
                            action: None,
                            epoch: 0,
                        },
                        cx,
                    );
                }
                if show_os_integration_toast {
                    this.persist_gpui_first_run_onboarding_marker(
                        GpuiFirstRunOnboardingMarker::OsIntegrationOnboardingSeen,
                        cx,
                    );
                }
                if let Some((base_sidebar_state, show_intro_video)) =
                    first_launch_setup_sidebar_state
                {
                    let can_take_keyboard = crate::app::window_activation::may_take_keyboard(cx);
                    if !can_take_keyboard || this.has_open_app_modal() {
                        if !can_take_keyboard {
                            crate::app::window_activation::log_held("onboarding");
                        }
                        ONBOARDING_HELD_FOR_RETURN.with(|held| {
                            *held.borrow_mut() = Some((base_sidebar_state, show_intro_video));
                        });
                        return;
                    }
                    this.open_first_launch_setup_and_mark_seen(
                        base_sidebar_state,
                        show_intro_video,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn retry_windows_first_run_setup(&mut self, cx: &mut gpui::Context<Self>) {
        windows_terminal_backend::reset();
        self.windows_first_run_setup_state = GpuiWindowsFirstRunSetupState::Checking;
        self.start_gpui_local_gxserver_bootstrap(true, cx);
        cx.notify();
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn save_windows_first_run_distribution(
        &mut self,
        distribution: String,
        cx: &mut gpui::Context<Self>,
    ) {
        let mut settings = shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .clone();
        settings.insert(
            "windowsWslDistribution".to_string(),
            serde_json::Value::String(distribution),
        );
        match shared_settings::write_shared_sidebar_settings_object(settings) {
            Ok(_) => self.retry_windows_first_run_setup(cx),
            Err(_) => {
                self.windows_first_run_setup_state = GpuiWindowsFirstRunSetupState::Failed(
                    "Ghostex could not save the selected Linux environment. Check that its settings folder is writable, then try again."
                        .to_string(),
                );
                cx.notify();
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn handle_windows_first_run_setup_action(
        &mut self,
        action: GpuiWindowsFirstRunSetupAction,
        cx: &mut gpui::Context<Self>,
    ) {
        match action {
            GpuiWindowsFirstRunSetupAction::Retry => self.retry_windows_first_run_setup(cx),
            GpuiWindowsFirstRunSetupAction::NativePowerShell => {
                let mut settings = shared_settings::shared_sidebar_settings_snapshot()
                    .object()
                    .clone();
                settings.insert(
                    "windowsTerminalBackend".into(),
                    serde_json::json!("powershell"),
                );
                match shared_settings::write_shared_sidebar_settings_object(settings) {
                    Ok(_) => {
                        windows_terminal_backend::reload_preference_for_setup();
                        self.retry_windows_first_run_setup(cx);
                    }
                    Err(error) => {
                        self.windows_first_run_setup_state = GpuiWindowsFirstRunSetupState::Failed(
                            format!("Could not save the Windows environment: {error:?}"),
                        );
                        cx.notify();
                    }
                }
            }
            GpuiWindowsFirstRunSetupAction::OpenWslGuide => {
                let _ =
                    gpui_open_external_http_url("https://learn.microsoft.com/windows/wsl/install");
            }
            GpuiWindowsFirstRunSetupAction::ChooseDistribution(distribution) => {
                self.save_windows_first_run_distribution(distribution, cx);
            }
            GpuiWindowsFirstRunSetupAction::ClearDistribution => {
                self.save_windows_first_run_distribution(String::new(), cx);
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn render_windows_first_run_setup_button(
        &self,
        label: impl Into<gpui::SharedString>,
        primary: bool,
        action: GpuiWindowsFirstRunSetupAction,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .h(px(36.0))
            .px(px(16.0))
            .items_center()
            .justify_center()
            .rounded(px(7.0))
            .border_1()
            .border_color(if primary {
                rgba(0xffffff24)
            } else {
                rgba(0xffffff14)
            })
            .bg(if primary {
                rgba(0xffffff33)
            } else {
                rgba(0xffffff1a)
            })
            .hover(|this| {
                this.bg(if primary {
                    rgba(0xffffff42)
                } else {
                    rgba(0xffffff24)
                })
            })
            .cursor_pointer()
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgba(0xffffffff))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _event: &MouseUpEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.handle_windows_first_run_setup_action(action.clone(), cx);
                }),
            )
            .child(label.into())
            .into_any_element()
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn render_windows_first_run_setup(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let state = self.windows_first_run_setup_state.clone();
        let (title, description, detail, progress) = match &state {
            GpuiWindowsFirstRunSetupState::Checking => (
                "Checking Windows",
                "Use native PowerShell or a WSL2 Linux environment for terminals and agents.",
                "Looking for an initialized Linux environment…".to_string(),
                0.12,
            ),
            GpuiWindowsFirstRunSetupState::MissingWsl => (
                "Choose your Windows environment",
                "Install Windows Subsystem for Linux, then return here. Ghostex will never install it or request administrator access without you choosing to do so.",
                "WSL is not available on this PC.".to_string(),
                0.0,
            ),
            GpuiWindowsFirstRunSetupState::MissingDistribution => (
                "Finish setting up Linux",
                "Install a Linux distribution such as Ubuntu and open it once to create your Linux account. Then Ghostex can finish terminal setup.",
                "No initialized WSL2 Linux environment was found.".to_string(),
                0.0,
            ),
            GpuiWindowsFirstRunSetupState::ChooseDistribution(_) => (
                "Choose your Linux environment",
                "Ghostex found more than one initialized WSL2 distribution. Choose where terminals, agents, and sessions should run.",
                "You can change this later in Settings → Terminal.".to_string(),
                0.18,
            ),
            GpuiWindowsFirstRunSetupState::ConfiguredDistributionUnavailable(distribution) => (
                "Your Linux environment is unavailable",
                "The WSL distribution saved in Ghostex was removed, renamed, or has not finished initialization.",
                format!("Saved environment: {distribution}"),
                0.0,
            ),
            GpuiWindowsFirstRunSetupState::SettingUp(phase) => {
                let (detail, progress) = match phase {
                    windows_terminal_backend::WindowsWslSetupPhase::Checking => {
                        ("Checking the terminal engine…", 0.28)
                    }
                    windows_terminal_backend::WindowsWslSetupPhase::Downloading => {
                        ("Downloading the Ghostex terminal engine…", 0.4)
                    }
                    windows_terminal_backend::WindowsWslSetupPhase::Installing => {
                        ("Installing the Ghostex terminal engine in WSL2…", 0.52)
                    }
                    windows_terminal_backend::WindowsWslSetupPhase::Starting => {
                        ("Starting the Ghostex terminal engine…", 0.74)
                    }
                    windows_terminal_backend::WindowsWslSetupPhase::Connecting => {
                        ("Connecting Ghostex to WSL2…", 0.9)
                    }
                    windows_terminal_backend::WindowsWslSetupPhase::Ready => {
                        ("Ghostex terminals are ready.", 1.0)
                    }
                };
                (
                    "Setting up Ghostex terminals",
                    "Preparing the selected terminal environment.",
                    detail.to_string(),
                    progress,
                )
            }
            GpuiWindowsFirstRunSetupState::Failed(message) => (
                "Terminal setup didn’t finish",
                "Ghostex could not finish its WSL2 terminal setup. Nothing was removed or replaced outside Ghostex’s managed files.",
                message.clone(),
                0.0,
            ),
            GpuiWindowsFirstRunSetupState::Ready => unreachable!(),
        };

        let mut content = v_flex()
            .w(px(620.0))
            .p(px(32.0))
            .gap(px(16.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(rgba(0xffffff1f))
            .bg(rgba(0x17191dff))
            .child(
                div()
                    .text_size(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgba(0xfffffff2))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(21.0))
                    .text_color(rgba(0xffffffad))
                    .child(description),
            )
            .child(
                div()
                    .w_full()
                    .h(px(7.0))
                    .rounded(px(4.0))
                    .bg(rgba(0xffffff12))
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress))
                            .rounded(px(4.0))
                            .bg(rgba(0x4f8fe8ff)),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(
                        if matches!(state, GpuiWindowsFirstRunSetupState::Failed(_)) {
                            rgba(0xffa2aaff)
                        } else {
                            rgba(0xffffff85)
                        },
                    )
                    .child(detail),
            );

        if let GpuiWindowsFirstRunSetupState::ChooseDistribution(distributions) = &state {
            content = content.child(v_flex().gap(px(8.0)).children(
                distributions.iter().cloned().map(|distribution| {
                    self.render_windows_first_run_setup_button(
                        distribution.clone(),
                        true,
                        GpuiWindowsFirstRunSetupAction::ChooseDistribution(distribution),
                        cx,
                    )
                }),
            ));
        }

        let actions = match state {
            GpuiWindowsFirstRunSetupState::MissingWsl
            | GpuiWindowsFirstRunSetupState::MissingDistribution => Some(
                h_flex()
                    .gap(px(10.0))
                    .child(self.render_windows_first_run_setup_button(
                        "View WSL setup guide",
                        false,
                        GpuiWindowsFirstRunSetupAction::OpenWslGuide,
                        cx,
                    ))
                    .child(self.render_windows_first_run_setup_button(
                        "Check again",
                        true,
                        GpuiWindowsFirstRunSetupAction::Retry,
                        cx,
                    )),
            ),
            GpuiWindowsFirstRunSetupState::ConfiguredDistributionUnavailable(_) => Some(
                h_flex()
                    .gap(px(10.0))
                    .child(self.render_windows_first_run_setup_button(
                        "Choose automatically",
                        false,
                        GpuiWindowsFirstRunSetupAction::ClearDistribution,
                        cx,
                    ))
                    .child(self.render_windows_first_run_setup_button(
                        "Check again",
                        true,
                        GpuiWindowsFirstRunSetupAction::Retry,
                        cx,
                    )),
            ),
            GpuiWindowsFirstRunSetupState::Failed(_) => {
                Some(h_flex().child(self.render_windows_first_run_setup_button(
                    "Try again",
                    true,
                    GpuiWindowsFirstRunSetupAction::Retry,
                    cx,
                )))
            }
            _ => None,
        };
        if let Some(actions) = actions {
            content = content.child(actions);
        }
        if windows_terminal_backend::current_preference()
            == windows_terminal_backend::WindowsTerminalBackendPreference::Wsl
        {
            content = content.child(self.render_windows_first_run_setup_button(
                "Use PowerShell without WSL",
                true,
                GpuiWindowsFirstRunSetupAction::NativePowerShell,
                cx,
            ));
        }

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x0d0f12ff))
            .child(content)
            .into_any_element()
    }
}

/// Whether Connect a Device waits for the first agent reply, read once from the first-run state.
fn connect_device_after_first_reply() -> &'static std::sync::atomic::AtomicBool {
    static PENDING: std::sync::OnceLock<std::sync::atomic::AtomicBool> = std::sync::OnceLock::new();
    PENDING.get_or_init(|| {
        std::sync::atomic::AtomicBool::new(
            load_gpui_first_run_onboarding_state().connect_device_after_first_reply,
        )
    })
}

/// Whether Settings > Remote's Add a computer waits for the first agent reply (or for Connect a
/// Device to close, when both were queued), read once from the first-run state.
fn add_computer_after_first_reply() -> &'static std::sync::atomic::AtomicBool {
    static PENDING: std::sync::OnceLock<std::sync::atomic::AtomicBool> = std::sync::OnceLock::new();
    PENDING.get_or_init(|| {
        std::sync::atomic::AtomicBool::new(
            load_gpui_first_run_onboarding_state().add_computer_after_first_reply,
        )
    })
}

fn set_connect_device_after_first_reply(pending: bool) {
    connect_device_after_first_reply().store(pending, std::sync::atomic::Ordering::Relaxed);
    let mut state = load_gpui_first_run_onboarding_state();
    if state.connect_device_after_first_reply != pending {
        state.connect_device_after_first_reply = pending;
        persist_gpui_first_run_onboarding_state(&state);
    }
}

fn set_add_computer_after_first_reply(pending: bool) {
    add_computer_after_first_reply().store(pending, std::sync::atomic::Ordering::Relaxed);
    let mut state = load_gpui_first_run_onboarding_state();
    if state.add_computer_after_first_reply != pending {
        state.add_computer_after_first_reply = pending;
        persist_gpui_first_run_onboarding_state(&state);
    }
}

/// An agent's first reply came while another app was frontmost: Connect a Device (or Add a
/// computer) waits for the user to come back to Ghostex.
static CONNECT_DEVICE_HELD: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

impl GhostexGpuiApp {
    /// CDXC:Onboarding 2026-11-11 DECISION:
    /// User, on the first-run page (step 18, windows that open by themselves after setup), picked "Wait until after the first reply": setup's "Pair my phone after setup" no longer opens Connect a Device over the first session the moment setup closes; it opens once an agent first finishes a turn or needs the user (its session goes into attention), and the wait survives a restart until then.
    /// 2026-11-13 (Q3055 on the first-run showcase page): setup's devices page has a second switch,
    /// "Add another computer after setup", which opens Settings > Remote on its Add a computer
    /// dialog. It waits the same way; with both on, Connect a Device opens first and Add a computer
    /// follows when that window closes.
    pub(crate) fn queue_after_setup_devices(
        &mut self,
        after: crate::app::window::onboarding::AfterSetup,
    ) {
        if after.pair_phone {
            set_connect_device_after_first_reply(true);
        }
        if after.add_computer {
            set_add_computer_after_first_reply(true);
        }
    }

    /// Called with the sessions that just went into attention: the first time one does after setup
    /// queued the phone or another computer, Connect a Device (or Add a computer) opens.
    pub(crate) fn open_queued_connect_device_after_reply(
        &mut self,
        sessions_into_attention: usize,
        cx: &mut gpui::Context<Self>,
    ) {
        // While the user is in another app, the sidebar's "Follow this on your phone" card may
        // show when they come back (native_sidebar/phone_card.rs; it checks for a paired phone).
        if sessions_into_attention > 0 && self.is_lead_window() {
            crate::app::native_sidebar::phone_card::note_attention(
                !crate::app::window_activation::may_take_keyboard(cx),
            );
        }
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        let phone = connect_device_after_first_reply().load(relaxed);
        let computer = add_computer_after_first_reply().load(relaxed);
        if sessions_into_attention == 0 || !(phone || computer) || !self.is_lead_window() {
            return;
        }
        // CDXC:FocusRouting 2026-11-28 (issue #792): the reply that opens it usually arrives while
        // the user is in another app; the window waits for them to come back to Ghostex
        // (`release_popups_held_for_return`) instead of opening over that app.
        if !crate::app::window_activation::may_take_keyboard(cx) {
            if !CONNECT_DEVICE_HELD.swap(true, std::sync::atomic::Ordering::Relaxed) {
                crate::app::window_activation::log_held("connect a device after the first reply");
            }
            return;
        }
        CONNECT_DEVICE_HELD.store(false, std::sync::atomic::Ordering::Relaxed);
        if phone {
            set_connect_device_after_first_reply(false);
            self.open_app_modal_from_bridge(
                serde_json::json!({ "modal": "remoteSetup", "type": "open" }),
                cx,
            );
            // Add a computer waits for Connect a Device to close.
            return;
        }
        self.open_queued_add_computer(cx);
    }

    fn open_first_launch_setup_and_mark_seen(
        &mut self,
        base_sidebar_state: serde_json::Value,
        show_intro_video: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_gpui_first_launch_setup_with_sidebar_state(
            base_sidebar_state,
            show_intro_video,
            cx,
        );
        // Only a window that actually exists counts as "this
        // revision's setup was presented".
        if self.native_app_modal_kind() == Some(GpuiAppModalKind::Onboarding)
            || self.app_modal_window.is_some()
        {
            self.persist_gpui_first_run_onboarding_marker(
                GpuiFirstRunOnboardingMarker::FirstLaunchSetupSeen,
                cx,
            );
        }
    }

    pub(crate) fn open_onboarding_held_for_return(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some((base_sidebar_state, show_intro_video)) =
            ONBOARDING_HELD_FOR_RETURN.with(|held| held.borrow_mut().take())
        {
            self.open_first_launch_setup_and_mark_seen(base_sidebar_state, show_intro_video, cx);
        }
    }

    /// Whether this workspace window currently has an app modal open.
    pub(crate) fn has_open_app_modal(&self) -> bool {
        self.native_app_modal.is_some() || self.app_modal_window.is_some()
    }

    /// The user came back to Ghostex: what waited for them while they were in another app opens now
    /// (the notice modal, and at most one held app modal per turn so earlier modals are never
    /// clobbered; remaining held modals drain one by one when the current modal closes).
    pub(crate) fn release_popups_held_for_return(
        &mut self,
        another_window_has_modal: bool,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !crate::app::window_activation::may_take_keyboard(cx) {
            return another_window_has_modal || self.has_open_app_modal();
        }
        self.release_app_notices_held_for_return(cx);
        if another_window_has_modal || self.has_open_app_modal() {
            return true;
        }
        self.open_onboarding_held_for_return(cx);
        if self.has_open_app_modal() {
            return true;
        }
        self.open_security_notice_held_for_return(cx);
        if self.has_open_app_modal() {
            return true;
        }
        self.open_easy_connect_helper_notice_held_for_return(cx);
        if self.has_open_app_modal() {
            return true;
        }
        self.open_app_modals_held_for_return(cx);
        if self.has_open_app_modal() {
            return true;
        }
        self.open_app_modal_windows_held_for_return(cx);
        if self.has_open_app_modal() {
            return true;
        }
        self.open_cef_deferred_modal_held_for_return(cx);
        if self.has_open_app_modal() {
            return true;
        }
        // Held the same way: it only opens from a draw with Ghostex in front.
        self.maybe_open_native_mode_intro(cx);
        if self.has_open_app_modal() {
            return true;
        }
        self.maybe_open_coordinators_v2_intro(cx);
        if self.has_open_app_modal() {
            return true;
        }
        self.maybe_open_ghostex_tour_after_setup(cx);
        if self.has_open_app_modal() {
            return true;
        }
        if CONNECT_DEVICE_HELD.load(std::sync::atomic::Ordering::Relaxed) {
            self.open_queued_connect_device_after_reply(1, cx);
            if self.has_open_app_modal() {
                return true;
            }
        }
        self.open_crash_report_held_for_return(cx);
        self.has_open_app_modal()
    }

    /// Connect a Device just closed: Add a computer, when setup queued it and the phone went first.
    pub(crate) fn open_add_computer_queued_after_connect_device(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if add_computer_after_first_reply().load(std::sync::atomic::Ordering::Relaxed)
            && !connect_device_after_first_reply().load(std::sync::atomic::Ordering::Relaxed)
        {
            self.open_queued_add_computer(cx);
        }
    }

    fn open_queued_add_computer(&mut self, cx: &mut gpui::Context<Self>) {
        set_add_computer_after_first_reply(false);
        // The Connect a computer window, with SSH details one link away in it.
        self.open_app_modal_from_bridge(
            serde_json::json!({ "type": "open", "modal": "remoteSetup", "device": "computer" }),
            cx,
        );
    }

    /// CDXC:Onboarding 2026-11-11 WHY:
    /// The hands-on check of the new setup: "More theme options" (and "Advanced settings later") with no project ended setup in Settings, and closing Settings left an empty app. Setup must never end there: leaving it for Settings with no project queues Add Project, which opens when Settings closes, as "Open Ghostex" opens it at once.
    pub(crate) fn queue_add_project_after_settings(&mut self) {
        ADD_PROJECT_AFTER_SETTINGS.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Settings just closed: Add Project, when setup queued it.
    pub(crate) fn open_add_project_queued_after_settings(&mut self, cx: &mut gpui::Context<Self>) {
        if ADD_PROJECT_AFTER_SETTINGS.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.open_app_modal_from_bridge(GpuiAppModalKind::AddProject.open_message(), cx);
        }
    }

    /// Setup ended on first run with no project and "All options" toggled: open the compact
    /// floating Theme Editor once Add Project completes or closes.
    pub(crate) fn queue_theme_editor_after_add_project(&mut self) {
        THEME_EDITOR_AFTER_ADD_PROJECT.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn clear_theme_editor_queued_after_add_project(&mut self) {
        THEME_EDITOR_AFTER_ADD_PROJECT.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// Add Project just closed: open the floating Theme Editor, when setup queued it.
    pub(crate) fn open_theme_editor_queued_after_add_project(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) {
        if THEME_EDITOR_AFTER_ADD_PROJECT.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.open_gpui_theme_editor_modal(&serde_json::Value::Null, cx);
        }
    }
}

/// Setup ended in Settings with no project: Add Project follows when Settings closes.
static ADD_PROJECT_AFTER_SETTINGS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// First-run setup ended with "All options" queued while Add Project opened first.
static THEME_EDITOR_AFTER_ADD_PROJECT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// First-run onboarding that finished reading disk while another app was frontmost.
    static ONBOARDING_HELD_FOR_RETURN: std::cell::RefCell<Option<(serde_json::Value, bool)>> =
        const { std::cell::RefCell::new(None) };
}
