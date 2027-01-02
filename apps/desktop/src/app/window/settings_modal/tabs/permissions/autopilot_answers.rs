//! While Autopilot answers for you: the steps it takes only when the user allows them (its hard
//! limits), the folders outside a project it may change, and what it does with GitHub commands.
use super::*;

/// The hard limits: their key in Autopilot's `limits`, label and line (moved from Settings >
/// Autopilot; CDXC:Autopilot 2026-11-30 Q292/Q310 on `writeOutsideProject` still holds).
const HARD_LIMITS: &[(&str, &str, &str)] = &[
    (
        "pushBranch",
        "Push a branch",
        "Push work to a branch other than main. Nothing reaches your users.",
    ),
    (
        "finishRelease",
        "Finish a release you asked for",
        "Retry its failed jobs, push and publish it. It never starts one.",
    ),
    (
        "pushMain",
        "Push main",
        "Other sessions' local commits could go with it.",
    ),
    (
        "merge",
        "Merge pull requests",
        "Merge a pull request on GitHub.",
    ),
    (
        "deleteOutsideProject",
        "Delete outside the project",
        "Delete files outside the project and its work folders.",
    ),
    (
        "writeOutsideProject",
        "Change files outside the project",
        "Edit files outside the project. Never keys or settings files.",
    ),
    (
        "postPublicly",
        "Post publicly",
        "Post on Discord or X, comment on GitHub, or send email.",
    ),
];

/// What the closed Steps you allow row says: "None", "Push a branch · 1 of 7", "3 of 7".
fn allowed_steps(limits: &Value) -> String {
    let allowed: Vec<&str> = HARD_LIMITS
        .iter()
        .filter(|(key, ..)| limits[*key].as_bool() == Some(true))
        .map(|(_, label, _)| *label)
        .collect();
    if allowed.is_empty() {
        return ghostex_i18n::tr("None").to_string();
    }
    let count = ghostex_i18n::tr_args(
        "{count} of {total}",
        &[
            ("count", &allowed.len().to_string()),
            ("total", &HARD_LIMITS.len().to_string()),
        ],
    );
    match allowed.as_slice() {
        [only] => format!("{} \u{b7} {count}", ghostex_i18n::tr(only)),
        _ => count,
    }
}

impl PermissionsTab {
    pub(super) fn autopilot_section(
        &mut self,
        p: &SettingsPalette,
        searching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let waits = self.waits(Asked::ReadAutopilot);
        let config = if waits {
            // The rows it always has. Its values are skeletons.
            json!({ "limits": {}, "allowedFolders": [], "ghCommands": "allowAll", "enabled": false })
        } else {
            self.autopilot_config()
        };
        let mut rows = Vec::new();
        if config["limits"].is_object() {
            let open = (searching || self.steps_open) && !waits;
            let allowed = quiet(p, allowed_steps(&config["limits"]));
            rows.push(settings_fold_row(
                p,
                FoldRow {
                    about: None,
                    id: "permissions-steps".into(),
                    label: ghostex_i18n::tr("Steps you allow").to_string().into(),
                    open,
                    frame: FoldFrame::SectionRow,
                    trailing: Some(if waits {
                        skeleton(p, allowed).into_any_element()
                    } else {
                        allowed
                    }),
                    held_open: searching.then_some(OPEN_WHILE_SEARCHING),
                },
                |page: &mut Self, _window, cx| {
                    page.steps_open = !page.steps_open;
                    cx.notify();
                },
                cx,
            ));
            for (key, label, description) in HARD_LIMITS.iter().filter(|_| open) {
                rows.push(toggle_field_with(
                    p,
                    *key,
                    RowSpec::new(*label).description(*description).dependent(),
                    config["limits"][*key].as_bool() == Some(true),
                    None,
                    move |page: &mut Self, checked, _, cx| {
                        page.set_autopilot(json!({ "limits": { *key: checked } }), cx)
                    },
                    cx,
                ));
            }
            if self.machine.is_none() {
                rows.extend(self.allowed_folders_row(p, &config, cx));
            }
        }
        // An older gxserver sends no `ghCommands`, so the row stays hidden there.
        if let Some(held) = config["ghCommands"].as_str() {
            rows.push(select_field(
                self,
                p,
                "autopilotGhCommands",
                RowSpec::new("GitHub commands")
                    .coming(waits)
                    .subtitle("The rest of GitHub, besides the steps above")
                    .description(match held {
                        "checkSupervisor" => "The supervisor checks each gh command that changes something on GitHub, and approves it or tells the agent what to do instead.",
                        "holdRisky" => "Commands that are hard to undo or touch access (deleting, repository settings, secrets, keys) are declined; the rest are approved.",
                        _ => "Other gh commands are approved. Merging, pull requests, comments, releases and workflows follow the hard limits.",
                    }),
                None,
                &[
                    option("Allow all", "allowAll"),
                    option("Check them with the supervisor", "checkSupervisor"),
                    option("Hold the risky ones", "holdRisky"),
                ],
                held,
                Some(264.0),
                |page: &mut Self, value, _, cx| {
                    page.set_autopilot(json!({ "ghCommands": value }), cx)
                },
                window,
                cx,
            ));
        }
        let state = config["enabled"].as_bool().map(|on| {
            let state = if on {
                "Autopilot is on"
            } else {
                "Autopilot is off"
            };
            let state = quiet(p, state);
            if waits {
                skeleton(p, state).into_any_element()
            } else {
                state
            }
        });
        settings_section(
            p,
            "While Autopilot answers for you",
            Some("Its hard limits: big steps it takes only when you allow them here.".into()),
            state,
            rows,
        )
    }
}
