//! Settings > Agents > Antigravity: the Private profile switch and, while it is on, the Profile
//! account row with its Sign in.
//!
//! CDXC:AgentProviders 2026-11-29 DECISION:
//! User, on the mockup page for the agent GUI picks (Q5525 option A, Q5535): "A switch, with the account under it", off until turned on. gxserver owns what the switch does (server/src/acp/antigravity_profile.rs); this file draws the two rows and asks gxserver for the sign-in's state through `/api/agentSignIn` as `antigravity-profile`. The account row says whether the profile is signed in, not as whom: agy does not tell an ACP client the account's address. The sign-in it shows is this computer's Antigravity sign-in, which the profile shares (the real run and the user's "Fix the wording", Q275, in that file).
//! SEE-ALSO: packages/settings-catalog/src/pages/agents.rs (`antigravityPrivateProfile`, the row's words for Settings search and the Help files).
//!
//! CDXC:AgentProviders 2026-12-01 DECISION: Q231 ("Yes, on the computer only"): the Profile account row's Sign in gets Settings > Accounts' code box (mockup d9): gxserver runs `agy acp --login` for the profile, the row says Waiting for the code, and the field under it sends the code the page shows to `/api/agentSignInCode`, which takes the profile's code only from this computer.

use super::super::super::fields::{
    PageAction, RowSpec, action_buttons_field, card_inset, setting_row, settings_note_row,
    toggle_field,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_gxserver_rpc};
use super::super::accounts::sign_in_code_box::{
    CodeBox, CodeBoxPhase, SendCode, code_box, forget_code_fields, waiting_readout,
};
use super::AgentsTab;
use gpui::{AnyElement, Context, IntoElement as _, Window, div};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

pub(super) const PRIVATE_PROFILE: &str = "antigravityPrivateProfile";
/// The profile's sign-in in `/api/agentSignIn` (gxserver's `SIGN_IN_AGENT`).
const SIGN_IN_AGENT: &str = "antigravity-profile";
/// How often the row asks again while a sign-in is open in the browser.
const WATCH_EVERY: Duration = Duration::from_secs(2);

/// The code box's id under the Profile account row.
const PROFILE_CODE_BOX: &str = "antigravity-profile";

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
    /// This row's Sign in started the sign-in, so its page opens in the browser once.
    pressed: bool,
    /// The page opened already.
    opened: Option<String>,
    /// A code is on its way.
    sending: bool,
    /// Why the last code was not taken (gxserver's sentence).
    code_error: Option<String>,
}

impl AgentsTab {
    /// The switch, and the account row under it while it is on.
    pub(super) fn antigravity_profile_rows(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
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
            // Turned off mid-sign-in: a code typed but not sent goes with the box.
            forget_code_fields(self, PROFILE_CODE_BOX);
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
        let checking = signing_in && flag("codeSent") == Some(true);
        let signed_in = flag("signedIn");
        // gxserver's fixed sentence for a code that didn't work (never agy's own words).
        let sign_in_error = status
            .and_then(|status| status.get("signInError"))
            .and_then(Value::as_str)
            .map(str::to_string);
        // Rows draw no text under their name (CDXC:Settings 2026-09-09), so the state is the short
        // muted word after the row's name and the full sentence is behind the info icon.
        let (short, state) = if let Some(reason) = unavailable.as_deref() {
            ("Not available here", reason.to_string())
        } else if let Some(error) = account.error.as_deref() {
            ("Didn't work", error.to_string())
        } else if let Some(update) = needs_update {
            ("Needs an update", update.to_string())
        } else if checking {
            (
                "Checking the code\u{2026}",
                "Antigravity is checking the code.".to_string(),
            )
        } else if signing_in {
            (
                "Waiting for the code",
                "Sign in with Google in the browser that opened, then paste the code its last page shows.".to_string(),
            )
        } else if flag("signInFailed") == Some(true) {
            (
                "Sign-in didn't finish",
                sign_in_error
                    .clone()
                    .unwrap_or_else(|| "The sign-in didn't finish. Try again.".to_string()),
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
        // While the sign-in runs, its word sits on the right with a spinner (mockup d9) instead of
        // after the row's name.
        let spec = RowSpec::new("Profile account");
        let spec = if signing_in {
            spec
        } else {
            spec.readout(short)
        };
        let spec = spec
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
                // Cancel sits in the code box under the row.
                Vec::new()
            } else if signed_in == Some(true) {
                // CDXC:AgentProviders 2026-11-30 DECISION: User, told that Sign out on this row cannot sign anything out (the profile uses this computer's Antigravity sign-in, and deleting the profile's own file leaves it signed in; W58 Q280): "Hide it". A signed-in row shows its state and no button; signing out is Antigravity's own, or the Antigravity entry in Settings > Accounts.
                Vec::new()
            } else if status.is_some() {
                let label = if flag("signInFailed") == Some(true) {
                    "Try again"
                } else {
                    "Sign in"
                };
                vec![(label, call("start"))]
            } else {
                Vec::new()
            };
        rows.push(if actions.is_empty() {
            let control = if signing_in {
                waiting_readout(p, "antigravity-profile-readout", short)
            } else {
                div().into_any_element()
            };
            setting_row(p, "antigravityProfileAccount", spec, None, control, cx)
        } else {
            action_buttons_field(p, "antigravityProfileAccount", spec, actions, cx)
        });
        // The reason in plain sight, not only behind the row's info icon: chats in the profile
        // are refused until it is fixed or the switch is turned off.
        if let Some(reason) = unavailable {
            rows.push(settings_note_row(p, reason));
        }
        // Why the last sign-in didn't finish (a refused code), in plain sight beside Try again.
        if !signing_in && account.error.is_none() && flag("signInFailed") == Some(true) {
            if let Some(error) = sign_in_error {
                rows.push(settings_note_row(p, error));
            }
        }
        if signing_in {
            let status = status.cloned().unwrap_or(Value::Null);
            rows.push(card_inset(
                self.antigravity_profile_code_box(p, &status, checking, window, cx),
            ));
        } else {
            // Cancelled or ended: a code typed but not sent goes with the box.
            forget_code_fields(self, PROFILE_CODE_BOX);
        }
        rows
    }

    /// The code box under the Profile account row while its sign-in runs (mockup d9).
    fn antigravity_profile_code_box(
        &mut self,
        p: &SettingsPalette,
        status: &Value,
        checking: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let url = status
            .get("signInUrl")
            .and_then(Value::as_str)
            .filter(|url| url.starts_with("https://"))
            .map(str::to_string);
        let phase = if checking {
            CodeBoxPhase::Checking {
                title: None,
                detail: "Antigravity is checking it. This closes when you're signed in.".into(),
            }
        } else {
            CodeBoxPhase::Waiting {
                title: None,
                detail: if url.is_some() {
                    "Sign in with Google in the browser that opened, then paste the code its last page shows.".into()
                } else {
                    "Ghostex is starting the sign-in.".into()
                },
                url,
                sign_in_id: status
                    .get("signInId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            }
        };
        let view = CodeBox {
            id: PROFILE_CODE_BOX.to_string(),
            phase,
            sending: self.antigravity_profile.sending,
            error: self.antigravity_profile.code_error.clone(),
            copy_link: false,
        };
        let on_send: SendCode<Self> = Rc::new(|page: &mut Self, sign_in_id, code, cx| {
            page.send_antigravity_profile_code(sign_in_id, code, cx)
        });
        code_box(
            self,
            p,
            view,
            on_send,
            |page: &mut Self, _window, cx| page.ask_antigravity_profile("cancel", cx),
            window,
            cx,
        )
    }

    /// Continue: the code goes to the profile's sign-in it was shown for, once.
    fn send_antigravity_profile_code(
        &mut self,
        sign_in_id: String,
        code: String,
        cx: &mut Context<Self>,
    ) {
        self.antigravity_profile.sending = true;
        self.antigravity_profile.code_error = None;
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/agentSignInCode",
            json!({ "agentId": SIGN_IN_AGENT, "signInId": sign_in_id, "code": code }),
            Duration::from_secs(30),
            move |answer, cx| {
                let _ = this.update(cx, |page, cx| {
                    let account = &mut page.antigravity_profile;
                    account.sending = false;
                    match answer {
                        Ok(status) => account.status = Some(status),
                        Err(error) => account.code_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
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
            self.antigravity_profile.code_error = None;
        }
        if operation == "start" {
            self.antigravity_profile.pressed = true;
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
                    // `agy acp --login` opens no browser: the page opens once when this row's Sign
                    // in started it.
                    let open = account
                        .status
                        .as_ref()
                        .filter(|status| {
                            status.get("startedFrom").and_then(Value::as_str) == Some("setup")
                        })
                        .and_then(|status| status.get("signInUrl").and_then(Value::as_str))
                        .filter(|url| url.starts_with("https://"))
                        .filter(|url| account.pressed && account.opened.as_deref() != Some(*url))
                        .map(str::to_string);
                    if let Some(url) = open {
                        account.opened = Some(url.clone());
                        post_store_message(
                            &page.store,
                            json!({ "type": "openExternalUrl", "url": url }),
                            cx,
                        );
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
