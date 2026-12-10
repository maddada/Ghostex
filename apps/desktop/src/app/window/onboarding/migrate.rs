//! Bring your setup to Ghostex: tiles for the agents set up earlier and Skip, what moves and what
//! does not, Copy prompt and Run in a chat.
//!
//! CDXC:Onboarding 2026-12-10 DECISION:
//! User, on the reference flow page (step 8, keep): the reference's "Migrate your config" step, in Ghostex's words. Pick one of the agents set up earlier (or Skip); Copy prompt copies a prompt that has that agent find the old terminal setup (Ghostty, iTerm2, tmux, Kitty, WezTerm, Alacritty) and move what fits into Ghostex through `ghostex settings` and `ghostex guide`; Run in a chat starts the agent on the prompt in a chat of its own once setup closes (app/onboarding_modal_lifecycle.rs). Continue stays off until a tile or Skip is picked, as in the reference.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{ModalButtonTone, bind_press, hsla};
use super::model::AgentFace;
use super::{GpuiOnboardingWindow, MigrateRun, OnboardingCommand, Screen, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use std::time::{Duration, Instant};

const COPIED_FOR: Duration = Duration::from_millis(1800);
const SKIP: &str = "skip";

/// The prompt the picked agent runs.
pub(super) const MIGRATE_PROMPT: &str = "Help me move my old terminal setup into Ghostex. \
First run `ghostex guide` and `ghostex settings --help` to see what Ghostex can change. \
Then look for the config of Ghostty, iTerm2, tmux, Kitty, WezTerm and Alacritty on this computer \
(for example ~/.config/ghostty/config, ~/Library/Preferences/com.googlecode.iterm2.plist, \
~/.tmux.conf, ~/.config/kitty/kitty.conf, ~/.wezterm.lua, ~/.config/alacritty/). \
Move what has a match in Ghostex: key bindings (`ghostex settings hotkeys`), the terminal font and \
size, the cursor, the colour theme and scrollback. Change nothing outside Ghostex. \
When you are done, list what you moved, and what you could not move and why.";

#[derive(Default)]
pub(crate) struct MigrateState {
    /// The agent picked to do it, or `SKIP`.
    picked: Option<String>,
    /// Run in a chat was pressed for the picked agent.
    run: bool,
    pub(crate) copied_at: Option<Instant>,
}

impl MigrateState {
    pub(crate) fn ready(&self) -> bool {
        self.picked.is_some()
    }
}

impl GpuiOnboardingWindow {
    /// The agents set up earlier in setup (the picked ones not skipped).
    fn migrate_agents(&self) -> Vec<String> {
        self.picked
            .iter()
            .filter(|agent_id| !self.setup.skipped.contains(agent_id))
            .cloned()
            .collect()
    }

    pub(super) fn enter_migrate(&mut self) {
        if let Some(picked) = &self.migrate.picked
            && picked != SKIP
            && !self.migrate_agents().contains(picked)
        {
            self.migrate.picked = None;
            self.migrate.run = false;
        }
    }

    pub(super) fn tick_migrate(&mut self, now: Instant) {
        if self
            .migrate
            .copied_at
            .is_some_and(|at| now.saturating_duration_since(at) >= COPIED_FOR)
        {
            self.migrate.copied_at = None;
        }
    }

    /// What Finish sends: the run asked for, if any.
    pub(super) fn migrate_run(&self) -> Option<MigrateRun> {
        let agent_id = self
            .migrate
            .picked
            .as_deref()
            .filter(|picked| *picked != SKIP)?;
        self.migrate.run.then(|| MigrateRun {
            agent_id: agent_id.to_string(),
            prompt: MIGRATE_PROMPT.to_string(),
        })
    }

    fn pick_migrate(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if self.migrate.picked.as_deref() != Some(agent_id.as_str()) {
            self.migrate.run = false;
        }
        self.migrate.picked = Some(agent_id);
        cx.notify();
    }

    fn copy_migrate_prompt(&mut self, cx: &mut Context<Self>) {
        self.migrate.copied_at = Some(Instant::now());
        self.send(OnboardingCommand::CopyText(MIGRATE_PROMPT.to_string()), cx);
        cx.notify();
    }

    fn toggle_migrate_run(&mut self, cx: &mut Context<Self>) {
        self.migrate.run = !self.migrate.run;
        cx.notify();
    }

    /// Preview: `agent` picked, with Run in a chat on.
    #[allow(dead_code)]
    pub(crate) fn preview_migrate(
        &mut self,
        agent: Option<&str>,
        run: bool,
        cx: &mut Context<Self>,
    ) {
        self.migrate.picked = agent.map(str::to_string);
        self.migrate.run = run;
        cx.notify();
    }

    pub(super) fn render_migrate(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let mut tiles: Vec<AnyElement> = self
            .migrate_agents()
            .into_iter()
            .map(|agent_id| {
                let face = self.face(&agent_id);
                let picked = self.migrate.picked.as_deref() == Some(agent_id.as_str());
                let id = agent_id.clone();
                ui::choice_card(
                    &p,
                    format!("onboarding-migrate-{agent_id}"),
                    format!("onboarding-migrate-{agent_id}"),
                    picked,
                    bind_press(cx, move |this: &mut Self, _, cx| {
                        this.pick_migrate(id.clone(), cx)
                    }),
                )
                .aria_label(SharedString::from(face.name.clone()))
                .w(px(150.0))
                .h(px(116.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .child(ui::logo_tile(&face, 44.0, &p))
                .child(tile_label(face_name(&face)))
                .into_any_element()
            })
            .collect();
        let skip_picked = self.migrate.picked.as_deref() == Some(SKIP);
        tiles.push(
            ui::choice_card(
                &p,
                "onboarding-migrate-skip",
                "onboarding-migrate-skip",
                skip_picked,
                bind_press(cx, |this: &mut Self, _, cx| {
                    this.pick_migrate(SKIP.to_string(), cx)
                }),
            )
            .aria_label(SharedString::from("Skip"))
            .w(px(150.0))
            .h(px(116.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .child(
                div()
                    .size(px(44.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.0))
                    .bg(hsla(p.raised))
                    .child(super::super::native_modal_kit::modal_icon(
                        "modals/settings/x.svg",
                        22.0,
                        p.muted,
                    )),
            )
            .child(tile_label("Skip".to_string()))
            .into_any_element(),
        );
        let agent_picked = self
            .migrate
            .picked
            .as_deref()
            .is_some_and(|picked| picked != SKIP);
        let copied = self.migrate.copied_at.is_some();
        let actions = div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .child(ui::big_button(
                &p,
                "onboarding-migrate-copy",
                if copied { "Copied" } else { "Copy prompt" },
                ModalButtonTone::Neutral,
                false,
                !agent_picked,
                bind_press(cx, |this: &mut Self, _, cx| this.copy_migrate_prompt(cx)),
            ))
            .child(ui::big_button(
                &p,
                "onboarding-migrate-run",
                if self.migrate.run {
                    "Runs when setup ends ✓"
                } else {
                    "Run in a chat"
                },
                ModalButtonTone::Neutral,
                false,
                !agent_picked,
                bind_press(cx, |this: &mut Self, _, cx| this.toggle_migrate_run(cx)),
            ));
        let what = div()
            .w_full()
            .max_w(px(620.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .text_center()
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(hsla(p.muted))
            .child(tr_text(
                "Moves: key bindings, the terminal font, cursor, colours and scrollback from Ghostty, iTerm2, tmux, Kitty, WezTerm and Alacritty.",
            ))
            .child(tr_text(
                "Doesn't move: shell aliases, plugins, and anything Ghostex has no setting for. Your agent lists them when it's done.",
            ));
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .child(ui::title("Bring your setup to Ghostex"))
            .child(
                ui::subtitle(
                    &p,
                    "Pick an agent to find your old setup and move it into Ghostex.",
                )
                .mt(px(6.0)),
            )
            .child(
                div()
                    .mt(px(26.0))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(12.0))
                    .children(tiles),
            )
            .child(div().mt(px(20.0)).child(what))
            .when(agent_picked, |this| {
                this.child(div().mt(px(18.0)).child(actions))
            })
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-migrate-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let next = ui::continue_button(
            &p,
            "onboarding-migrate-next",
            "Continue",
            false,
            !self.migrate.ready(),
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::Phone, cx)),
        );
        (body, footer_row(Some(back), vec![next]))
    }
}

fn face_name(face: &AgentFace) -> String {
    face.name.clone()
}

fn tile_label(text: String) -> impl IntoElement {
    div()
        .max_w(px(130.0))
        .truncate()
        .text_size(px(14.0))
        .line_height(px(19.0))
        .font_weight(FontWeight::MEDIUM)
        .child(tr_text(text))
}
