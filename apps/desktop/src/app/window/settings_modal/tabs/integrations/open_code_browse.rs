//! Settings > Browser Use > Your own Chrome: OpenCode Browse, which lets agents use the user's
//! real, signed-in Chrome. The row says whether the `browse` command is on this computer, and its
//! buttons open a Main Hub terminal with Browse's own command typed in (not run): Set up, Pair
//! browser and Uninstall. Ghostex installs nothing itself and adds no MCP entry.
//!
//! CDXC:Boosts 2026-12-09 DECISION:
//! User (Q998, on adding a "Use your own Chrome…" row to the Browser's Lend to Agent menu): "dont show the command there. just open settings to opencode browse in settings please", with a Browser Use page in Settings for installing and managing it. Keeps the 2026-11-27 decision that the user installs and pairs Browse themselves: Ghostex only types Browse's commands into a terminal for them to run.
//! SEE-ALSO: server/src/shown_commands/registry.rs (`openCodeBrowse*`), apps/desktop/src/app/helpers/os_cli/cli_status.rs (`openCodeBrowseInstalled`), apps/desktop/src/app/browser_tab_lend.rs (the menu row), packages/gx-chat-core/src/extras/boosts.rs (the Browser use Boost).

use super::*;

/// Browse's repository, after the row's name.
const BROWSE_REPOSITORY_LABEL: &str = "anomalyco/browse ↗";
const BROWSE_REPOSITORY_URL: &str = "https://github.com/anomalyco/browse#install";

/// The shown-command ids gxserver resolves to Browse's commands (registry.rs).
const SETUP_COMMAND: &str = "openCodeBrowseInstall";
const PAIR_COMMAND: &str = "openCodeBrowsePair";
const UNINSTALL_COMMAND: &str = "openCodeBrowseUninstall";

pub(super) const OPEN_CODE_BROWSE_TITLE: &str = "Your own Chrome";

impl IntegrationsTab {
    /// Opens a Main Hub terminal on this computer with Browse command `command_id` typed in.
    fn open_browse_terminal(&mut self, command_id: &str, cx: &mut Context<Self>) {
        // Whether it is set up isn't known before the first answer.
        if self.first_check && command_id == SETUP_COMMAND {
            return;
        }
        post_store_message(
            &self.store,
            json!({
                "type": "openShownCommandTerminal",
                "commandId": command_id,
                "machineId": Value::Null,
            }),
            cx,
        );
    }

    pub(super) fn open_code_browse_section(
        &mut self,
        p: &SettingsPalette,
        status: Option<&Value>,
        checking: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let installed = flag(status, "openCodeBrowseInstalled") == Some(true);
        // Browse's Windows installer is a PowerShell line a Main Hub terminal may not run as it is
        // (installs.rs), so Windows gets the setup steps' link instead of the terminal buttons.
        let terminal = !cfg!(target_os = "windows");
        let mut controls = Vec::new();
        if installed {
            if terminal {
                controls.push(settings_button(
                    p,
                    "integrations-browse-pair",
                    "Pair browser",
                    Some(ICON_TERMINAL),
                    ButtonVariant::Outline,
                    false,
                    None,
                    |page: &mut Self, _window, cx| page.open_browse_terminal(PAIR_COMMAND, cx),
                    cx,
                ));
                controls.push(ghost_icon_button(
                    p,
                    "integrations-browse-uninstall",
                    ICON_TRASH,
                    p.foreground,
                    "Uninstall OpenCode Browse (opens a terminal with browse uninstall typed in)"
                        .to_string(),
                    false,
                    String::new(),
                    |page, _window, cx| page.open_browse_terminal(UNINSTALL_COMMAND, cx),
                    cx,
                ));
            }
        } else if terminal {
            controls.push(settings_button(
                p,
                "integrations-browse-setup",
                "Set up in terminal",
                Some(ICON_TERMINAL),
                ButtonVariant::Outline,
                checking,
                Some("Checking whether OpenCode Browse is set up.".into()),
                |page: &mut Self, _window, cx| page.open_browse_terminal(SETUP_COMMAND, cx),
                cx,
            ));
        } else {
            controls.push(settings_button(
                p,
                "integrations-browse-steps",
                "Setup steps",
                Some(ICON_DOWNLOAD),
                ButtonVariant::Outline,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    post_store_message(
                        &page.store,
                        json!({ "type": "openExternalUrl", "url": BROWSE_REPOSITORY_URL }),
                        cx,
                    );
                },
                cx,
            ));
        }
        let controls = controls_to_come(p, self.coming, controls);
        let link = div()
            .id("integrations-browse-repository")
            .flex_shrink_0()
            .cursor_pointer()
            .text_size(px(14.0))
            .line_height(px(18.9))
            .text_color(hsla(p.primary))
            .hover(|this| this.underline())
            .tooltip(tooltip_text(BROWSE_REPOSITORY_URL))
            .on_click(cx.listener(|page, _: &ClickEvent, _window, cx| {
                post_store_message(
                    &page.store,
                    json!({ "type": "openExternalUrl", "url": BROWSE_REPOSITORY_URL }),
                    cx,
                );
            }))
            .child(BROWSE_REPOSITORY_LABEL)
            .into_any_element();
        let checking = checking || self.coming;
        let state = if checking {
            String::new()
        } else {
            let state = if installed {
                "Set up on this computer."
            } else {
                "Not set up on this computer."
            };
            format!("{} ", ghostex_i18n::tr(state))
        };
        let row = integration_row(
            p,
            "open-code-browse",
            Some(if checking {
                ListItemStatus::Neutral
            } else if installed {
                ListItemStatus::Success
            } else {
                ListItemStatus::Warning
            }),
            Some("modals/settings/browser.svg"),
            RowTitle {
                link: Some(link),
                label: "OpenCode Browse".to_string(),
                description: format!(
                    "{state}{}",
                    ghostex_i18n::tr(
                        "Lets agents use your real, signed-in Chrome (or Edge, Brave, Arc and other Chromium browsers) in background tabs of their own, with the logins you already have. The Browser use Boost sends website tasks to it. Set up opens a terminal with Browse's installer typed in: it asks which agents to add it to, then opens its Chrome extension to pair. Free and open source from the makers of OpenCode."
                    )
                ),
                badge: None,
                pill: None,
            },
            controls,
        );
        settings_section(
            p,
            OPEN_CODE_BROWSE_TITLE,
            Some(
                "Agents work in your everyday browser, signed in as you, in tabs of their own. Restart agents that were already running after setting it up."
                    .into(),
            ),
            None,
            vec![row],
        )
        .map(IntoElement::into_any_element)
    }
}
