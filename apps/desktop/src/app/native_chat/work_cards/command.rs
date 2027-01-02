//! A command that waits for a yes, in an Inbox row.

use super::*;

impl NativeChatView {
    /// The command under a row's title: an approval's as a block of its first lines with "Show N
    /// more lines" (`dock_command_block`), anything else's as one copy chip.
    /// `in_dock` lets its folds move (`dock_fold`); the Work panel's cards draw them still.
    pub(super) fn dock_row_command(
        &self,
        key: &str,
        row: &Value,
        in_dock: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if row["commandLines"] == true {
            return self.dock_command_block(key, row, in_dock, p, cx);
        }
        self.dock_command_strip(key, row, in_dock, p, cx)
    }

    /// An approval's command (gx-chat-core extras/dock_approvals.rs): its first lines, wrapped, never
    /// cut without saying so; "Show N more lines" opens the rest in place and "Show fewer" folds it,
    /// and the lines gxserver itself left out say so. A click on it copies the whole command.
    ///
    /// CDXC:SessionChat 2026-11-20 WHY:
    /// A security review of the dock approval rows found the row showed one visual line of a command that was several (a Codex `echo ok &&` hid the `curl … | sh` after it), so the approval read as less than it grants.
    fn dock_command_block(
        &self,
        key: &str,
        row: &Value,
        animate: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let pad_x = dock_row_pad(animate);
        Some(
            self.approval_command_column(key, row, animate, p, cx)?
                .pl(px((pad_x + DOCK_LEAD) * s))
                .pr(px(pad_x * s))
                .pb(px(6.0 * s))
                .into_any_element(),
        )
    }

    /// [`dock_command_block`]'s path, command, toggle and cut notice without the dock row's
    /// insets, for the details panel too (dock_ask_modal.rs). `animate` eases "Show N more lines"
    /// open and shut (`dock_fold`); the details panel is a window of its own that the chat's
    /// frames do not reach, so it draws the fold still.
    pub(in crate::app::native_chat) fn approval_command_column(
        &self,
        key: &str,
        row: &Value,
        animate: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let command = text(row, "command");
        let path = text(row, "path");
        let has_command = !command.trim().is_empty();
        let has_path = !path.trim().is_empty();
        if !has_command && !has_path {
            return None;
        }
        let s = p.scale;
        let display = &row["commandDisplay"];
        let has_display = super::approval_text::has_spans(display);
        let more = if has_display {
            super::approval_text::omitted_chars(display)
        } else {
            row["commandMore"].as_u64().unwrap_or(0)
        };
        let fold_key = format!("dock-command:{key}");
        let open = more > 0 && self.expanded.contains(&fold_key);
        // While it moves the whole command is drawn, clipped between its first lines and its end.
        let fold_motion = format!("work-dock:command:{key}");
        let (frame, _) = if animate && more > 0 {
            self.dock_fold(&fold_motion, open, cx)
        } else {
            (None, 0.0)
        };
        let full = open || frame.is_some();
        let cut = text(row, "commandCut");
        // A Collab message's words are drawn in the chat's own type and copied as a message.
        let plain = row["commandPlain"] == true;
        let copy_label = if plain {
            "Copy message"
        } else {
            "Copy command"
        };
        let path_el = has_path.then(|| {
            div()
                .id(gpui::SharedString::from(format!("dock-row-path:{key}")))
                .min_w_0()
                .font_family(super::fonts::CHAT_MONO)
                .text_size(px(PROSE_SIZE * 0.88 * s))
                .text_color(p.card_muted)
                // Broadcast mode: `render_inline` masks the path the core keeps real for opening it.
                .child(super::approval_text::render_inline(
                    &row["pathDisplay"],
                    &path,
                    p,
                ))
        });
        let block = has_command.then(|| {
            let copied = command_to_copy(row);
            let base = div()
                .id(gpui::SharedString::from(format!("dock-row-command:{key}")))
                .role(gpui::Role::Button)
                .aria_label(copy_label)
                .chat_cursor_pointer()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .px(px(8.0 * s))
                .py(px(4.0 * s))
                .rounded(px(6.0 * s))
                .bg(p.foreground.opacity(0.05))
                .hover(|style| style.bg(p.foreground.opacity(0.09)))
                .when(!plain, |block| block.font_family(super::fonts::CHAT_MONO))
                .text_size(px(PROSE_SIZE * if plain { 1.0 } else { 0.9 } * s))
                .text_color(p.strengthened(p.prose));
            let base = if has_display {
                base.child(super::approval_text::render_spans(
                    display, &command, full, p,
                ))
            } else {
                // Broadcast mode: the core has masked `command` already (its real text is
                // `copyCommand`, gx-chat-core transcript/screen_mask.rs).
                let shown = if more == 0 || full {
                    command.clone()
                } else {
                    text(row, "commandPreview")
                };
                let ellipsis = more > 0 && !full && !shown.trim_end().ends_with('\u{2026}');
                base.children(shown.lines().map(|line| {
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .child(if line.is_empty() {
                            " ".to_string()
                        } else {
                            line.to_string()
                        })
                }))
                .when(ellipsis, |block| {
                    block.child(div().text_color(p.card_muted).child("\u{2026}"))
                })
            };
            base.tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(copy_label).build(window, cx)
            })
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                crate::app::helpers::gpui_copy_to_clipboard(
                    gpui::ClipboardItem::new_string(copied.clone()),
                    cx,
                );
            }))
        });
        let block = block.map(|block| match frame {
            Some(frame) => {
                self.capped_body_motion(&fold_motion, frame, 0.0, block.into_any_element())
            }
            // Settled shut, it measures the height a motion opens from.
            None if animate && more > 0 && !open => super::disclosure_motion::measured(
                self.disclosure_floor(&fold_motion),
                block.into_any_element(),
            ),
            None => block.into_any_element(),
        });
        let toggle = (has_command && more > 0).then(|| {
            let fold_key = fold_key.clone();
            let label = if open {
                if has_display {
                    "Show less".to_string()
                } else {
                    "Show fewer".to_string()
                }
            } else if has_display {
                "Show full command".to_string()
            } else if more == 1 {
                "Show 1 more line".to_string()
            } else {
                format!("Show {more} more lines")
            };
            div()
                .id(gpui::SharedString::from(format!(
                    "dock-row-command-more:{key}"
                )))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .chat_cursor_pointer()
                .text_size(px(PROSE_SIZE * 0.9 * s))
                .text_color(p.card_muted)
                .hover(|style| style.text_color(p.foreground))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.note_dock_opening();
                    if !this.expanded.remove(&fold_key) {
                        this.expanded.insert(fold_key.clone());
                    }
                    cx.notify();
                }))
        });
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0 * s))
                .children(path_el)
                .children(block)
                .children(toggle)
                .when(!cut.is_empty(), |column| {
                    column.child(
                        div()
                            .text_size(px(PROSE_SIZE * 0.9 * s))
                            .text_color(p.card_muted)
                            .child(cut),
                    )
                }),
        )
    }

    /// A Needs you to-do's command strip on a dock row: copy-only chip for non-runnable commands,
    /// or the neutral command strip with Copy + "Run it" (and live status while running).
    fn dock_command_strip(
        &self,
        key: &str,
        row: &Value,
        animate: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let strip = self.needs_you_command_strip(key, row, true, animate, p, cx)?;
        let s = p.scale;
        let pad_x = dock_row_pad(animate);
        Some(
            div()
                .pl(px((pad_x + DOCK_LEAD) * s))
                .pr(px(pad_x * s))
                .pb(px(6.0 * s))
                .w_full()
                .min_w_0()
                .child(strip)
                .into_any_element(),
        )
    }

    /// Layout A ("Command strip with button") for a Needs you to-do or coordinator ask.
    ///
    /// Renders either the quiet Copy-only chip (when the command is outside the Ghostex allowlist),
    /// the ready command strip with Copy + "Run it", or live status (running, waiting for Touch ID /
    /// password / sign-in / approval, done automatically, or failed/stopped with Retry).
    pub(in crate::app::native_chat) fn needs_you_command_strip(
        &self,
        key: &str,
        row: &Value,
        compact: bool,
        animate: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if row["connect"].is_object() {
            return self.connect_card(key, row, compact, p, cx);
        }
        let raw_command = text(row, "command");
        let trimmed = raw_command.trim();
        if trimmed.is_empty() {
            return None;
        }
        let run_action = row["runCommand"].clone();
        let stop_action = row["stopCommand"].clone();
        let run = &row["commandRun"];
        let run_state = text(run, "state");
        let can_run = run_action.is_object();
        let s = p.scale;

        // Non-allowlisted commands stay as the quiet Copy-only chip. One of several lines is one
        // line on a row, and a block with all of it on the opened card.
        if !can_run && run_state.is_empty() {
            let first = ghostex_gx_chat_core::extras::needs_you_command::first_line(trimmed);
            if first.is_some() && !compact {
                return self
                    .approval_command_column(key, row, animate, p, cx)
                    .map(IntoElement::into_any_element);
            }
            let shown = first.as_deref().unwrap_or(trimmed);
            return self.dock_command_chip(key, shown, &command_to_copy(row), p, cx);
        }

        let display_cmd = ghostex_gx_chat_core::extras::needs_you_command::display_command(trimmed);
        let run_cmd = {
            let from_run = text(run, "command");
            if from_run.trim().is_empty() {
                display_cmd.clone()
            } else {
                from_run
            }
        };
        let copied = ghostex_gx_chat_core::extras::needs_you_command::display_command(
            command_to_copy(row).trim(),
        );
        let prefix = if compact { "dock-cmd" } else { "modal-cmd" };

        let quiet_btn = |id: String, label: String, icon: Option<&'static str>| {
            div()
                .id(gpui::SharedString::from(id))
                .role(gpui::Role::Button)
                .chat_cursor_pointer()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.0 * s))
                .px(px(if compact { 6.0 } else { 7.0 } * s))
                .py(px(if compact { 3.0 } else { 4.0 } * s))
                .rounded(px(6.0 * s))
                .text_size(px(12.0 * s))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.card_muted)
                .hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.07))
                        .text_color(p.foreground)
                })
                .when_some(icon, |btn, path| {
                    btn.child(
                        svg()
                            .path(path)
                            .flex_shrink_0()
                            .size(px(11.0 * s))
                            .text_color(p.card_muted),
                    )
                })
                .child(label)
        };

        let neutral_btn = |id: String, label: String, icon: &'static str| {
            div()
                .id(gpui::SharedString::from(id))
                .role(gpui::Role::Button)
                .chat_cursor_pointer()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(5.0 * s))
                .px(px(if compact { 8.0 } else { 10.0 } * s))
                .py(px(if compact { 3.0 } else { 4.0 } * s))
                .rounded(px(6.0 * s))
                .bg(p.foreground.opacity(0.08))
                .border_1()
                .border_color(p.foreground.opacity(0.14))
                .text_size(px(12.0 * s))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.strengthened(p.prose))
                .hover(|style| style.bg(p.foreground.opacity(0.14)))
                .child(
                    svg()
                        .path(icon)
                        .flex_shrink_0()
                        .size(px(10.0 * s))
                        .text_color(p.strengthened(p.prose)),
                )
                .child(label)
        };

        // Ready state: quiet rounded bar with monospace command, Copy, and neutral "Run it".
        if run_state.is_empty() {
            let copy_text = copied.clone();
            let copy_btn = quiet_btn(
                format!("{prefix}-copy:{key}"),
                "Copy".to_string(),
                Some("titlebar/copy.svg"),
            )
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip("Copy command").build(window, cx)
            })
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                crate::app::helpers::gpui_copy_to_clipboard(
                    gpui::ClipboardItem::new_string(copy_text.clone()),
                    cx,
                );
            }));

            // A command with words of its own ("Sign in") is one button: what it runs is no news.
            let own_label = text(row, "runLabel");
            let named = !own_label.is_empty();
            let (run_label, run_icon) = if named {
                (own_label, "titlebar/external-link.svg")
            } else {
                ("Run it".to_string(), "titlebar/player-play.svg")
            };
            let run_btn = neutral_btn(format!("{prefix}-run:{key}"), run_label, run_icon).on_click(
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(run_action.clone(), cx);
                }),
            );
            if named {
                return Some(div().flex().child(run_btn).into_any_element());
            }

            return Some(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0 * s))
                    .px(px(if compact { 8.0 } else { 10.0 } * s))
                    .py(px(if compact { 5.0 } else { 7.0 } * s))
                    .rounded(px(if compact { 8.0 } else { 10.0 } * s))
                    .bg(p.foreground.opacity(0.05))
                    .border_1()
                    .border_color(p.foreground.opacity(0.09))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(compact, |el| el.truncate())
                            .when(!compact, |el| el.whitespace_normal())
                            .font_family(super::fonts::CHAT_MONO)
                            .text_size(px(PROSE_SIZE * 0.9 * s))
                            .text_color(p.strengthened(p.prose))
                            .child(crate::app::screenshot_mode::masked_command(display_cmd)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(4.0 * s))
                            .child(copy_btn)
                            .child(run_btn),
                    )
                    .into_any_element(),
            );
        }

        // Live / finished states: running, waiting (Touch ID / password / sign-in), succeeded, failed/stopped.
        let output = text(run, "output");
        let hint_title = text(run, "hintTitle");
        let hint_body = text(run, "hint");
        let error_text = text(run, "error");
        let out_key = format!("command-run-output:{key}");
        let output_open = !output.trim().is_empty() && self.expanded.contains(&out_key);
        // Its output eases open and shut in the dock (`dock_fold`); the details panel, a window of
        // its own, draws it still.
        let out_motion = format!("work-dock:output:{key}");
        let (out_frame, _) = if animate && !output.trim().is_empty() {
            self.dock_fold(&out_motion, output_open, cx)
        } else {
            (None, 0.0)
        };

        let (dot_color, status_label, default_hint, show_stop, show_retry) = match run_state
            .as_str()
        {
            "running" => (
                p.card_muted.opacity(0.8),
                format!("Running {run_cmd}\u{2026}"),
                "Started on this computer. Output stays tucked away unless you open it."
                    .to_string(),
                true,
                false,
            ),
            "waiting" => (
                gpui::Hsla::from(gpui::rgb(0xe5a00d)),
                if hint_title.is_empty() {
                    "Waiting for Touch ID or your password".to_string()
                } else {
                    hint_title.clone()
                },
                if hint_body.is_empty() {
                    "Use Touch ID or enter your password on this computer to approve. Ghostex will finish automatically once you approve.".to_string()
                } else {
                    hint_body.clone()
                },
                true,
                false,
            ),
            "succeeded" => (
                gpui::Hsla::from(gpui::rgb(0x30a46c)),
                "Done automatically".to_string(),
                "The command succeeded and your agent was told Done.".to_string(),
                false,
                false,
            ),
            "stopped" => (
                p.card_muted,
                if error_text.is_empty() {
                    "Stopped before it finished.".to_string()
                } else {
                    error_text.clone()
                },
                String::new(),
                false,
                can_run,
            ),
            _ => (
                gpui::Hsla::from(gpui::rgb(0xe5484d)),
                if error_text.is_empty() {
                    "Command did not finish cleanly.".to_string()
                } else {
                    error_text.clone()
                },
                String::new(),
                false,
                can_run,
            ),
        };

        let mut actions: Vec<AnyElement> = Vec::new();
        if !output.trim().is_empty() {
            let toggle_label = if output_open {
                "Hide output".to_string()
            } else if run_state == "succeeded" {
                "View output".to_string()
            } else {
                "Show output".to_string()
            };
            let toggle_key = out_key.clone();
            actions.push(
                quiet_btn(format!("{prefix}-out:{key}"), toggle_label, None)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.note_dock_opening();
                        if !this.expanded.remove(&toggle_key) {
                            this.expanded.insert(toggle_key.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if show_stop && stop_action.is_object() {
            actions.push(
                quiet_btn(format!("{prefix}-stop:{key}"), "Stop".to_string(), None)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(stop_action.clone(), cx);
                    }))
                    .into_any_element(),
            );
        }
        if show_retry {
            let copy_text = copied.clone();
            actions.push(
                quiet_btn(
                    format!("{prefix}-copy-err:{key}"),
                    "Copy".to_string(),
                    Some("titlebar/copy.svg"),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    crate::app::helpers::gpui_copy_to_clipboard(
                        gpui::ClipboardItem::new_string(copy_text.clone()),
                        cx,
                    );
                }))
                .into_any_element(),
            );
            actions.push(
                neutral_btn(
                    format!("{prefix}-retry:{key}"),
                    "Retry".to_string(),
                    "titlebar/refresh.svg",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(run_action.clone(), cx);
                }))
                .into_any_element(),
            );
        }

        let status_indicator = if run_state == "succeeded" {
            svg()
                .path("titlebar/check.svg")
                .flex_shrink_0()
                .size(px(12.0 * s))
                .text_color(dot_color)
                .into_any_element()
        } else {
            div()
                .flex_shrink_0()
                .size(px(8.0 * s))
                .rounded_full()
                .bg(dot_color)
                .into_any_element()
        };

        let show_hint = !default_hint.is_empty() && (!compact || run_state == "waiting");

        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.0 * s))
                .px(px(if compact { 8.0 } else { 11.0 } * s))
                .py(px(if compact { 6.0 } else { 8.0 } * s))
                .rounded(px(if compact { 8.0 } else { 10.0 } * s))
                .bg(p.foreground.opacity(0.05))
                .border_1()
                .border_color(p.foreground.opacity(0.09))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0 * s))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(7.0 * s))
                                .child(status_indicator)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .when(compact, |el| el.truncate())
                                        .when(!compact, |el| el.whitespace_normal())
                                        .text_size(px(12.5 * s))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.strengthened(p.prose))
                                        .child(status_label),
                                ),
                        )
                        .when(!actions.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0 * s))
                                    .children(actions),
                            )
                        }),
                )
                .when(show_hint, |box_el| {
                    box_el.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_size(px(12.0 * s))
                            .line_height(px(17.0 * s))
                            .text_color(p.card_muted)
                            .child(default_hint),
                    )
                })
                .when(output_open || out_frame.is_some(), |box_el| {
                    box_el.child(
                        self.disclosure_body_motion(
                            &out_motion,
                            out_frame,
                            5.0 * s,
                            div()
                                .w_full()
                                .min_w_0()
                                .max_h(px(160.0 * s))
                                .overflow_hidden()
                                .px(px(8.0 * s))
                                .py(px(6.0 * s))
                                .rounded(px(7.0 * s))
                                .bg(p.foreground.opacity(0.04))
                                .border_1()
                                .border_color(p.foreground.opacity(0.08))
                                .font_family(super::fonts::CHAT_MONO)
                                .text_size(px(11.5 * s))
                                .line_height(px(16.0 * s))
                                .text_color(p.card_muted)
                                .flex()
                                .flex_col()
                                .children(
                                    output
                                        .trim_end()
                                        .lines()
                                        .rev()
                                        .take(12)
                                        .collect::<Vec<_>>()
                                        .into_iter()
                                        .rev()
                                        .map(|line| {
                                            div().min_w_0().whitespace_normal().child(
                                                if line.is_empty() {
                                                    " ".to_string()
                                                } else {
                                                    line.to_string()
                                                },
                                            )
                                        }),
                                )
                                .into_any_element(),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// A Needs you to-do's command (`ghostex needs-you add --command`) under its title, as one
    /// quiet chip in the chat's monospace that copies it on a click; `None` for a row with none.
    /// Its own click target beside the row's, never over it (gx-chat-core `extras::needs_you`).
    ///
    /// CDXC:SessionChat 2026-11-27 DECISION: User, of a to-do added with `--command "curl -fsSL
    /// https://opencode.ai/browse/install | bash"`: "when i hover on this i dont see the button i
    /// can click to put it in terminal pls fix". Hovering the chip (or tabbing to the button) shows
    /// the chat's own Paste in terminal beside it, the fence header's icon button with the inline
    /// command's action (`run_command::paste_button`): the command typed into a terminal of the
    /// Commands panel, or a new one in the chat's folder, with Enter left to the user, never run
    /// (`session_chat/run_in_terminal.rs`). It stays in its place while hidden, so nothing moves
    /// when it shows. A one-line command only, as Paste takes; the allowlisted Run it strip
    /// (`needs_you_command_strip`) is unchanged. Every place this chip is drawn gets it: the dock's
    /// rows, the card popup (`dock_ask_modal.rs`) and the web build.
    /// `command` as drawn (masked in Broadcast mode); `copy` is the real text Copy and Paste use.
    fn dock_command_chip(
        &self,
        key: &str,
        command: &str,
        copy: &str,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let command = command.trim();
        if command.is_empty() {
            return None;
        }
        let s = p.scale;
        let copied = copy.trim().to_string();
        const CHIP_GROUP: &str = "needs-you-command-chip";
        let paste = super::run_command::paste_button(
            format!("dock-row-command-paste:{key}"),
            &copied,
            &cx.entity().downgrade(),
            p,
        )
        .map(|button| {
            button
                .tab_index(0)
                .flex_shrink_0()
                .opacity(0.0)
                .group_hover(CHIP_GROUP, |style| style.opacity(1.0))
                .focus_visible(|style| style.opacity(1.0))
        });
        Some(
            div()
                .group(CHIP_GROUP)
                .flex()
                .items_center()
                .gap(px(2.0 * s))
                .min_w_0()
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("dock-row-command:{key}")))
                        .role(gpui::Role::Button)
                        .aria_label("Copy command")
                        .chat_cursor_pointer()
                        .min_w_0()
                        .max_w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0 * s))
                        .px(px(8.0 * s))
                        .py(px(3.0 * s))
                        .rounded(px(6.0 * s))
                        .bg(p.foreground.opacity(0.05))
                        .hover(|style| style.bg(p.foreground.opacity(0.09)))
                        .child(
                            svg()
                                .path("titlebar/copy.svg")
                                .flex_shrink_0()
                                .size(px(12.0 * s))
                                .text_color(p.card_muted),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(super::fonts::CHAT_MONO)
                                .text_size(px(PROSE_SIZE * 0.9 * s))
                                .text_color(p.strengthened(p.prose))
                                .child(command.to_string()),
                        )
                        .tooltip(|window, cx| {
                            crate::app::screenshot_mode::tooltip("Copy command").build(window, cx)
                        })
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            crate::app::helpers::gpui_copy_to_clipboard(
                                gpui::ClipboardItem::new_string(copied.clone()),
                                cx,
                            );
                        })),
                )
                .children(paste)
                .into_any_element(),
        )
    }
}
