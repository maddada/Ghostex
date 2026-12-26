//! Gx Air's first start: which AI you already use, its sign-in, and what to do first. Picking, installing
//! and signing in are setup's own (pick.rs, setting_up.rs, sign_in.rs); only what is drawn differs.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: "a new user still starts in Gx Max; Gx Air's first start only shows when picked". It opens on What would you like to do first?, for setup has been through the sign-ins by then, and on the AI question when setup finds none of them here.
use super::super::native_modal_kit::words::tr_text;
use super::super::native_modal_kit::{
    MODAL_UI_FONT, ModalButtonTone, bind_press, hsla, modal_icon, modal_panel,
};
use super::model::{AgentFace, OFFERED_AGENTS, offered_agent};
use super::{GpuiOnboardingWindow, OnboardingCommand, Screen, footer_row, ui};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};

/// The longest first message.
const WORDS_LIMIT: usize = 4000;
/// The longest name made of the user's own words.
const NAME_LIMIT: usize = 32;
const GHOST_BLUE: u32 = 0x4c84ea;
const WAITING: u32 = 0xdb942f;
pub(crate) const AIR_START_WIDTH: f32 = 780.0;
pub(crate) const AIR_START_HEIGHT: f32 = 620.0;

/// A ghost, with its project's icon when it has one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AirFace {
    pub(crate) color: u32,
    pub(crate) expression: &'static str,
    pub(crate) icon: Option<&'static str>,
}

/// Draws a face: whether the look is light, what it stands on, its size.
pub(crate) type DrawAirFace = fn(AirFace, bool, Hsla, f32) -> AnyElement;

/// The first project, as the user picked or wrote it.
#[derive(Clone, Debug)]
pub(crate) struct FirstProject {
    pub(crate) name: String,
    /// Its icon and colour; without them it gets those it has by itself.
    pub(crate) face: Option<(&'static str, u32)>,
    /// The first message to its coordinator.
    pub(crate) request: String,
}

struct Idea {
    words: &'static str,
    name: &'static str,
    icon: &'static str,
    color: u32,
    expression: &'static str,
}

const IDEAS: [Idea; 4] = [
    Idea {
        words: "Make a website for my bakery",
        name: "Bakery website",
        icon: "buildingStore",
        color: 0xdb942f,
        expression: "happy",
    },
    Idea {
        words: "Plan a week by the sea",
        name: "Week by the sea",
        icon: "map",
        color: 0xe0559f,
        expression: "eyes",
    },
    Idea {
        words: "Sort a folder full of invoices",
        name: "Invoices",
        icon: "receipt",
        color: 0xe2574c,
        expression: "eyes",
    },
    Idea {
        words: "Tell me when to plant what",
        name: "Garden",
        icon: "leaf",
        color: 0x4fae78,
        expression: "eyes",
    },
];

/// The name and the plan people know an offered agent by.
fn plan(agent_id: &str) -> (&'static str, &'static str) {
    match agent_id {
        "claude" => ("Claude", "With your Claude plan"),
        "codex" => ("ChatGPT", "With your ChatGPT plan"),
        "antigravity" => ("Antigravity", "With your Google account"),
        _ => ("Grok", "With your xAI account"),
    }
}

fn plan_name(agent_id: &str) -> Option<String> {
    offered_agent(agent_id).map(|_| plan(agent_id).0.to_string())
}

/// A project's name from the first words of what the user wrote.
fn name_from(words: &str) -> String {
    let mut name = String::new();
    for word in words.split_whitespace().take(5) {
        let word = word.replace(['/', '\\', ':'], " ");
        let word = word.trim();
        let longer = name.chars().count() + 1 + word.chars().count();
        if !name.is_empty() && longer > NAME_LIMIT {
            break;
        }
        if !name.is_empty() && !word.is_empty() {
            name.push(' ');
        }
        name.push_str(word);
    }
    let name: String = name.chars().take(NAME_LIMIT).collect();
    let name = name.trim_matches(|c: char| c.is_whitespace() || ".,;!?".contains(c));
    match name {
        "" => ghostex_i18n::tr("My first project").to_string(),
        name => name.to_string(),
    }
}

pub(super) struct AirStart {
    draw: DrawAirFace,
    /// The picked agents that are signed in, for the list of the sign-in screen.
    ready: Vec<String>,
    words: Option<(Entity<InputState>, Subscription)>,
    /// The first project is being made.
    making: bool,
    /// The user left the first screen themselves: a scan landing later no longer moves them.
    moved: bool,
}

impl AirStart {
    pub(super) fn new(draw: DrawAirFace) -> Self {
        Self {
            draw,
            ready: Vec::new(),
            words: None,
            making: false,
            moved: false,
        }
    }
}

impl GpuiOnboardingWindow {
    /// Where setup goes once the picked agents are through, or were skipped.
    pub(super) fn after_agents(&self) -> Screen {
        match self.air {
            Some(_) => Screen::First,
            None => Screen::Integrations,
        }
    }

    /// The scan is complete: without any agent here the AI question comes first.
    pub(super) fn air_scanned(&mut self, cx: &mut Context<Self>) {
        let Some(air) = &self.air else {
            return;
        };
        let wrote = air
            .words
            .as_ref()
            .is_some_and(|(input, _)| !input.read(cx).value().is_empty());
        let settled = air.moved || air.making || wrote || self.screen != Screen::First;
        if !settled && !self.agents.iter().any(|agent| agent.installed) {
            self.go(Screen::Pick, cx);
        }
    }

    /// The agent the sign-in screen shows is signed in: "This goes on by itself."
    pub(super) fn air_signed_in(&mut self, cx: &mut Context<Self>) {
        let agent_id = self.sign_in.agent_id.clone();
        let Some(air) = &mut self.air else {
            return;
        };
        if !air.ready.contains(&agent_id) {
            air.ready.push(agent_id);
        }
        if self.screen == Screen::SignIn {
            self.sign_in_next(cx);
        }
    }

    pub(super) fn air_ghost(&self) -> Option<AnyElement> {
        let air = self.air.as_ref()?;
        let expression = match self.screen {
            Screen::Pick => "specs",
            Screen::SettingUp => "eyes",
            _ => "happy",
        };
        let face = AirFace {
            color: GHOST_BLUE,
            expression,
            icon: None,
        };
        let p = &self.palette;
        Some((air.draw)(face, p.light, hsla(p.surface), 56.0))
    }

    /// The project could not be made; the words stay for another try.
    pub(crate) fn first_project_refused(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(air) = &mut self.air {
            air.making = false;
        }
        self.receive_app_toast("error", &error, "", cx);
    }

    fn make_first(&mut self, project: FirstProject, cx: &mut Context<Self>) {
        let Some(air) = &mut self.air else {
            return;
        };
        if std::mem::replace(&mut air.making, true) {
            return;
        }
        self.notice = None;
        self.send(OnboardingCommand::MakeFirstProject(project), cx);
        cx.notify();
    }

    /// The user's own words, sent with Enter or the arrow.
    pub(super) fn send_first_words(&mut self, cx: &mut Context<Self>) {
        let words = self.air.as_ref().and_then(|air| air.words.as_ref());
        let Some((input, _)) = words else {
            return;
        };
        let request = input.read(cx).value().trim().to_string();
        if request.is_empty() {
            return;
        }
        let project = FirstProject {
            name: name_from(&request),
            face: None,
            request,
        };
        self.make_first(project, cx);
    }

    /// Whether the box with the user's own words has the keyboard.
    pub(super) fn first_words_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        let words = self.air.as_ref().and_then(|air| air.words.as_ref());
        words.is_some_and(|(input, _)| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn render_air_pick(&mut self, cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let cards: Vec<AnyElement> = OFFERED_AGENTS
            .iter()
            .map(|agent| {
                let agent_id = agent.agent_id;
                let (name, line) = plan(agent_id);
                let picked = self.is_picked(agent_id);
                let id = format!("onboarding-air-{agent_id}");
                let press = bind_press(cx, move |this: &mut Self, _, cx| {
                    this.toggle_pick(agent_id, cx)
                });
                ui::choice_card(&p, id.clone(), id, picked, press)
                    .role(gpui::Role::CheckBox)
                    .aria_toggled(super::super::native_modal_kit::a11y_toggled(picked))
                    .aria_label(SharedString::from(name))
                    .w_full()
                    .h(px(82.0))
                    .px(px(18.0))
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(ui::logo_tile(&AgentFace::offered(agent), 42.0, &p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(15.5))
                                    .line_height(px(21.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .text_color(hsla(p.muted))
                                    .child(tr_text(line)),
                            ),
                    )
                    .child(ui::check_mark(&p, picked, 20.0))
                    .into_any_element()
            })
            .collect();
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .child(ui::title("Which AI do you already use?"))
            .child(ui::subtitle(&p, "Pick all you have. You can add more later.").mt(px(6.0)))
            .child(
                div()
                    .mt(px(28.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .children(super::pick::grid_rows(cards, 2, 12.0)),
            )
            .child(
                div()
                    .mt(px(22.0))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(ui::link_button(
                        &p,
                        "onboarding-air-other-computer",
                        "I already use Gx on another computer",
                        bind_press(cx, |this: &mut Self, _, cx| {
                            this.send(OnboardingCommand::ConnectComputer, cx)
                        }),
                    )),
            )
            .into_any_element();
        let skip = ui::big_button(
            &p,
            "onboarding-air-skip",
            "Skip for now",
            ModalButtonTone::Neutral,
            false,
            false,
            bind_press(cx, |this: &mut Self, _, cx| this.go(Screen::First, cx)),
        );
        let connect = ui::big_button(
            &p,
            "onboarding-air-connect",
            "Connect them",
            ModalButtonTone::Primary,
            false,
            !OFFERED_AGENTS
                .iter()
                .any(|agent| self.is_picked(agent.agent_id)),
            bind_press(cx, |this: &mut Self, _, cx| this.start_setup(cx)),
        );
        (body, footer_row(None, vec![skip, connect]))
    }

    pub(super) fn render_air_sign_in(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let agent_id = self.sign_in.agent_id.clone();
        let name = plan_name(&agent_id).unwrap_or_else(|| self.face(&agent_id).name);
        let (mark, line, info, _) = self.sign_in_status(&name, cx);
        let code_box = self.sign_in_takes_code_now();
        let code_row = code_box.then(|| self.render_sign_in_code_row(window, cx));
        let state = self.sign_in.clone();
        let waits = state.signing_in && !state.code_sent;
        let (title, under) = if waits && state.takes_code {
            (line, "It goes on by itself after that.".to_string())
        } else if waits {
            (
                ghostex_i18n::tr("Press Allow in your browser").to_string(),
                "This goes on by itself.".to_string(),
            )
        } else {
            (format!("Sign in to {name}"), line)
        };
        let agents: Vec<String> = self
            .sign_in_agents()
            .into_iter()
            .map(str::to_string)
            .collect();
        let count = agents.len();
        let mut rows = modal_panel(&p).gap(px(0.0));
        for (index, id) in agents.iter().enumerate() {
            let face = self.face(id);
            let ready = self.air.as_ref().is_some_and(|air| air.ready.contains(id));
            let (dot, words) = if ready {
                (p.success, "Ready")
            } else if *id != agent_id {
                (p.muted, "Not yet")
            } else if waits || matches!(mark, ui::Mark::Warning) {
                (gpui::rgb(WAITING), "Waits for you")
            } else {
                (p.muted, "Checking…")
            };
            rows = rows.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .px(px(18.0))
                    .py(px(12.0))
                    .when(index + 1 < count, |row| {
                        row.border_b_1().border_color(hsla(p.hairline))
                    })
                    .child(ui::logo_tile(&face, 34.0, &p))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.5))
                            .child(plan_name(id).unwrap_or(face.name)),
                    )
                    .child(div().size(px(7.0)).flex_none().rounded_full().bg(hsla(dot)))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(13.0))
                            .text_color(hsla(p.muted))
                            .child(tr_text(words)),
                    ),
            );
        }
        let help = info.filter(|_| !waits);
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .child(ui::title(title))
            .child(ui::subtitle(&p, under).mt(px(6.0)))
            .child(div().mt(px(28.0)).w_full().child(rows))
            .children(code_row.map(|row| div().mt(px(12.0)).w_full().child(row)))
            .children(help.map(|help| ui::subtitle(&p, help).mt(px(14.0))))
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-air-sign-in-back",
            bind_press(cx, |this: &mut Self, _, cx| this.back(cx)),
        );
        let mut right = Vec::new();
        if self.sign_in_ready() {
            right.push(ui::continue_button(
                &p,
                "onboarding-air-sign-in-next",
                "Continue",
                false,
                false,
                bind_press(cx, |this: &mut Self, _, cx| this.sign_in_next(cx)),
            ));
            return (body, footer_row(Some(back), right));
        }
        let mut button = |id, label, tone, press| {
            right.push(ui::big_button(&p, id, label, tone, false, false, press));
        };
        button(
            "onboarding-air-sign-in-skip",
            "Skip for now",
            ModalButtonTone::Neutral,
            bind_press(cx, |this: &mut Self, _, cx| this.sign_in_next(cx)),
        );
        let page = state.url.filter(|url| waits && url.starts_with("https://"));
        if let Some(url) = page {
            button(
                "onboarding-air-sign-in-page",
                "Open the page again",
                ModalButtonTone::Neutral,
                bind_press(cx, move |this: &mut Self, _, cx| {
                    this.send(OnboardingCommand::OpenExternalUrl(url.clone()), cx)
                }),
            );
        } else if state.read && !state.checking && !state.signing_in {
            button(
                "onboarding-air-sign-in-again",
                "Try again",
                ModalButtonTone::Primary,
                bind_press(cx, |this: &mut Self, _, cx| this.start_sign_in(cx)),
            );
        }
        (body, footer_row(Some(back), right))
    }

    fn first_words(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some((input, _)) = self.air.as_ref().and_then(|air| air.words.as_ref()) {
            return input.clone();
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|value, _| value.len() <= WORDS_LIMIT)
                .placeholder(ghostex_i18n::tr("I want to…"))
        });
        let subscription =
            cx.subscribe(
                &input,
                |this: &mut Self, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { shift: false, .. } => this.send_first_words(cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
        if let Some(air) = &mut self.air {
            air.words = Some((input.clone(), subscription));
        }
        input
    }

    pub(super) fn render_first(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let p = self.palette;
        let input = self.first_words(window, cx);
        let Some(air) = &self.air else {
            return (div().into_any_element(), div().into_any_element());
        };
        let making = air.making;
        let draw = air.draw;
        let cards: Vec<AnyElement> = IDEAS
            .iter()
            .enumerate()
            .map(|(index, idea)| {
                let id = format!("onboarding-air-idea-{index}");
                let words = tr_text(idea.words);
                let press = bind_press(cx, move |this: &mut Self, _, cx| {
                    let project = FirstProject {
                        name: ghostex_i18n::tr(idea.name).to_string(),
                        face: Some((idea.icon, idea.color)),
                        request: ghostex_i18n::tr(idea.words).to_string(),
                    };
                    this.make_first(project, cx);
                });
                let face = AirFace {
                    color: idea.color,
                    expression: idea.expression,
                    icon: Some(idea.icon),
                };
                ui::choice_card(&p, id.clone(), id, false, press)
                    .role(gpui::Role::Button)
                    .aria_label(words.clone())
                    .w_full()
                    .h(px(74.0))
                    .px(px(18.0))
                    .flex()
                    .items_center()
                    .gap(px(18.0))
                    .when(making, |card| card.opacity(0.5))
                    .child(draw(face, p.light, hsla(p.panel), 32.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.5))
                            .line_height(px(20.0))
                            .child(words),
                    )
                    .into_any_element()
            })
            .collect();
        let empty = input.read(cx).value().trim().is_empty();
        let off = empty || making;
        let send = bind_press(cx, |this: &mut Self, _, cx| this.send_first_words(cx));
        let (fill, ink) = match off {
            true => (hsla(p.raised), p.muted),
            false => (hsla(gpui::rgb(GHOST_BLUE)), gpui::rgb(0xffffff)),
        };
        let send = div()
            .id("onboarding-air-send")
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr("Send"))
            .flex_none()
            .size(px(34.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(fill)
            .when(!off, |button| {
                button
                    .cursor_pointer()
                    .hover(|button| button.opacity(0.88))
                    .active(|button| button.opacity(0.76))
                    .on_click(move |_, window, cx| send(window, cx))
            })
            .child(match making {
                true => ui::spinner(p.muted, 16.0),
                false => modal_icon("titlebar/arrow-up.svg", 17.0, ink).into_any_element(),
            });
        let words = div()
            .mt(px(12.0))
            .w_full()
            .h(px(52.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .pl(px(20.0))
            .pr(px(9.0))
            .rounded_full()
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .font_family(MODAL_UI_FONT)
            .child(
                Input::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .disabled(making)
                    .w_full()
                    .p_0()
                    .text_size(px(14.5))
                    .text_color(hsla(p.foreground))
                    .placeholder_color(hsla(p.muted)),
            )
            .child(send);
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .child(ui::title("What would you like to do first?"))
            .child(ui::subtitle(&p, "Pick one, or say it in your own words.").mt(px(6.0)))
            .child(
                div()
                    .mt(px(28.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .children(super::pick::grid_rows(cards, 2, 12.0)),
            )
            .child(words)
            .into_any_element();
        let back = ui::back_button(
            &p,
            "onboarding-air-back",
            bind_press(cx, |this: &mut Self, _, cx| {
                if let Some(air) = &mut this.air {
                    air.moved = true;
                }
                this.back(cx)
            }),
        );
        (body, footer_row(Some(back), Vec::new()))
    }
}
