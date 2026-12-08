//! Panel 3, Workspace: the view toggles, Spaces, the Unified sidebar and Fast Computer & Browser
//! use, and the mock workspace window whose titlebar tabs follow the views (panels/workspace.tsx (deleted 2026-10-01), previews/workspace-window.tsx (deleted 2026-10-01), styles/workspace.css).
use super::GpuiOnboardingWindow;
use super::OnboardingCommand;
use super::agents::{perm_pill, window_tab};
use super::interact;
use super::model::{ComputerUseState, VIEW_KEYS, ViewKey, views_patch};
use super::primitives::*;
use super::stage::*;
use super::welcome::foot_actions;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, linear_color_stop, linear_gradient,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WsTab {
    Agents,
    View(ViewKey),
}

pub(crate) struct WorkspaceState {
    pub(super) agent: &'static str,
    tab: WsTab,
    previewed: Option<WsTab>,
    recent: Vec<ViewKey>,
    /// The view shown in the mock window, and when it mounted (its fade and clocks).
    shown: Option<WsTab>,
    pub(super) shown_since: Instant,
    pub(super) browser_clicked_at: Option<Instant>,
    pub(super) drive_since: Instant,
    drive: bool,
    pub(super) docs_saved: bool,
    /// The Fast Computer & Browser use preview stands in for the mock window, and since when.
    computer_use_shown: bool,
    computer_use_since: Instant,
    /// Its switch was turned on and the install has not reported back yet.
    pub(super) computer_use_requested: bool,
}

impl WorkspaceState {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            agent: "claude",
            tab: WsTab::View(ViewKey::Browser),
            previewed: None,
            recent: vec![ViewKey::Docs, ViewKey::Browser],
            shown: None,
            shown_since: now,
            browser_clicked_at: None,
            drive_since: now,
            drive: false,
            docs_saved: false,
            computer_use_shown: false,
            computer_use_since: now,
            computer_use_requested: false,
        }
    }
}

/// CDXC:Onboarding 2026-11-11 DECISION:
/// User, on the first-run page (step 8, Workspace): "keep this but make spaces enabled by default and add unified sidebar as an optoin and remove kanban and automate mentino 25+ extensions that can be installed from settings later", and (step 7) "move computer use to the workspace page. call it Fast Computer & Browse use" (Browser, as the coordinator read it). Kanban and Automate leave the list (a first run still starts with them off; the view picker and Settings > Extensions turn them on); Spaces (on for a first run, mod.rs), the Unified sidebar and Fast Computer & Browser use take their rows, and one line under them points to the other extensions.
/// CDXC:Onboarding 2026-11-13 DECISION:
/// User, on the first-run showcase page (Q3047, the Workspace page), kept "one flat list" and said:
/// "Remove the Browser and Browser skill switches at the top: the browser is always installed. If
/// the user turns on Fast computer and browser use, install the embedded browser skill too." The
/// page is now five rows (Files, VS Code, Spaces, Unified sidebar, Fast Computer & Browser use) with
/// no Recommended chip (it only turned Browser and Files on); the Browser view stays as a first run
/// leaves it (on), and the browser skill comes with Fast Computer & Browser use
/// (`ws_toggle_computer_use`). This supersedes the browser skill switch of CDXC:Onboarding 2026-10-28.
const ROW_TOPS: [f32; 5] = [412.0, 480.0, 548.0, 616.0, 684.0];
/// Where the Experience choice sits, above the five rows (CDXC:Experience 2026-11-15 on
/// `render_experience_row`).
const EXPERIENCE_TOP: f32 = 290.0;
const VIEW_ROWS: [(ViewKey, &str, &str, &str, f32); 2] = [
    (
        ViewKey::Docs,
        "list",
        "Files",
        "Markdown, mockups, diagrams and annotations.",
        ROW_TOPS[0],
    ),
    (
        ViewKey::Code,
        "code",
        "VS Code",
        "VS Code, built in: source, diffs and review.",
        ROW_TOPS[1],
    ),
];
/// Extensions Settings > Extensions offers beyond these rows: 47 built in and 10 in the Store on
/// 2026-11-11, so "25+" stays true however many a user already has on.
const EXTENSIONS_LINE: &str =
    "25+ more extensions can be turned on or installed later in Settings > Extensions.";
const TAB_ORDER: [ViewKey; 5] = [
    ViewKey::Code,
    ViewKey::Browser,
    ViewKey::Kanban,
    ViewKey::Automate,
    ViewKey::Docs,
];
pub(super) const DEMO_AGENTS: [(&str, &str, &str); 4] = [
    ("claude", "Claude Code", "Building feature..."),
    ("codex", "Codex", "Ready"),
    ("grok", "Grok Build", "Ready"),
    ("other", "Other agents", "20+ agents"),
];
fn tab_meta(tab: WsTab) -> (&'static str, &'static str) {
    match tab {
        WsTab::Agents => ("users", "Agents"),
        WsTab::View(ViewKey::Code) => ("code", "VS Code"),
        WsTab::View(ViewKey::Browser) => ("target", "Browser"),
        WsTab::View(ViewKey::Kanban) => ("kanban", "Beads"),
        WsTab::View(ViewKey::Automate) => ("bolt", "Automate"),
        WsTab::View(ViewKey::Docs) => ("list", "Files"),
    }
}

impl GpuiOnboardingWindow {
    /// The preview binary's way to open the mock window on one view (`None` for Agents).
    pub(super) fn preview_workspace(&mut self, view: Option<ViewKey>) {
        self.ws_show_tab(view.map_or(WsTab::Agents, WsTab::View));
    }

    fn views(&self) -> [bool; 5] {
        VIEW_KEYS.map(|key| self.settings.is_view_on(key))
    }

    fn ws_current(&self) -> WsTab {
        let views = self.views();
        let state = &self.workspace;
        if let Some(previewed) = state.previewed {
            return previewed;
        }
        match state.tab {
            WsTab::Agents => WsTab::Agents,
            WsTab::View(key) if views[key.index()] => state.tab,
            _ => state
                .recent
                .iter()
                .rev()
                .find(|key| views[key.index()])
                .map(|key| WsTab::View(*key))
                .unwrap_or(WsTab::Agents),
        }
    }

    fn ws_show_tab(&mut self, next: WsTab) {
        self.workspace.previewed = None;
        self.workspace.computer_use_shown = false;
        self.workspace.tab = next;
    }

    /// A row's click: the mock window shows that view without turning it on.
    fn ws_preview(&mut self, tab: WsTab) {
        self.workspace.previewed = Some(tab);
        self.workspace.computer_use_shown = false;
    }

    pub(super) fn ws_show_computer_use(&mut self) {
        if !self.workspace.computer_use_shown {
            self.workspace.computer_use_shown = true;
            self.workspace.computer_use_since = Instant::now();
        }
    }

    /// CDXC:Onboarding 2026-11-11 WHY: the switch only ever turns Fast Computer & Browser use on, after a click, and says first what the computer will ask for (the preview beside it and its toast); nothing in setup installs it or raises a permission prompt by itself. Turning it off is Settings > Computer Use, as the preview says.
    fn ws_toggle_computer_use(&mut self, cx: &mut Context<Self>) {
        self.ws_show_computer_use();
        if self.computer_use_state() != ComputerUseState::Off
            || self.workspace.computer_use_requested
        {
            cx.notify();
            return;
        }
        self.workspace.computer_use_requested = true;
        let before = self.computer_use_state();
        self.computer_use_install_requested = true;
        self.computer_use_install_deadline = Some(Instant::now() + Duration::from_secs(150));
        let install_driver = self
            .cli_status
            .as_ref()
            .and_then(|status| status.get("cuaDriverInstalled"))
            .and_then(serde_json::Value::as_bool)
            != Some(true);
        self.send(OnboardingCommand::InstallComputerUse { install_driver }, cx);
        // The embedded Browser's skill comes with it (CDXC:Onboarding 2026-11-13 above `ROW_TOPS`).
        // CDXC:AgentSkills 2026-11-20: since the Ghostex Browser Use skill retired (Q4262) browser use
        // is the same `cua-driver` skill the Computer Use install adds, so the switch only waits
        // for it (as long as Computer Use does) instead of starting a second install.
        if !self.browser_skill_installed() && self.browser_skill_pending.is_none() {
            self.browser_skill_pending = Some(super::BrowserSkillPending {
                target: true,
                deadline: Instant::now() + Duration::from_secs(150),
            });
        }
        self.after_computer_use_changed(before, cx);
        self.show_toast(
            super::model::computer_use_copy(super::model::ComputerUseDesktop::current()).turned_on,
            cx,
        );
    }

    /// The install reported a new state: the switch follows it from here.
    pub(super) fn after_computer_use_changed(
        &mut self,
        before: ComputerUseState,
        cx: &mut Context<Self>,
    ) {
        let state = self.computer_use_state();
        if state != before && state != ComputerUseState::Off {
            self.workspace.computer_use_requested = false;
        }
        cx.notify();
    }

    fn ws_set_view(&mut self, key: ViewKey, on: bool, cx: &mut Context<Self>) {
        self.update_settings(views_patch(&[(key, on)]), cx);
        if on {
            self.workspace.recent.retain(|item| *item != key);
            self.workspace.recent.push(key);
            self.workspace.tab = WsTab::View(key);
            self.workspace.computer_use_shown = false;
            if self.workspace.previewed != Some(WsTab::View(key)) {
                self.workspace.previewed = None;
            }
        }
    }

    pub(super) fn render_workspace(
        &mut self,
        s: S,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let views = self.views();
        let browser_on = views[ViewKey::Browser.index()];
        let drive = browser_on && self.browser_skill_shown_on();
        if drive != self.workspace.drive {
            self.workspace.drive = drive;
            self.workspace.drive_since = now;
        }
        let current = self.ws_current();
        if self.workspace.shown != Some(current) {
            self.workspace.shown = Some(current);
            self.workspace.shown_since = now;
            self.workspace.docs_saved = false;
            self.workspace.browser_clicked_at = None;
        }
        let mut out = Vec::new();
        out.push(eyebrow(s, 60.0, 118.0, None, "Workspace").into_any_element());
        out.push(
            heading(
                s,
                60.0,
                144.0,
                640.0,
                46.0,
                "Choose what lives next",
                Some("to your agents."),
                false,
            )
            .into_any_element(),
        );
        out.push(
            sub(s, 60.0, 250.0, 632.0, 16.0, false)
                .child(ghostex_i18n::tr(
                    "Start lean; anything you hide stays available in Settings.",
                ))
                .into_any_element(),
        );
        out.push(self.render_experience_row(s, cx));
        // What the picked preset shows, in full, under its row.
        out.push(
            sub(s, 60.0, EXPERIENCE_TOP + 64.0, 632.0, 13.0, false)
                .child(self.experience_shown().description())
                .into_any_element(),
        );
        for (key, icon_name, title, detail, top) in VIEW_ROWS {
            let on = views[key.index()];
            let thumb = self.thumb(&format!("ws-{title}"), on, now);
            let row_key = format!("ws-row-{title}");
            let toggle_key = format!("ws-toggle-{title}");
            let row_toggle = self.control(
                s,
                toggle(s, toggle_key.clone(), on, thumb, ToggleSize::Lg, false),
                toggle_key,
                interact::Ring::new(17.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                move |this, _, cx| {
                    cx.stop_propagation();
                    this.ws_set_view(key, !on, cx);
                },
            );
            // `.vrow { transition: border-color 0.25s }` and its `:hover` border.
            let border = interact::hover_color(
                &row_key,
                "border",
                rgba(165, 165, 165, 0.12),
                rgba(195, 195, 195, 0.22),
                250,
            );
            let row = glass(s)
                .absolute()
                .left(s.px(60.0))
                .top(s.px(top))
                .w(s.px(632.0))
                .h(s.px(58.0))
                .flex()
                .items_center()
                .gap(s.px(26.0))
                .pl(s.px(30.0))
                .pr(s.px(20.0))
                .id(SharedString::from(row_key.clone()))
                .border_color(border)
                .cursor_pointer()
                .child(icon(s, icon_name, 22.0, 1.6, hex(0xd6dbe5)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(nm(s, 17.0, 500.0).child(title))
                        .child(ss(s, 12.5).child(detail)),
                )
                .child(row_toggle);
            out.push(
                self.control(
                    s,
                    row,
                    row_key,
                    interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
                    interact::Keys::EnterSpace,
                    cx,
                    move |this, _, cx| {
                        this.ws_preview(WsTab::View(key));
                        cx.notify();
                    },
                )
                .into_any_element(),
            );
        }
        // CDXC:Onboarding 2026-11-06 DECISION:
        // A Discord request from a new user: Spaces is an extension that is off by default, so
        // nobody finds it. The Workspace panel gets a Spaces switch that writes the same key as
        // Settings > Extensions (`sidebarSpacesEnabled`, now Settings > Sidebar: CDXC:Spaces
        // 2026-12-07). It is not a view tab, so the mock window
        // has nothing to preview for it.
        let spaces_on = self.settings.spaces_on;
        out.push(self.ws_setting_row(
            s,
            now,
            "Spaces",
            "layers",
            "Group projects in the sidebar into Spaces.",
            ROW_TOPS[2],
            spaces_on,
            cx,
            move |this, cx| {
                let mut patch = serde_json::Map::new();
                patch.insert(
                    "sidebarSpacesEnabled".to_string(),
                    serde_json::Value::Bool(!spaces_on),
                );
                this.update_settings(patch, cx);
            },
        ));
        // The same key as Settings > Sidebar's Sidebar choice (CDXC:Sidebar 2026-10-30 in the
        // settings catalog's options.rs): on is the Unified sidebar, off the Project sidebar.
        let unified = self.settings.unified_sidebar;
        out.push(self.ws_setting_row(
            s,
            now,
            "Unified sidebar",
            "sidebar",
            "Every session in one list, the ones that need you on top.",
            ROW_TOPS[3],
            unified,
            cx,
            move |this, cx| {
                let mut patch = serde_json::Map::new();
                patch.insert(
                    "sidebarView".to_string(),
                    serde_json::Value::String(
                        if unified { "project" } else { "unified" }.to_string(),
                    ),
                );
                this.update_settings(patch, cx);
            },
        ));
        out.push(self.ws_computer_use_row(s, now, cx));
        out.push(
            abs(s, 60.0, ROW_TOPS[4] + 90.0, Some(632.0), None)
                .flex()
                .items_center()
                .gap(s.px(10.0))
                .child(icon(s, "plus", 15.0, 1.6, hex(0x8e97a8)))
                .child(sans(s, 14.0, 400.0, hex(0xaeb6c4)).child(EXTENSIONS_LINE))
                .into_any_element(),
        );
        out.push(
            foot_actions(s, 4)
                .child(self.control(
                    s,
                    cta(
                        s,
                        "workspace-next",
                        "Next",
                        true,
                        true,
                        false,
                        CtaSize::Foot,
                    ),
                    "workspace-next",
                    interact::Ring::new(10.0, 1.0),
                    interact::Keys::EnterSpace,
                    cx,
                    |this, _, cx| {
                        this.keep_experience(cx);
                        this.go(5, cx)
                    },
                ))
                .into_any_element(),
        );
        if self.workspace.computer_use_shown {
            // Centred where the mock window stands (758 + 875 / 2, less half the panel's 700).
            out.push(self.render_computer_use_panel(
                s,
                845.0,
                self.workspace.computer_use_since,
                now,
                cx,
            ));
        } else {
            out.extend(self.render_workspace_window(s, now, views, drive, current, cx));
        }
        out
    }

    /// The preset the Experience choice shows: what the settings match, else Regular, which a
    /// first run starts on.
    fn experience_shown(&self) -> ghostex_settings_catalog::experience::Preset {
        self.settings
            .experience()
            .unwrap_or(ghostex_settings_catalog::experience::FIRST_RUN_PRESET)
    }

    /// Next keeps the preselected preset: settings that match none get Regular's.
    fn keep_experience(&mut self, cx: &mut Context<Self>) {
        if self.settings.experience().is_none() {
            self.pick_experience(ghostex_settings_catalog::experience::FIRST_RUN_PRESET, cx);
        }
    }

    fn pick_experience(
        &mut self,
        preset: ghostex_settings_catalog::experience::Preset,
        cx: &mut Context<Self>,
    ) {
        let patch: serde_json::Map<String, serde_json::Value> =
            ghostex_settings_catalog::experience::writes_all(preset)
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect();
        self.update_settings(patch, cx);
    }

    /// "How much should Ghostex show?": Chill, Regular or Advanced, with what the picked one shows.
    ///
    /// CDXC:Experience 2026-11-15 DECISION:
    /// Q3286 A: ask new users on first run with Regular preselected; Next keeps it. Of the words under each preset: Regular does show the mode picker, and it hides the terminal button and shows attach instead; Advanced is for people who use terminals more (`Preset::description` in packages/settings-catalog/src/experience.rs). The phone asks once after pairing (apps/mobile/app/src/screens/sessions-screen/ExperienceCard.tsx).
    fn render_experience_row(&mut self, s: S, cx: &mut Context<Self>) -> AnyElement {
        use ghostex_settings_catalog::experience::Preset;
        let shown = self.experience_shown();
        let mut picks = div().flex().items_center().gap(s.px(6.0));
        for preset in Preset::ALL {
            let key = format!("ws-experience-{}", preset.id());
            picks = picks.child(self.control(
                s,
                cta(
                    s,
                    key.clone(),
                    preset.label(),
                    preset == shown,
                    false,
                    false,
                    CtaSize::Small,
                ),
                key,
                interact::Ring::new(10.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                move |this, _, cx| {
                    cx.stop_propagation();
                    this.pick_experience(preset, cx);
                },
            ));
        }
        glass(s)
            .absolute()
            .left(s.px(60.0))
            .top(s.px(EXPERIENCE_TOP))
            .w(s.px(632.0))
            .h(s.px(58.0))
            .flex()
            .items_center()
            .gap(s.px(20.0))
            .pl(s.px(30.0))
            .pr(s.px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        nm(s, 17.0, 500.0).child(ghostex_i18n::tr("How much should Ghostex show?")),
                    )
                    .child(ss(s, 12.5).child(ghostex_i18n::tr(
                        "You can change this any time in Settings.",
                    ))),
            )
            .child(picks)
            .into_any_element()
    }

    /// A Workspace row with a switch for one setting: the whole row toggles it.
    #[allow(clippy::too_many_arguments)]
    fn ws_setting_row(
        &mut self,
        s: S,
        now: Instant,
        title: &'static str,
        icon_name: &'static str,
        detail: &'static str,
        top: f32,
        on: bool,
        cx: &mut Context<Self>,
        flip: impl Fn(&mut Self, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        let row_key = format!("ws-row-{title}");
        let toggle_key = format!("ws-toggle-{title}");
        let thumb = self.thumb(&format!("ws-{title}"), on, now);
        let toggle_flip = flip.clone();
        let row_toggle = self.control(
            s,
            toggle(s, toggle_key.clone(), on, thumb, ToggleSize::Lg, false),
            toggle_key,
            interact::Ring::new(17.0, 1.0),
            interact::Keys::EnterSpace,
            cx,
            move |this, _, cx| {
                cx.stop_propagation();
                toggle_flip(this, cx);
            },
        );
        let border = interact::hover_color(
            &row_key,
            "border",
            rgba(165, 165, 165, 0.12),
            rgba(195, 195, 195, 0.22),
            250,
        );
        let row = glass(s)
            .absolute()
            .left(s.px(60.0))
            .top(s.px(top))
            .w(s.px(632.0))
            .h(s.px(58.0))
            .flex()
            .items_center()
            .gap(s.px(26.0))
            .pl(s.px(30.0))
            .pr(s.px(20.0))
            .id(SharedString::from(row_key.clone()))
            .border_color(border)
            .cursor_pointer()
            .child(icon(s, icon_name, 22.0, 1.6, hex(0xd6dbe5)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(nm(s, 17.0, 500.0).child(title))
                    .child(ss(s, 12.5).child(detail)),
            )
            .child(row_toggle);
        self.control(
            s,
            row,
            row_key,
            interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
            interact::Keys::EnterSpace,
            cx,
            move |this, _, cx| flip(this, cx),
        )
        .into_any_element()
    }

    /// Fast Computer & Browser use (Computer Use, moved here from the Agents panel): the row shows
    /// what it does and asks for in the preview beside it; only its switch installs it.
    fn ws_computer_use_row(&mut self, s: S, now: Instant, cx: &mut Context<Self>) -> AnyElement {
        let state = self.computer_use_state();
        let requested = self.workspace.computer_use_requested;
        let on = state != ComputerUseState::Off || requested;
        let pill = match state {
            ComputerUseState::Installing => Some(
                perm_pill(s, false)
                    .child(spinner(s, 12.0, 1.5, self.opened_at, now))
                    .child(div().ml(s.px(6.0)).child(ghostex_i18n::tr("Installing…"))),
            ),
            ComputerUseState::Permissions => {
                Some(perm_pill(s, false).child(ghostex_i18n::tr("Needs OS permission")))
            }
            ComputerUseState::On => Some(perm_pill(s, true).child(ghostex_i18n::tr("On"))),
            ComputerUseState::Off if requested => {
                Some(perm_pill(s, false).child(ghostex_i18n::tr("Needs OS permission")))
            }
            ComputerUseState::Off => None,
        };
        let thumb = self.thumb("ws-computer-use", on, now);
        let switch = self.control(
            s,
            toggle(
                s,
                "ws-toggle-computer-use",
                on,
                thumb,
                ToggleSize::Lg,
                false,
            ),
            "ws-toggle-computer-use",
            interact::Ring::new(17.0, 1.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| {
                cx.stop_propagation();
                this.ws_toggle_computer_use(cx);
            },
        );
        let row_key = "ws-row-computer-use";
        let border = interact::hover_color(
            row_key,
            "border",
            if on {
                rgba(150, 150, 150, 0.42)
            } else {
                rgba(165, 165, 165, 0.12)
            },
            rgba(195, 195, 195, 0.22),
            250,
        );
        let row = glass(s)
            .absolute()
            .left(s.px(60.0))
            .top(s.px(ROW_TOPS[4]))
            .w(s.px(632.0))
            .h(s.px(58.0))
            .flex()
            .items_center()
            .gap(s.px(26.0))
            .pl(s.px(30.0))
            .pr(s.px(20.0))
            .id(SharedString::from(row_key))
            .border_color(border)
            .cursor_pointer()
            .child(icon(s, "monitor", 22.0, 1.6, hex(0xd6dbe5)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        nm(s, 17.0, 500.0).child(ghostex_i18n::tr("Fast Computer & Browser use")),
                    )
                    .child(ss(s, 12.5).child(if cfg!(target_os = "macos") {
                        "Agents drive other apps and web pages. macOS asks for two permissions."
                    } else {
                        "Agents drive other apps and web pages, off until you turn it on."
                    })),
            )
            .children(pill)
            .child(switch);
        self.control(
            s,
            row,
            row_key,
            interact::Ring::new(super::primitives::ONBOARDING_RADIUS_PANEL, 1.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| {
                this.ws_show_computer_use();
                cx.notify();
            },
        )
        .into_any_element()
    }

    fn render_workspace_window(
        &self,
        s: S,
        now: Instant,
        views: [bool; 5],
        drive: bool,
        current: WsTab,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        out.push(
            glass(s)
                .absolute()
                .left(s.px(758.0))
                .top(s.px(116.0))
                .w(s.px(875.0))
                .h(s.px(720.0))
                .border_color(rgba(127, 127, 127, 0.25))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgba(10, 13, 24, 0.88), 0.0),
                    linear_color_stop(rgba(6, 8, 16, 0.9), 1.0),
                ))
                .into_any_element(),
        );
        let mut tabs = vec![WsTab::Agents];
        tabs.extend(
            TAB_ORDER
                .iter()
                .filter(|key| views[key.index()] || current == WsTab::View(**key))
                .map(|key| WsTab::View(*key)),
        );
        let tab_elements = tabs.into_iter().map(|tab| {
            let preview_only = matches!(tab, WsTab::View(key) if !views[key.index()]);
            let (icon_name, label) = tab_meta(tab);
            let on = current == tab && !preview_only;
            let id = SharedString::from(format!("ws-tab-{label}"));
            let element = if preview_only {
                div()
                    .id(id.clone())
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(s.px(7.0))
                    .h(s.px(32.0))
                    .px(s.px(10.0))
                    .rounded(s.px(ONBOARDING_RADIUS_SMALL))
                    .border_1()
                    .border_dashed()
                    .border_color(rgba(150, 150, 150, 0.6))
                    .bg(rgba(94, 94, 94, 0.08))
                    .font_family(super::fonts::dm_sans())
                    .text_size(s.px(12.5))
                    .text_color(hex(0xc3c3c3))
                    .whitespace_nowrap()
                    .child(icon(s, icon_name, 14.0, 1.6, hex(0xc3c3c3)))
                    .child(label)
                    .child(
                        div()
                            .absolute()
                            .top(s.px(32.0 + 3.0 - 1.0))
                            .left(s.px(-40.0))
                            .right(s.px(-40.0))
                            .flex()
                            .justify_center()
                            .child(
                                sans(s, 11.0, 400.0, hex(0xacacac))
                                    .line_height(s.px(14.0))
                                    .whitespace_nowrap()
                                    .child("↑ adds this tab"),
                            ),
                    )
            } else {
                window_tab(s, id.clone(), icon_name, label, on, 32.0, 12.5).when(
                    tab == WsTab::View(ViewKey::Browser) && drive,
                    |this| {
                        this.child(
                            div()
                                .h(s.px(18.0))
                                .px(s.px(6.0))
                                .flex()
                                .items_center()
                                .rounded(s.px(5.0))
                                .border_1()
                                .border_color(rgba(132, 132, 132, 0.35))
                                .bg(rgba(94, 94, 94, 0.14))
                                .text_size(s.px(10.0))
                                .text_color(hex(0xacacac))
                                .child("skill on"),
                        )
                    },
                )
            };
            self.control(
                s,
                element,
                id,
                interact::Ring::new(
                    super::primitives::ONBOARDING_RADIUS_SMALL,
                    if preview_only { 1.0 } else { 0.0 },
                ),
                interact::Keys::EnterSpace,
                cx,
                move |this, _, cx| {
                    if this.ws_current() != tab {
                        this.ws_show_tab(tab);
                    }
                    cx.notify();
                },
            )
            .into_any_element()
        });
        let tab_elements: Vec<AnyElement> = tab_elements.collect();
        let menu_open = self.menu_open;
        // `button.more:hover` over the host's 120ms button transition.
        let more_bg = interact::hover_color(
            "ws-more",
            "bg",
            white(0.0),
            white(0.07),
            interact::BUTTON_MS,
        );
        let more = self.control(
            s,
            div()
                .id("ws-more")
                .relative()
                .flex()
                .items_center()
                .gap(s.px(3.0))
                .py(s.px(8.0))
                .px(s.px(6.0))
                .rounded(s.px(6.0))
                .bg(more_bg)
                .cursor_pointer()
                .children((0..3).map(|_| div().size(s.px(4.0)).rounded_full().bg(hex(0xb3bac7)))),
            "ws-more",
            interact::Ring::new(6.0, 0.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| {
                let same_press = this
                    .workspace_menu_dismissed
                    .take()
                    .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(400));
                if !this.menu_open && same_press {
                    return;
                }
                this.menu_open = !this.menu_open;
                this.workspace_menu_opened = Instant::now();
                cx.notify();
            },
        );
        // The menu follows the button in the page's DOM, so it is built (and tab-ordered) here.
        let menu = menu_open.then(|| self.render_workspace_menu(s, now, cx));
        out.push(
            abs(s, 758.0, 116.0, Some(875.0), Some(54.0))
                .flex()
                .items_center()
                .gap(s.px(12.0))
                .pl(s.px(24.0))
                .pr(s.px(16.0))
                .child(lights(s, false).mr(s.px(14.0)))
                .child(ghostex_logo(s, 28.0, false))
                .child(
                    sans(s, 14.0, 600.0, hex(0xf1f1f1))
                        .ml(s.px(2.0))
                        .mr(s.px(14.0))
                        .child("my-app"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(s.px(4.0))
                        .children(tab_elements),
                )
                .child(more)
                .into_any_element(),
        );
        out.push(
            abs(s, 760.0, 182.0, Some(200.0), Some(640.0))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .pt(s.px(2.0))
                        .pr(s.px(22.0))
                        .pb(s.px(18.0))
                        .pl(s.px(20.0))
                        .child(
                            sans(s, 16.0, 500.0, hex(0xf1f1f1)).child(ghostex_i18n::tr("Agents")),
                        )
                        .child(self.control(
                            s,
                            icon_button(s, "ws-new-agent", "plus", 16.0),
                            "ws-new-agent",
                            interact::Ring::new(super::primitives::ONBOARDING_RADIUS_SMALL, 0.0),
                            interact::Keys::EnterSpace,
                            cx,
                            |this, _, cx| this.show_toast("New agent session", cx),
                        )),
                )
                .children(DEMO_AGENTS.iter().map(|(id, name, status)| {
                    let on = self.workspace.agent == *id && current == WsTab::Agents;
                    let agent: &'static str = id;
                    let key = format!("ws-agent-{id}");
                    // `.wsa { transition: background 0.2s }`; `.wsa.on`'s gradient is an image.
                    let flat = interact::tween_color(
                        &key,
                        "bg",
                        if !on && interact::hovered(&key) {
                            white(0.03)
                        } else {
                            white(0.0)
                        },
                        200,
                    );
                    let row = div()
                        .id(SharedString::from(key.clone()))
                        .relative()
                        .flex()
                        .items_center()
                        .w_full()
                        .pt(s.px(10.0))
                        .pb(s.px(10.0))
                        .pr(s.px(20.0))
                        .pl(s.px(18.0))
                        .mb(s.px(10.0))
                        .border_l_2()
                        .cursor_pointer()
                        .map(|this| {
                            if on {
                                this.border_color(hex(0x777777)).bg(linear_gradient(
                                    90.0,
                                    linear_color_stop(rgba(94, 94, 94, 0.16), 0.0),
                                    linear_color_stop(rgba(94, 94, 94, 0.0), 1.0),
                                ))
                            } else {
                                this.border_color(white(0.0)).bg(flat)
                            }
                        })
                        .child(abox(s, 40.0, 10.0, 12.0).child(agent_logo(
                            s,
                            &self.catalog,
                            id,
                            22.0,
                        )))
                        .child(
                            div()
                                .child(sans(s, 13.0, 500.0, hex(0xf1f1f1)).child(name.to_string()))
                                .child(
                                    sans(s, 11.5, 400.0, hex(0xaab2c1))
                                        .mt(s.px(3.0))
                                        .flex()
                                        .items_center()
                                        .gap(s.px(6.0))
                                        .whitespace_nowrap()
                                        .child(
                                            div().size(s.px(6.0)).rounded_full().bg(hex(0x3be3a2)),
                                        )
                                        .child(status.to_string()),
                                ),
                        );
                    self.control(
                        s,
                        row,
                        key,
                        interact::Ring::new(0.0, 0.0),
                        interact::Keys::EnterSpace,
                        cx,
                        move |this, _, cx| {
                            this.workspace.agent = agent;
                            this.ws_show_tab(WsTab::Agents);
                            cx.notify();
                        },
                    )
                }))
                .into_any_element(),
        );
        let fade = progress(
            self.workspace.shown_since,
            now,
            Duration::from_millis(300),
            Ease::Ease,
        );
        let body: AnyElement = match current {
            WsTab::Agents => self.ws_session_view(s, now),
            WsTab::View(ViewKey::Browser) => self.ws_browser_view(s, now, drive, cx),
            WsTab::View(ViewKey::Docs) => self.ws_docs_view(s, cx),
            WsTab::View(ViewKey::Code) => self.ws_code_view(s, now),
            WsTab::View(ViewKey::Kanban) => self.ws_kanban_view(s, now),
            WsTab::View(ViewKey::Automate) => self.ws_automate_view(s, cx),
        };
        out.push(
            abs(s, 972.0, 182.0, Some(650.0), Some(640.0))
                .rounded(s.px(ONBOARDING_RADIUS_PANEL))
                .border_1()
                .border_color(white(0.07))
                .bg(rgba(10, 12, 20, 0.82))
                .overflow_hidden()
                .opacity(fade)
                .child(body)
                .into_any_element(),
        );
        out.extend(menu);
        out
    }

    /// The `MoreMenu` popover under the window's `⋯`.
    fn render_workspace_menu(&self, s: S, now: Instant, cx: &mut Context<Self>) -> AnyElement {
        {
            let t = entrance(self.workspace_menu_opened, now, 140);
            abs(
                s,
                1617.0 - 196.0,
                159.0 - 4.0 * (1.0 - t),
                Some(196.0),
                None,
            )
            .id("ws-menu")
            .opacity(t)
            .p(s.px(5.0))
            .rounded(s.px(10.0))
            .bg(hex(0x11141c))
            .border_1()
            .border_color(rgba(161, 161, 161, 0.2))
            .shadow(vec![shadow(black(0.5), 0.0, 16.0, 40.0, 0.0, s)])
            .flex()
            .flex_col()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu_open = false;
                this.workspace_menu_dismissed = Some(Instant::now());
                cx.notify();
            }))
            .children(
                ["New session", "Split right", "Settings"]
                    .into_iter()
                    .map(|item| {
                        let key = format!("ws-menu-{item}");
                        let bg = interact::hover_color(
                            &key,
                            "bg",
                            rgba(124, 124, 124, 0.0),
                            rgba(124, 124, 124, 0.16),
                            interact::BUTTON_MS,
                        );
                        self.control(
                            s,
                            sans(s, 13.0, 400.0, hex(0xe4e4e4))
                                .id(SharedString::from(key.clone()))
                                .relative()
                                .py(s.px(8.0))
                                .px(s.px(10.0))
                                .rounded(s.px(ONBOARDING_RADIUS_SMALL))
                                .bg(bg)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .child(item),
                            key,
                            interact::Ring::new(super::primitives::ONBOARDING_RADIUS_SMALL, 0.0),
                            interact::Keys::EnterSpace,
                            cx,
                            move |this, _, cx| {
                                this.menu_open = false;
                                this.show_toast(item, cx);
                            },
                        )
                    }),
            )
            .into_any_element()
        }
    }
}
