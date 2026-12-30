use super::super::feedback_modal::{TakesImages as _, github_username};
use super::super::native_modal_kit::*;
use super::state::*;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, ExternalPaths, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::rc::Rc;

const MESSAGE_HEIGHT: f32 = 118.0;
const WARNING: u32 = 0xD2A024;
const GOOD: u32 = 0x3FA66B;

impl DowngradeModalWindow {
    fn report(&self, sending: bool, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.config.palette;
        let paste: ModalPasteHandler = Rc::new(Self::paste_handler(cx.entity().downgrade()));
        let message = v_flex()
            .w_full()
            .gap(px(8.0))
            .child(modal_section_title(
                &p,
                self.tr("What went wrong in {version}?", &self.config.current),
            ))
            // The field fills the box: with a smallest height instead it stays two lines high in it.
            .child(
                v_flex()
                    .w_full()
                    .h(px(MESSAGE_HEIGHT))
                    .child(modal_text_area_with_paste(
                        &p,
                        &self.message_input,
                        None,
                        sending,
                        Some(paste),
                        window,
                        cx,
                    )),
            )
            .children(self.render_images(cx))
            .child(modal_hint(&p, "You can paste screenshots here, up to 5."))
            .children(
                self.attached
                    .error
                    .clone()
                    .map(|error| modal_error(&p, error)),
            )
            .into_any_element();
        let wrong = github_username(&self.github).is_err();
        let github = v_flex()
            .w_full()
            .gap(px(8.0))
            .child(modal_section_title(&p, "GitHub username (optional)"))
            .child(modal_text_input(
                &p,
                &self.github_input,
                sending,
                window,
                cx,
            ))
            .when(wrong, |this| {
                this.child(modal_error(
                    &p,
                    "That isn't a GitHub username: letters, digits and single hyphens, up to 39 characters.",
                ))
            })
            .into_any_element();
        let agent = modal_panel(&p)
            .child(
                modal_panel_row(
                    &p,
                    "Collect details with AI to help the developer",
                    Some("An agent looks for the cause and shows you what it found before it adds it to your report."),
                    modal_switch(&p, self.with_agent, sending),
                    false,
                )
                .id("downgrade-with-agent")
                .role(gpui::Role::Switch)
                .aria_toggled(a11y_toggled(self.with_agent))
                .aria_label(ghostex_i18n::tr("Collect details with AI to help the developer").to_string())
                .switch_row_press(
                    switch_row_wash(p.foreground),
                    sending,
                    bind_press(cx, |this: &mut Self, _, cx| {
                        this.with_agent = !this.with_agent;
                        cx.notify();
                    }),
                ),
            )
            .into_any_element();
        let mut content = vec![
            modal_header(
                &p,
                "Report the bug and downgrade",
                Some(
                    "Tell us what is broken, so we can repair it for everyone. Then you pick the version.",
                ),
            ),
            message,
            github,
            agent,
        ];
        content.push(self.what_is_sent(cx));
        content
    }

    /// "What's sent", folded out: the report as it becomes public. That it does is never folded away.
    fn what_is_sent(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.config.palette;
        let label = if self.shows_sent {
            "Hide what's sent"
        } else {
            "What's sent"
        };
        let toggle = div()
            .id("downgrade-what-is-sent")
            .role(gpui::Role::Button)
            .aria_label(ghostex_i18n::tr(label).to_string())
            .aria_expanded(self.shows_sent)
            .flex_shrink_0()
            .text_size(px(12.0))
            .line_height(px(17.4))
            .text_color(hsla(p.muted))
            .underline()
            .cursor_pointer()
            .hover(move |this| this.text_color(hsla(p.foreground)))
            .on_press(cx, |this: &mut Self, _, cx| {
                this.shows_sent = !this.shows_sent;
                this.fit.refit();
                cx.notify();
            })
            .child(tr_text(label));
        let words = (self.config.cleaned)(&self.message);
        let words = match words.is_empty() {
            true => ghostex_i18n::tr("What you write").to_string(),
            false => words,
        };
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(h_flex().child(toggle))
            .when(self.shows_sent, |this| {
                let sent = modal_panel(&p)
                    .px(px(12.0))
                    .py(px(10.0))
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(17.4))
                    .child(
                        div()
                            .id("downgrade-sent-words")
                            .max_h(px(104.0))
                            .overflow_y_scroll()
                            .child(words),
                    )
                    .children(
                        self.config
                            .added
                            .iter()
                            .map(|line| div().text_color(hsla(p.muted)).child(line.clone())),
                    );
                this.child(sent).child(modal_hint(
                    &p,
                    "Folders, chats and your computer's name are left out.",
                ))
            })
            .child(modal_hint(
                &p,
                "What you write and your screenshots become a public issue on GitHub.",
            ))
            .into_any_element()
    }

    fn versions(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.config.palette;
        let rows = match &self.versions {
            Versions::Loading => {
                return h_flex()
                    .w_full()
                    .h(px(120.0))
                    .justify_center()
                    .child(modal_spinner(p.muted))
                    .into_any_element();
            }
            Versions::Failed(why) => return modal_error(&p, why.clone()),
            Versions::Here(rows) => rows,
        };
        let accent = p.primary;
        modal_panel(&p)
            .id("downgrade-versions")
            .role(gpui::Role::RadioGroup)
            .children(rows.iter().enumerate().map(|(index, row)| {
                let picked = self.picked.as_deref() == Some(row.version.as_str());
                let version = row.version.clone();
                let dot = div()
                    .flex_shrink_0()
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(hsla(if picked { accent } else { p.muted }))
                    .when(picked, |this| {
                        this.child(div().size(px(8.0)).rounded_full().bg(hsla(accent)))
                    });
                h_flex()
                    .id(("downgrade-version", index))
                    .role(gpui::Role::RadioButton)
                    .aria_label(format!("{}, {}", row.version, row.note))
                    .aria_toggled(a11y_toggled(picked))
                    .w_full()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .when(index > 0, |this| {
                        this.border_t_1().border_color(hsla(p.hairline))
                    })
                    .when(picked, |this| this.bg(hsla(p.card_picked_fill())))
                    .when(!row.usable, |this| this.opacity(0.55))
                    .when(row.usable, |this| {
                        this.cursor_pointer()
                            .hover(move |this| this.bg(hsla(switch_row_wash(p.foreground))))
                            .on_press(cx, move |this: &mut Self, _, cx| {
                                this.pick(version.clone(), cx)
                            })
                    })
                    .child(dot)
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.version.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_right()
                            .text_size(px(12.0))
                            .text_color(hsla(p.muted))
                            .child(row.note.clone()),
                    )
            }))
            .into_any_element()
    }

    fn note(&self, note: ReportNote) -> AnyElement {
        let (icon, color, text) = match note {
            ReportNote::Sent => (
                "modals/settings/check.svg",
                gpui::rgb(GOOD),
                "Report sent. Thank you!",
            ),
            ReportNote::AgentAdds => (
                "modals/settings/check.svg",
                gpui::rgb(GOOD),
                "Report sent. An agent looks for the cause, and asks you in its chat before it adds what it finds.",
            ),
            ReportNote::Kept => (
                "modals/settings/alert-triangle.svg",
                gpui::rgb(WARNING),
                "Your report is kept, and goes out later by itself.",
            ),
        };
        self.line(icon, color, tr_text(text))
    }

    /// Going to sleep stops an answer that is being written, so the number is there before the click.
    fn working_chats(&self) -> Option<AnyElement> {
        (self.working > 0).then(|| {
            let count = self.working.to_string();
            self.line(
                "modals/settings/alert-triangle.svg",
                gpui::rgb(WARNING),
                ghostex_i18n::tr_args(
                    "Native chats working now: {count}. They stop, and go on when you write in them.",
                    &[("count", &count)],
                ),
            )
        })
    }

    fn line(
        &self,
        icon: &'static str,
        color: gpui::Rgba,
        text: impl Into<SharedString>,
    ) -> AnyElement {
        let p = self.config.palette;
        h_flex()
            .w_full()
            .items_start()
            .gap(px(8.0))
            .text_size(px(13.0))
            .line_height(px(19.0))
            .child(div().pt(px(2.0)).child(modal_icon(icon, 15.0, color)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(hsla(p.foreground))
                    .child(text.into()),
            )
            .into_any_element()
    }

    /// Going on is right, but whoever looks into the copy later has to know.
    fn damaged_copy(&self) -> Option<AnyElement> {
        self.damaged_copy.then(|| {
            self.line(
                "modals/settings/alert-triangle.svg",
                gpui::rgb(WARNING),
                tr_text("Part of your data was already damaged. It is copied as it is."),
            )
        })
    }

    fn version(&self, note: Option<ReportNote>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.config.palette;
        let picked = self.picked.as_deref().and_then(|picked| self.row(picked));
        let stays = match picked {
            _ if !self.config.chats_go_on => "Your chats and projects stay.",
            Some(row) if row.native_chats_sleep => {
                "Your chats and projects stay. Terminals keep running. Native chats go to sleep until you write in them."
            }
            Some(_) => "Your chats and projects stay. What runs in your chats goes on.",
            None => "Your chats and projects stay.",
        };
        let mut content = vec![modal_header(&p, "Downgrade Ghostex", Some(stays))];
        content.extend(note.map(|note| self.note(note)));
        content.push(self.versions(cx));
        if picked.is_some_and(|row| row.native_chats_sleep) {
            content.extend(self.working_chats());
        }
        if self.account_apart && picked.is_some_and(|row| row.mixes_accounts) {
            content.push(self.line(
                "modals/settings/alert-triangle.svg",
                gpui::rgb(WARNING),
                tr_text("Older versions don't keep accounts apart. Chats there may be shared between your accounts, or move to another one at a limit."),
            ));
        }
        content.push(
            v_flex()
                .w_full()
                .gap(px(4.0))
                .child(modal_hint(
                    &p,
                    "Older versions don't have the fixes that came later, including safety fixes.",
                ))
                .child(modal_hint(
                    &p,
                    "You can also downgrade from Settings > Updates.",
                ))
                .into_any_element(),
        );
        content
    }

    fn going(&self, to: &str, lines: &[ProgressLine]) -> Vec<AnyElement> {
        let p = self.config.palette;
        let lines = lines.iter().map(|line| {
            let mark = match line.state {
                StepState::Done => modal_icon("modals/settings/check.svg", 15.0, gpui::rgb(GOOD))
                    .into_any_element(),
                StepState::Now => modal_spinner(p.muted),
                StepState::Later => div()
                    .size(px(7.0))
                    .rounded_full()
                    .bg(hsla(p.hairline))
                    .into_any_element(),
            };
            h_flex()
                .w_full()
                .items_start()
                .gap(px(10.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .when(line.state == StepState::Later, |this| {
                    this.text_color(hsla(p.muted))
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .size(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(mark),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.0))
                        .child(line.text.clone())
                        .children(line.part.map(|part| {
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(hsla(p.raised))
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(part.clamp(0.0, 1.0)))
                                        .rounded_full()
                                        .bg(hsla(p.primary)),
                                )
                        })),
                )
        });
        let mut content = vec![
            modal_header(
                &p,
                self.tr("Going back to {version}", to),
                Some("Ghostex restarts by itself."),
            ),
            v_flex()
                .w_full()
                .gap(px(10.0))
                .children(lines)
                .into_any_element(),
        ];
        content.extend(self.damaged_copy());
        content
    }

    fn command(&self, to: &str, command: &str, copied: bool) -> Vec<AnyElement> {
        let p = self.config.palette;
        let sleeps = self.row(to).is_some_and(|row| row.native_chats_sleep);
        let mut content = vec![
            modal_header(
                &p,
                self.tr("Going back to {version}", to),
                Some(
                    "Your data is copied. Run this command in a terminal. Ghostex then opens again by itself.",
                ),
            ),
            modal_raised_box(&p)
                .w_full()
                .px(px(10.0))
                .py(px(8.0))
                .font_family(MODAL_MONO_FONT)
                .text_size(px(12.0))
                .line_height(px(18.0))
                .child(command.to_string())
                .into_any_element(),
        ];
        content.extend(self.damaged_copy());
        // Run in terminal puts them to sleep; a copied command can't.
        if copied && sleeps {
            content.push(self.line(
                "modals/settings/alert-triangle.svg",
                gpui::rgb(WARNING),
                tr_text("Put your running Native chats to sleep before you run it. Otherwise they take no messages in the older version until they slept once."),
            ));
        }
        content
    }

    fn content(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.config.palette;
        let current = &self.config.current;
        match &self.step {
            DowngradeStep::Report { sending } => self.report(*sending, window, cx),
            DowngradeStep::NotSent { why, unsure, .. } => vec![modal_header(
                &p,
                match unsure {
                    true => "We don't know whether your report arrived",
                    false => "Your report couldn't be sent",
                },
                Some(why.clone()),
            )],
            DowngradeStep::Version(note) => self.version(*note, cx),
            DowngradeStep::Going { to, lines, .. } => self.going(to, lines),
            DowngradeStep::Command {
                to,
                command,
                copied,
                ..
            } => self.command(to, command, *copied),
            DowngradeStep::Failed { to, why, .. } => vec![modal_header(
                &p,
                self.tr("Couldn't go back to {version}", to),
                Some(format!(
                    "{} {}",
                    tr_text(why.clone()),
                    self.tr("You're still on {version}.", current)
                )),
            )],
            DowngradeStep::Arrived { from } => vec![modal_header(
                &p,
                self.tr("You're on {version} now", current),
                Some(self.tr(
                    "{version} won't come back by itself. You get the next newer version as usual.",
                    from,
                )),
            )],
        }
    }

    fn button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        tone: ModalButtonTone,
        disabled: bool,
        press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        modal_action_button(
            &self.config.palette,
            id,
            label,
            None,
            tone,
            disabled,
            press,
            cx,
        )
    }

    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        use ModalButtonTone::{Neutral, Primary};
        let current = self.config.current.clone();
        let buttons = match &self.step {
            DowngradeStep::Report { sending } => {
                let back = match self.config.from_whats_new {
                    true => self.button(
                        "downgrade-back",
                        "Back",
                        Neutral,
                        *sending,
                        |this, window, cx| {
                            window.remove_window();
                            this.ask(DowngradeCommand::BackToWhatsNew, cx);
                        },
                        cx,
                    ),
                    false => self.button(
                        "downgrade-cancel",
                        "Cancel",
                        Neutral,
                        *sending,
                        |this, window, cx| this.close(window, cx),
                        cx,
                    ),
                };
                let send = modal_action_button(
                    &self.config.palette,
                    "downgrade-send-report",
                    if *sending {
                        "Sending…"
                    } else {
                        "Send report"
                    },
                    sending.then(|| modal_spinner(self.config.palette.primary_button_text())),
                    Primary,
                    !self.can_send(),
                    |this: &mut Self, _, cx| this.send_report(cx),
                    cx,
                );
                vec![back, send]
            }
            DowngradeStep::NotSent { refused, .. } => vec![
                {
                    let refused = *refused;
                    self.button(
                        "downgrade-report-again",
                        if refused { "Change it" } else { "Try again" },
                        Neutral,
                        false,
                        move |this, _, cx| {
                            this.show(DowngradeStep::Report { sending: false }, cx);
                            if !refused {
                                this.send_report(cx);
                            }
                        },
                        cx,
                    )
                },
                self.button(
                    "downgrade-anyway",
                    "Downgrade anyway",
                    Primary,
                    false,
                    |this, _, cx| this.ask(DowngradeCommand::SkipReport, cx),
                    cx,
                ),
            ],
            DowngradeStep::Version(_) => {
                let stay = self.button(
                    "downgrade-stay",
                    self.tr("Stay on {version}", &current),
                    Neutral,
                    false,
                    |this, window, cx| this.close(window, cx),
                    cx,
                );
                let go = match (&self.versions, &self.picked) {
                    (Versions::Failed(_), _) => self.button(
                        "downgrade-versions-again",
                        "Try again",
                        Primary,
                        false,
                        |this, _, cx| {
                            this.versions = Versions::Loading;
                            this.ask(DowngradeCommand::LoadVersions, cx);
                            cx.notify();
                        },
                        cx,
                    ),
                    (_, picked) => self.button(
                        "downgrade-start",
                        match picked {
                            Some(version)
                                if self.row(version).is_some_and(|row| row.opens_page) =>
                            {
                                self.tr("Download {version}", version)
                            }
                            Some(version) => self.tr("Downgrade to {version}", version),
                            None => "Downgrade".into(),
                        },
                        Primary,
                        picked.is_none(),
                        |this, _, cx| this.start(cx),
                        cx,
                    ),
                };
                vec![stay, go]
            }
            DowngradeStep::Going { can_cancel, .. } => vec![self.button(
                "downgrade-stop",
                "Cancel",
                Neutral,
                !can_cancel,
                |this, _, cx| this.ask(DowngradeCommand::Cancel, cx),
                cx,
            )],
            DowngradeStep::Command {
                to,
                command,
                run_in_terminal,
                copied,
                starting,
            } => {
                let command = command.clone();
                let copy = self.button(
                    "downgrade-copy-command",
                    if *copied { "Copied" } else { "Copy command" },
                    if run_in_terminal.is_some() {
                        Neutral
                    } else {
                        Primary
                    },
                    false,
                    move |this, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                        if let DowngradeStep::Command { copied, .. } = &mut this.step {
                            *copied = true;
                        }
                        this.fit.refit();
                        cx.notify();
                    },
                    cx,
                );
                let version = to.clone();
                let run = run_in_terminal.clone().map(|id| {
                    self.button(
                        "downgrade-run-in-terminal",
                        if *starting {
                            "Opening…"
                        } else {
                            "Run in terminal"
                        },
                        Primary,
                        *starting,
                        move |this, _, cx| {
                            if let DowngradeStep::Command { starting, .. } = &mut this.step {
                                *starting = true;
                            }
                            cx.notify();
                            let (id, version) = (id.clone(), version.clone());
                            this.ask(DowngradeCommand::RunInTerminal { id, version }, cx);
                        },
                        cx,
                    )
                });
                std::iter::once(copy).chain(run).collect()
            }
            DowngradeStep::Failed { again, .. } => {
                let close = self.button(
                    "downgrade-close",
                    "Close",
                    Neutral,
                    false,
                    |this, window, cx| this.close(window, cx),
                    cx,
                );
                let retry = again.then(|| {
                    self.button(
                        "downgrade-pick-again",
                        "Try again",
                        Primary,
                        false,
                        |this, _, cx| {
                            // The space and the downloads may have changed meanwhile.
                            this.versions = Versions::Loading;
                            this.show(DowngradeStep::Version(None), cx);
                        },
                        cx,
                    )
                });
                std::iter::once(close).chain(retry).collect()
            }
            DowngradeStep::Arrived { .. } => vec![
                self.button(
                    "downgrade-further",
                    "Go back further",
                    Neutral,
                    false,
                    |this, _, cx| this.show(DowngradeStep::Version(None), cx),
                    cx,
                ),
                self.button(
                    "downgrade-ok",
                    "OK",
                    Primary,
                    false,
                    |this, window, cx| this.close(window, cx),
                    cx,
                ),
            ],
        };
        modal_footer(buttons)
    }
}

impl Render for DowngradeModalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.config.palette;
        let content = self.content(window, cx);
        let footer = self.footer(cx);
        modal_shell(
            &p,
            "ghostex-gpui-downgrade-modal",
            &self.focus_handle,
            &self.fit,
            Self::on_key_down,
            content,
            footer,
            None,
            cx,
        )
        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.drop_paths(paths, cx);
        }))
    }
}
