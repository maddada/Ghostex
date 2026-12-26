//! Only the choices needed to reconstruct setup. Never serialize a window, a settings
//! snapshot, a sign-in response, a pending command or a previous permission result.
use super::super::settings_modal::catalog::{module, settings_catalog};
use super::{GpuiOnboardingWindow, Screen, setting_up::Phase};
use ghostex_settings_catalog::permission_level::PermissionLevel;
use gpui::Context;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SetupProgress {
    screen: Screen,
    picked: Vec<String>,
    picked_by_user: bool,
    more_open: bool,
    skipped: Vec<String>,
    setup_agent: String,
    sign_in_index: usize,
    cli_detected: bool,
    theme: Option<String>,
    hide_art: Option<bool>,
    previous_art: Option<[String; 2]>,
    permissions_open: bool,
    level: Option<String>,
    review_level: bool,
    range: String,
    excluded_sources: BTreeSet<String>,
    import_count: Option<u64>,
    phone_open: bool,
    android: bool,
    pair_phone: bool,
}

impl SetupProgress {
    /// The live roster arrives after restore. Validate against the built-in list
    /// first, keeping the sign-in target by identity if an earlier pick disappeared.
    fn validate_picks(&mut self) {
        let roster = settings_catalog()
            .module_value(module::SIDEBAR_AGENTS, "DEFAULT_SIDEBAR_AGENTS")
            .and_then(serde_json::Value::as_array);
        let default = self.picked.first().cloned();
        let signing_in = self
            .picked
            .iter()
            .filter(|id| !self.skipped.contains(id))
            .nth(self.sign_in_index)
            .cloned();
        let mut seen = BTreeSet::new();
        self.picked.retain(|id| {
            id != super::model::CLAUDE_CLOUD_AGENT_ID
                && roster.is_some_and(|agents| agents.iter().any(|agent| agent["agentId"] == *id))
                && seen.insert(id.clone())
        });
        self.skipped.retain(|id| seen.contains(id));
        let current = self
            .picked
            .iter()
            .filter(|id| !self.skipped.contains(id))
            .position(|id| Some(id) == signing_in.as_ref());
        self.sign_in_index = current.unwrap_or(0);
        if !matches!(self.screen, Screen::Welcome | Screen::Look | Screen::Terminal | Screen::Pick)
            // Set up agents later can leave every picked agent out; past Setting your agents
            // up that is a real place to resume.
            && ((self.screen == Screen::SettingUp
                && self.picked.iter().all(|id| self.skipped.contains(id)))
                || self.picked.first() != default.as_ref()
                || (self.screen == Screen::SettingUp
                    && (!seen.contains(&self.setup_agent)
                        || self.skipped.contains(&self.setup_agent)))
                || (self.screen == Screen::SignIn && current.is_none()))
        {
            self.screen = Screen::Pick;
            self.picked_by_user = true;
            self.more_open = false;
        }
    }
}

impl GpuiOnboardingWindow {
    /// CDXC:Onboarding 2026-12-12 DECISION: Resume the actual step (including Back).
    /// The host defers commands until the next frame. A macOS quit can beat that frame.
    pub(super) fn checkpoint(&self) {
        let Some(save) = self.save_progress else {
            return;
        };
        if self.closed {
            return;
        }
        save(Some(SetupProgress {
            screen: self.screen,
            picked: self.picked.clone(),
            picked_by_user: self.picked_by_user,
            more_open: self.more_open,
            skipped: self.setup.skipped.clone(),
            setup_agent: self.setup.agent_id.clone(),
            sign_in_index: self.sign_in_index,
            cli_detected: self.cli_detected_reported,
            theme: self.look.picked_theme.clone(),
            hide_art: self.look.artwork_hidden,
            previous_art: self.look.artwork_before_hide.as_ref().and_then(|art| {
                Some([
                    art.get("windowArt")?.as_str()?.to_owned(),
                    art.get("windowArtLight")?.as_str()?.to_owned(),
                ])
            }),
            permissions_open: self.integrations.sheet_open,
            level: self.permissions_step.picked.map(|p| p.as_str().to_owned()),
            review_level: self.permissions_step.notice_open,
            range: self.chats.range.clone(),
            excluded_sources: self.chats.off.clone(),
            import_count: self.chats.started,
            phone_open: self.phone.sheet_open,
            android: self.phone.android,
            pair_phone: self.phone_queued,
        }));
    }

    pub(super) fn restore(&mut self, mut saved: SetupProgress, cx: &mut Context<Self>) {
        saved.validate_picks();
        self.picked = saved.picked;
        self.picked_by_user = saved.picked_by_user
            || !matches!(
                saved.screen,
                Screen::Welcome | Screen::Look | Screen::Terminal | Screen::Pick
            );
        self.more_open = saved.more_open;
        self.setup.skipped = saved.skipped;
        self.cli_detected_reported = saved.cli_detected;
        self.sign_in_index = saved
            .sign_in_index
            .min(self.sign_in_agents().len().saturating_sub(1));
        self.look.picked_theme = saved.theme;
        self.look.artwork_hidden = saved.hide_art;
        self.look.artwork_before_hide = saved.previous_art.map(|[dark, light]| {
            [
                ("windowArt".to_string(), dark.into()),
                ("windowArtLight".to_string(), light.into()),
            ]
            .into_iter()
            .collect()
        });
        self.chats.range = saved.range;
        self.chats.off = saved.excluded_sources;
        self.chats.started = saved.import_count;
        self.phone.android = saved.android;
        self.phone_queued = saved.pair_phone;
        self.phone.sheet_open = saved.screen == Screen::Phone && saved.phone_open;
        // A checkpoint never authorizes Skip permissions. An interrupted confirmation
        // must go through the normal notice and owner check again.
        let level = saved.level.as_deref().and_then(PermissionLevel::parse);
        let unconfirmed = level == Some(PermissionLevel::SkipPermissions)
            && self.settings.permission_level != PermissionLevel::SkipPermissions;
        self.permissions_step.picked = level.filter(|_| !unconfirmed);
        self.screen = saved.screen;
        match saved.screen {
            Screen::SettingUp => {
                if let Some(index) = self.picked.iter().position(|id| id == &saved.setup_agent) {
                    self.setup.agent_id = saved.setup_agent;
                    self.setup.waiting = self.picked[index + 1..].to_vec();
                    self.setup.phase = Phase::Paused;
                } else {
                    self.screen = Screen::Pick;
                }
            }
            Screen::SignIn => {
                self.enter_sign_in(cx);
                self.sign_in.auto_started = true;
            }
            Screen::Integrations => {
                self.mount_permissions_step();
                self.permissions_step.notice_open = saved.review_level || unconfirmed;
                self.integrations.sheet_open = self.macos_permissions
                    && saved.permissions_open
                    && !self.permissions_step.notice_open;
                self.integrations.advance_on_grant = self.integrations.sheet_open;
                self.enter_integrations(cx);
            }
            Screen::Migrate => self.enter_migrate(cx),
            _ => {}
        }
    }
}
