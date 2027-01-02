//! How much agents may do: the three level cards, each with what runs and what asks, and the
//! closed row Fine-tune this level, which holds the switches a level sets.
use super::*;

/// What a line on a level's card says about the actions it names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Point {
    Runs,
    Asks,
    Checked,
    /// Skip permissions with its check of delete commands turned off.
    Unchecked,
}

impl Point {
    fn icon(self) -> &'static str {
        match self {
            Point::Runs => CHECK_ICON,
            Point::Asks => "modals/settings/help-circle.svg",
            Point::Checked => "modals/settings/shield-check.svg",
            Point::Unchecked => icon::ALERT_TRIANGLE,
        }
    }
}

/// What runs and what asks on `level` with the switches of `settings`: a card never says that
/// something asks which runs, or runs which asks.
fn points(level: PermissionLevel, settings: &Map<String, Value>) -> Vec<(Point, &'static str)> {
    let trusts = trust_project_folders_on(settings);
    let leaves_plan = plan_exit_on(settings);
    match level {
        PermissionLevel::AskEverything if trusts => vec![
            (
                Point::Runs,
                "Trusts project and worktree folders without asking",
            ),
            (
                Point::Asks,
                "Asks before edits, file copies, commands and leaving plan mode",
            ),
        ],
        PermissionLevel::AskEverything => vec![(
            Point::Asks,
            "Asks before edits, file copies, commands, trusting a new folder and leaving plan mode",
        )],
        PermissionLevel::AskRisky => vec![
            (
                Point::Runs,
                "Reads, edits, builds and tests in your project",
            ),
            (
                Point::Asks,
                "Asks before risky commands, deletes, files outside your project and leaving plan mode",
            ),
        ],
        PermissionLevel::SkipPermissions => {
            let runs = match (trusts, leaves_plan) {
                (true, true) => {
                    "Edits, copies files, runs commands, trusts folders and leaves plan mode without asking"
                }
                (true, false) => {
                    "Edits, copies files, runs commands and trusts folders without asking"
                }
                (false, true) => {
                    "Edits, copies files, runs commands and leaves plan mode without asking"
                }
                (false, false) => "Edits, copies files and runs commands without asking",
            };
            let mut points = vec![(Point::Runs, runs)];
            points.push(if delete_check_on(settings) {
                (
                    Point::Checked,
                    "In Native chats, the supervisor model checks deletes first",
                )
            } else {
                (
                    Point::Unchecked,
                    "Deletes are not checked first: you turned that off",
                )
            });
            if !trusts {
                points.push((Point::Asks, "Asks before trusting a new folder"));
            }
            if !leaves_plan {
                points.push((Point::Asks, "Asks before leaving plan mode"));
            }
            points.push((Point::Asks, "Pairing, sharing and secrets still ask"));
            points
        }
    }
}

/// What the closed Fine-tune this level row says: whether its switches are as the level sets them.
fn fine_tune_state(values: &Map<String, Value>) -> String {
    if preset_matching(values).is_some() {
        return ghostex_i18n::tr("As the level sets it").to_string();
    }
    let preset = computer_level(values).preset_patch("");
    let wants = |key: &str| preset.get(key) == Some(&Value::Bool(true));
    let differ = [
        trust_project_folders_on(values) != wants(TRUST_PROJECT_FOLDERS_SETTING),
        plan_exit_on(values) != wants(PLAN_EXIT_SETTING),
        delete_check_on(values) != wants(DELETE_CHECK_SETTING),
    ]
    .into_iter()
    .filter(|differs| *differs)
    .count();
    match differ {
        // An older switch without a row here differs.
        0 => ghostex_i18n::tr("Custom").to_string(),
        1 => ghostex_i18n::tr("Custom: 1 switch differs").to_string(),
        count => ghostex_i18n::tr_args(
            "Custom: {count} switches differ",
            &[("count", &count.to_string())],
        ),
    }
}

impl PermissionsTab {
    pub(super) fn level_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let values = self.values(cx);
        // Until another computer said its level, no card is the picked one.
        let current = (!self.waits(Asked::ReadSettings)).then(|| computer_level(values.map()));
        let cards = PermissionLevel::ALL
            .into_iter()
            .map(|level| {
                let selected = Some(level) == current;
                // A card that isn't picked says what picking it sets.
                let points = if selected {
                    points(level, values.map())
                } else {
                    points(level, &level.preset_patch("picked"))
                };
                self.level_card(p, level, selected, points, cx)
            })
            .collect::<Vec<_>>();
        let description = match &self.machine_name {
            Some(name) if self.machine.is_some() => ghostex_i18n::tr_args(
                "Every agent on {computer}. You can lower the level from here.",
                &[("computer", name.as_str())],
            ),
            _ => "Every agent on this computer, unless it is in the exceptions below.".to_string(),
        };
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(settings_section_heading(
                p,
                "How much agents may do",
                Some(description.into()),
                None,
            ))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(px(10.0))
                    .items_stretch()
                    .children(cards),
            )
            .into_any_element()
    }

    fn level_card(
        &self,
        p: &SettingsPalette,
        level: PermissionLevel,
        selected: bool,
        points: Vec<(Point, &'static str)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = p.raised_hover;
        let description = points
            .iter()
            .map(|(_, text)| ghostex_i18n::tr(text))
            .collect::<Vec<_>>()
            .join(". ");
        let lines = points.into_iter().map(|(point, text)| {
            let color = if point == Point::Unchecked {
                p.agent_flag_warning_yellow()
            } else {
                p.muted
            };
            h_flex()
                .w_full()
                .items_start()
                .gap(px(9.0))
                .child(
                    settings_icon(point.icon(), 15.0, color)
                        .flex_shrink_0()
                        .mt(px(1.5)),
                )
                .child(div().flex_1().min_w_0().child(tr_text(text)))
        });
        v_flex()
            .id(SharedString::from(format!(
                "permissions-level-{}",
                level.as_str()
            )))
            .role(gpui::Role::RadioButton)
            .aria_label(level.label())
            .aria_description(description)
            .aria_toggled(a11y_toggled(selected))
            .flex_1()
            // One under the other when three don't fit.
            .min_w(px(180.0))
            .gap(px(7.0))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(if selected {
                p.card_picked_fill()
            } else {
                p.raised
            }))
            .cursor_pointer()
            .hover(move |this| this.bg(hsla(hover)))
            .on_press(cx, move |page: &mut Self, window, cx| {
                page.pick_level(level, window, cx)
            })
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(hsla(p.muted))
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(p.foreground))
                    .child(tr_text(level.label())),
            )
            .children(lines)
            .into_any_element()
    }

    /// The closed row with the switches a level sets, each with the chats it counts for.
    pub(super) fn fine_tune_section(
        &mut self,
        p: &SettingsPalette,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let values = self.values(cx);
        let waits = self.waits(Asked::ReadSettings);
        let open = (searching || self.fine_tune_open) && !waits;
        let state = if waits {
            skeleton(p, quiet(p, "As the level sets it")).into_any_element()
        } else {
            quiet(p, fine_tune_state(values.map()))
        };
        let mut rows = vec![settings_fold_row(
            p,
            FoldRow {
                id: "permissions-fine-tune".into(),
                label: ghostex_i18n::tr("Fine-tune this level").to_string().into(),
                open,
                frame: FoldFrame::SectionRow,
                trailing: Some(state),
                held_open: searching.then_some(OPEN_WHILE_SEARCHING),
            },
            |page: &mut Self, _window, cx| {
                page.fine_tune_open = !page.fine_tune_open;
                cx.notify();
            },
            cx,
        )];
        if !open {
            return settings_section(p, "", None, None, rows);
        }
        rows.push(toggle_field_with(
            p,
            TRUST_PROJECT_FOLDERS_SETTING,
            RowSpec::new("Trust project and worktree folders").description(
                "Mark each project and worktree folder as trusted before its agent starts, so no session stops at \"Do you trust this folder?\".",
            ),
            trust_project_folders_on(values.map()),
            None,
            |page: &mut Self, checked, _, cx| {
                let mut patch = Map::new();
                patch.insert(TRUST_PROJECT_FOLDERS_SETTING.to_string(), json!(checked));
                patch.insert(
                    TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING.to_string(),
                    json!(if checked { now() } else { String::new() }),
                );
                page.apply(patch, cx);
            },
            cx,
        ));
        // Not shown while the built-in browser is uninstalled (CDXC:CefRuntime 2026-12-08 in
        // tabs/general/web_runtime.rs).
        if !super::super::general::web_runtime::built_in_browser_removed() {
            rows.push(toggle_field_with(
                p,
                "permissionsOpenPages",
                RowSpec::new("Let agents open pages without asking").description(
                    "When Agents open pages in is your default browser, an agent's page opens there right away, and an extension's view opens in the side panel without asking. Pages in Ghostex's Browser open in the background. A page or file you asked an agent to show comes to the front by itself when its project is on screen. The same switch as Settings > Browser.",
                ),
                values.bool(OPEN_PAGES),
                None,
                |page: &mut Self, checked, _, cx| {
                    let mut patch = Map::new();
                    patch.insert(OPEN_PAGES.to_string(), json!(checked));
                    page.apply(patch, cx);
                },
                cx,
            ));
        }
        // An older gxserver may not send it; the row then stays hidden.
        let read_only = RowSpec::new("Let read-only helper threads leave plan mode")
            .hint("Counts while Autopilot answers for you")
            .description(
                "Approve a read-only helper's request to stop planning and start changing files.",
            );
        let waits = self.waits(Asked::ReadAutopilot);
        let on = self.autopilot_config()["readOnlyLeavePlan"].as_bool();
        if waits || on.is_some() {
            rows.push(toggle_field_with(
                p,
                "autopilotReadOnlyLeavePlan",
                read_only.coming(waits),
                on == Some(true),
                None,
                |page: &mut Self, checked, _, cx| {
                    page.set_autopilot(json!({ "readOnlyLeavePlan": checked }), cx)
                },
                cx,
            ));
        }
        let deletes_checked = delete_check_on(values.map());
        rows.push(toggle_field_with(
            p,
            DELETE_CHECK_SETTING,
            RowSpec::new("Check delete commands with the supervisor")
                .hint("Counts for Native chats on Skip permissions")
                .description(
                    "On Skip permissions, commands that delete files or data go to the supervisor model first, even while Autopilot is off. If it doesn't approve, the command is blocked and the agent tries another way. Removing your home, system or project folder is always blocked. This doesn't cover Terminal-based chats.",
                ),
            deletes_checked,
            None,
            |page: &mut Self, checked, _, cx| {
                let mut patch = Map::new();
                patch.insert(DELETE_CHECK_SETTING.to_string(), json!(checked));
                page.apply(patch, cx);
            },
            cx,
        ));
        if deletes_checked {
            rows.push(self.supervisor_row(p, cx));
        }
        rows.push(toggle_field_with(
            p,
            PLAN_EXIT_SETTING,
            RowSpec::new("Switch from plan mode to edit mode")
                .hint("Counts for Native chats on Skip permissions")
                .description(
                    "Approve an agent's \"Ready to code?\" at once in Native chats on Skip permissions.",
                ),
            plan_exit_on(values.map()),
            None,
            |page: &mut Self, checked, _, cx| {
                let mut patch = Map::new();
                patch.insert(PLAN_EXIT_SETTING.to_string(), json!(checked));
                page.apply(patch, cx);
            },
            cx,
        ));
        settings_section(p, "", None, None, rows)
    }

    fn supervisor_row(&self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let change = settings_button(
            p,
            "permissions-change-supervisor",
            "Change in Autopilot",
            Some("modals/settings/arrow-up-right.svg"),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.store.update(cx, |store, cx| {
                    store.open_advanced_fold(SettingsTabId::Autopilot);
                    store.scroll_to_section(SettingsTabId::Autopilot, "supervisor", cx);
                })
            },
            cx,
        );
        let mut spec = RowSpec::new("Supervisor model")
            .description("The same supervisor Autopilot uses.")
            .dependent();
        if let Some(label) = self
            .autopilot
            .as_ref()
            .and_then(|view| view["supervisorLabels"]["supervisor"].as_str())
        {
            spec = spec.readout(label.to_string());
        }
        setting_row(p, "permissionsSupervisor", spec, None, change, cx)
    }
}
