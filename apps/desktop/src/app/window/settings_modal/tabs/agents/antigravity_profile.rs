//! Settings > Agents > Antigravity: the Private profile switch and, while it is on, the Profile
//! account row with its Sign in.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User, on the mockup page for the agent GUI picks (Q5525 option A, Q5535): "A switch, with the account under it", off until turned on. gxserver owns what the switch does (server/src/acp/antigravity_profile.rs); this file draws the two rows and asks gxserver for the sign-in's state through `/api/agentSignIn` as `antigravity-profile`. The account row says whether the profile is signed in, not as whom: agy does not tell an ACP client the account's address. The sign-in it shows is this computer's Antigravity sign-in, which the profile shares (the real run and the user's "Fix the wording", Q275, in that file).
//! SEE-ALSO: packages/settings-catalog/src/pages/agents.rs (`antigravityPrivateProfile`, the row's words for Settings search and the Help files).

use super::super::super::fields::{
    PageAction, RowSpec, action_buttons_field, setting_row, settings_note_row, toggle_field,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::AgentsTab;
use gpui::{AnyElement, Context, IntoElement as _, div};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

pub(super) const PRIVATE_PROFILE: &str = "antigravityPrivateProfile";
/// The profile's sign-in in `/api/agentSignIn` (gxserver's `SIGN_IN_AGENT`).
const SIGN_IN_AGENT: &str = "antigravity-profile";
/// How often the row asks again while a sign-in is open in the browser.
const WATCH_EVERY: Duration = Duration::from_secs(3);

const DESCRIPTION: &str = "Native Antigravity chats start in a profile of their own, with its own chats and settings and only your skills and AGENTS.md. It uses this computer's Antigravity sign-in. Google and Antigravity variables from your environment and your own Antigravity agents, plugins, hooks and MCP servers are left out. Terminal-based chats and chats started before keep using your own Antigravity. Commands the agent runs see your config folders through links; a new one they create stays in the profile.";

/// What the Profile account row knows.
#[derive(Clone, Debug, Default)]
pub(super) struct ProfileAccount {
    /// gxserver's last `/api/agentSignIn` answer for the profile.
    status: Option<Value>,
    /// A question to gxserver is on its way.
    asking: bool,
    /// Why the last Sign in did not work.
    error: Option<String>,
}

impl AgentsTab {
    /// The switch, and the account row under it while it is on.
    pub(super) fn antigravity_profile_rows(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let on = self.antigravity_profile_on(cx);
        let mut rows = vec![toggle_field(
            self,
            p,
            PRIVATE_PROFILE,
            // It applies to Native chats only, so it sits under Session mode as its dependent row
            // (the caller shows it only while Session mode is Native).
            RowSpec::new("Private profile")
                .description(DESCRIPTION)
                .dependent(),
            on,
            cx,
        )];
        if !on {
            return rows;
        }
        if self.antigravity_profile.status.is_none() && !self.antigravity_profile.asking {
            self.ask_antigravity_profile("status", cx);
        }
        let account = &self.antigravity_profile;
        // An answer made while gxserver still read the switch as off says nothing yet: the row
        // keeps checking until the saved switch has reached it (`ask_antigravity_profile`).
        let status = account
            .status
            .as_ref()
            .filter(|status| status.get("off").and_then(Value::as_bool) != Some(true));
        let flag = |key: &str| {
            status
                .and_then(|status| status.get(key))
                .and_then(Value::as_bool)
        };
        let needs_update = status
            .and_then(|status| status.get("needsUpdate"))
            .and_then(Value::as_str);
        // Why the profile cannot be used on this computer now (gxserver's sentence: no keyring
        // for agy to keep the sign-in in). Nothing can be signed in then.
        let unavailable = status
            .and_then(|status| status.get("unavailable"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let signing_in = flag("signingIn") == Some(true);
        let signed_in = flag("signedIn");
        // Rows draw no text under their name (CDXC:Settings 2026-09-09), so the state is the short
        // muted word after the row's name and the full sentence is behind the info icon.
        let (short, state) = if let Some(reason) = unavailable.as_deref() {
            ("Not available here", reason.to_string())
        } else if let Some(error) = account.error.as_deref() {
            ("Didn't work", error.to_string())
        } else if let Some(update) = needs_update {
            ("Needs an update", update.to_string())
        } else if signing_in {
            (
                "Signing in\u{2026}",
                "Finish signing in to Google in your browser.".to_string(),
            )
        } else if flag("signInFailed") == Some(true) {
            (
                "Sign-in didn't finish",
                "The sign-in didn't finish. Try again.".to_string(),
            )
        } else {
            match signed_in {
                Some(true) => ("Signed in", "Signed in.".to_string()),
                Some(false) => (
                    "Not signed in",
                    "Not signed in. Sign in before you start a chat.".to_string(),
                ),
                None if status.is_none() => ("Checking\u{2026}", "Checking\u{2026}".to_string()),
                None => (
                    "Couldn't check",
                    "Ghostex couldn't check this profile's sign-in.".to_string(),
                ),
            }
        };
        let spec = RowSpec::new("Profile account")
            .readout(short)
            .description(format!(
                "{state} The profile uses this computer's Antigravity sign-in, the same one as your own Antigravity. Ghostex shows whether it is signed in, not which account. To sign out or switch account, use Antigravity itself or the Antigravity entry in Settings > Accounts."
            ))
            .dependent();
        let call = |operation: &'static str| -> PageAction<Self> {
            Rc::new(move |page: &mut Self, _window, cx| page.ask_antigravity_profile(operation, cx))
        };
        let actions: Vec<(&'static str, PageAction<Self>)> =
            if unavailable.is_some() || needs_update.is_some() {
                vec![("Check again", call("check"))]
            } else if signing_in {
                vec![("Cancel", call("cancel"))]
            } else if signed_in == Some(true) {
                // CDXC:AgentProviders 2026-11-30 DECISION: User, told that Sign out on this row cannot sign anything out (the profile uses this computer's Antigravity sign-in, and deleting the profile's own file leaves it signed in; W58 Q280): "Hide it". A signed-in row shows its state and no button; signing out is Antigravity's own, or the Antigravity entry in Settings > Accounts.
                Vec::new()
            } else if status.is_some() {
                vec![("Sign in", call("start"))]
            } else {
                Vec::new()
            };
        rows.push(if actions.is_empty() {
            setting_row(
                p,
                "antigravityProfileAccount",
                spec,
                None,
                div().into_any_element(),
                cx,
            )
        } else {
            action_buttons_field(p, "antigravityProfileAccount", spec, actions, cx)
        });
        // The reason in plain sight, not only behind the row's info icon: chats in the profile
        // are refused until it is fixed or the switch is turned off.
        if let Some(reason) = unavailable {
            rows.push(settings_note_row(p, reason));
        }
        rows
    }

    fn antigravity_profile_on(&self, cx: &gpui::App) -> bool {
        self.store
            .read(cx)
            .value(PRIVATE_PROFILE)
            .as_bool()
            .unwrap_or(false)
    }

    /// Asks gxserver about the profile's sign-in (`status`, `check`), or to start, cancel or end
    /// it, and keeps asking while a sign-in is open in the browser.
    fn ask_antigravity_profile(&mut self, operation: &'static str, cx: &mut Context<Self>) {
        if self.antigravity_profile.asking {
            return;
        }
        self.antigravity_profile.asking = true;
        if operation != "status" {
            self.antigravity_profile.error = None;
        }
        cx.notify();
        let params = json!({ "agentId": SIGN_IN_AGENT, "operation": operation });
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentSignIn",
            params,
            Duration::from_secs(40),
            move |answer, cx| {
                let Ok(watch) = this.update(cx, |page, cx| {
                    let account = &mut page.antigravity_profile;
                    account.asking = false;
                    match answer {
                        Ok(status) => account.status = Some(status),
                        Err(error) if operation != "status" => account.error = Some(error),
                        Err(_) => account.status = Some(Value::Null),
                    }
                    cx.notify();
                    // Asked again while a sign-in is open in the browser, and while gxserver
                    // still answers that the switch is off although it is on here.
                    let status = account.status.clone();
                    let says = |key: &str| {
                        status
                            .as_ref()
                            .and_then(|status| status.get(key))
                            .and_then(Value::as_bool)
                            == Some(true)
                    };
                    says("signingIn") || (says("off") && page.antigravity_profile_on(cx))
                }) else {
                    return;
                };
                if !watch {
                    return;
                }
                let Some(page) = this.upgrade() else {
                    return;
                };
                page.update(cx, |_, cx| {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(WATCH_EVERY).await;
                        let _ = this.update(cx, |page, cx| {
                            if page.active {
                                page.ask_antigravity_profile("status", cx);
                            }
                        });
                    })
                    .detach();
                });
            },
            cx,
        );
    }
}
