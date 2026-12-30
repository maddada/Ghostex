//! A workspace's Jira row: Site, Email and API token in one row with one Save, under the Linear
//! API key. Save checks the three with Jira before gxserver keeps them (`/api/setJiraSignIn`);
//! the token is never read back, only the site, email and account it signed in as
//! (`/api/readWorkModeStatus` `jira`).
//!
//! CDXC:WorkMode 2026-11-28 DECISION:
//! The repository owner picked one Jira row per workspace with three fields and one Save on the Jira mock (not three rows each saved on its own), Jira Cloud only.
//! SEE-ALSO: server/src/work_mode/jira.rs, server/src/server/route_http/work_mode.rs.
use super::super::super::fields::skeleton;
use super::super::super::store::store_gxserver_rpc;
use super::coming::stand_in;
use super::*;
use gpui_component::v_flex;

/// Saving waits for Jira's answer to the sign-in check.
const JIRA_SAVE_TIMEOUT: Duration = Duration::from_secs(30);

/// A workspace's saved sign-in, by `jira` of `/api/readWorkModeStatus`.
pub(super) fn sign_in_of<'a>(jira: Option<&'a Value>, workspace_id: &str) -> Option<&'a Value> {
    jira?
        .get("workspaces")?
        .get(workspace_id)
        .filter(|entry| entry.is_object())
}

impl WorkspacesTab {
    /// What `/api/readWorkModeStatus` says the workspace saved: site, email and account.
    fn saved_jira(&self, workspace_id: &str) -> Option<&Value> {
        sign_in_of(self.jira.as_ref(), workspace_id)
    }

    fn jira_field_id(workspace_id: &str, field: &str) -> SharedString {
        SharedString::from(format!("workspace-jira-{field}-{workspace_id}"))
    }

    fn save_jira(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        if self.saving_jira.contains(&workspace_id) {
            return;
        }
        let saved = self.saved_jira(&workspace_id).cloned().unwrap_or_default();
        let value = |page: &Self, field: &str| {
            let id = Self::jira_field_id(&workspace_id, field);
            page.drafts
                .get(&id)
                .cloned()
                .unwrap_or_else(|| text(&saved, field))
                .trim()
                .to_string()
        };
        let (site, email) = (value(self, "site"), value(self, "email"));
        let token = self
            .draft(&Self::jira_field_id(&workspace_id, "apiToken"))
            .trim()
            .to_string();
        if site.is_empty() || email.is_empty() || token.is_empty() {
            return;
        }
        self.saving_jira.insert(workspace_id.clone());
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setJiraSignIn",
            json!({ "workspaceId": workspace_id, "site": site, "email": email, "apiToken": token }),
            JIRA_SAVE_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.saving_jira.remove(&workspace_id);
                    match result {
                        Ok(_) => {
                            for field in ["site", "email", "apiToken"] {
                                let id = Self::jira_field_id(&workspace_id, field);
                                page.drafts.remove(&id);
                                page.fields.texts.remove(&id);
                            }
                        }
                        Err(error) => page.toast("error", "Couldn't sign in to Jira", &error, cx),
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    fn remove_jira(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        for field in ["site", "email", "apiToken"] {
            let id = Self::jira_field_id(&workspace_id, field);
            self.drafts.remove(&id);
            self.fields.texts.remove(&id);
        }
        self.write(
            "/api/setJiraSignIn",
            json!({ "workspaceId": workspace_id, "clear": true }),
            "Couldn't sign out of Jira",
            cx,
        );
    }

    /// One labelled field of the row: the label, then the input. `known` is whether what is saved in
    /// it is.
    fn jira_field(
        &mut self,
        p: &SettingsPalette,
        workspace_id: &str,
        field: &str,
        label: &'static str,
        saved: &str,
        placeholder: &str,
        known: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = Self::jira_field_id(workspace_id, field);
        let input = self.draft_input(&id, saved, placeholder, window, cx);
        if field == "apiToken" {
            super::super::accounts::widgets::sync_masked(
                &mut self.masked,
                &id,
                &input,
                true,
                window,
                cx,
            );
        }
        let input = settings_text_input(p, &input, Some(220.0), true, window, cx);
        h_flex()
            .max_w_full()
            .flex_wrap()
            .gap_x(px(8.0))
            .gap_y(px(2.0))
            .items_center()
            .child(
                div()
                    .w(px(92.0))
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child(crate::app::window::native_modal_kit::tr_text(label)),
            )
            .child(if known {
                input
            } else {
                skeleton(p, input).into_any_element()
            })
            .into_any_element()
    }

    /// The Jira row: status line, the three fields and Save / Remove. What is saved is a skeleton
    /// until it is `known`.
    pub(super) fn jira_row(
        &mut self,
        p: &SettingsPalette,
        at: usize,
        workspace_id: &str,
        known: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let saved = self.saved_jira(workspace_id).cloned();
        let saving = self.saving_jira.contains(workspace_id);
        let saved_text = |field: &str| {
            saved
                .as_ref()
                .map(|saved| text(saved, field))
                .unwrap_or_default()
        };
        let (saved_site, saved_email) = (saved_text("site"), saved_text("email"));
        // CDXC:ScreenshotMode 2026-12-16 WHY: the Jira site, email and account name are private
        // on a stream. They are registered for the mask everywhere, the status line is masked,
        // and since a text box cannot draw a masked copy while it edits, the Site and Email boxes
        // are left out while Broadcast mode is on (in app/screenshot_mode.rs).
        let account_name = saved_text("accountName");
        if known {
            crate::app::broadcast_known_values::contribute(
                "jira",
                crate::app::broadcast_known_values::values([
                    saved_site.as_str(),
                    saved_email.as_str(),
                    account_name.as_str(),
                ]),
            );
        }
        let broadcast = crate::app::screenshot_mode::screenshot_mode_on();
        const TOKEN_HELP: &str = "Make a token at id.atlassian.com → Security → API tokens.";
        let status = if saving {
            "Checking the sign-in with Jira…".to_string()
        } else if saved.is_some() {
            let account = saved_text("accountName");
            let who = if account.is_empty() {
                saved_email.clone()
            } else {
                account
            };
            crate::app::screenshot_mode::masked_string(format!(
                "{} {}",
                ghostex_i18n::tr_args(
                    "Saved · {who} @ {site}.",
                    &[("who", &who), ("site", &saved_site)]
                ),
                ghostex_i18n::tr("Paste a new token to change it.")
            ))
        } else {
            format!(
                "{} {}",
                ghostex_i18n::tr("Not set. Jira Cloud only."),
                ghostex_i18n::tr(TOKEN_HELP)
            )
        };
        // Fields of their own until then: what is saved comes into the real ones as they are made.
        let stand_in = stand_in(at);
        let fields_of = if known {
            workspace_id
        } else {
            stand_in.as_str()
        };
        let site = self.jira_field(
            p,
            fields_of,
            "site",
            "Site",
            &saved_site,
            "acme.atlassian.net",
            known,
            window,
            cx,
        );
        let email = self.jira_field(
            p,
            fields_of,
            "email",
            "Email",
            &saved_email,
            "you@acme.com",
            known,
            window,
            cx,
        );
        let token = self.jira_field(
            p,
            workspace_id,
            "apiToken",
            "API token",
            "",
            "Paste the API token",
            true,
            window,
            cx,
        );
        let filled = |page: &Self, field: &str, saved: &str| {
            let id = Self::jira_field_id(workspace_id, field);
            !page
                .drafts
                .get(&id)
                .map(String::as_str)
                .unwrap_or(saved)
                .trim()
                .is_empty()
        };
        let can_save = known
            && !saving
            && filled(self, "site", &saved_site)
            && filled(self, "email", &saved_email)
            && filled(self, "apiToken", "");
        let save_workspace = workspace_id.to_string();
        let remove_workspace = workspace_id.to_string();
        if known {
            self.remember(at, "jira", usize::from(saved.is_some()), cx);
        }
        let removes = if known {
            saved.is_some() && !saving
        } else {
            self.last_rows(at, "jira", 0, cx) > 0
        };
        let remove = removes.then(|| {
            settings_button(
                p,
                SharedString::from(format!("workspace-jira-remove-{workspace_id}")),
                "Remove",
                None,
                ButtonVariant::Ghost,
                false,
                None,
                move |page: &mut Self, _window, cx| page.remove_jira(remove_workspace.clone(), cx),
                cx,
            )
        });
        let buttons = h_flex()
            .gap(px(8.0))
            .justify_end()
            .children(remove.map(|remove| {
                if known {
                    remove
                } else {
                    skeleton(p, remove).into_any_element()
                }
            }))
            .child(settings_button(
                p,
                SharedString::from(format!("workspace-jira-save-{workspace_id}")),
                "Save",
                None,
                ButtonVariant::Outline,
                !can_save,
                None,
                move |page: &mut Self, _window, cx| page.save_jira(save_workspace.clone(), cx),
                cx,
            ));
        let control = v_flex()
            .max_w_full()
            .gap(px(6.0))
            .when(!broadcast, |control| control.child(site).child(email))
            .child(token)
            .child(buttons);
        setting_row(
            p,
            format!("workspace-jira-{workspace_id}"),
            if known {
                RowSpec::new("Jira").description(status)
            } else {
                RowSpec::new("Jira")
            },
            None,
            control.into_any_element(),
            cx,
        )
    }
}
