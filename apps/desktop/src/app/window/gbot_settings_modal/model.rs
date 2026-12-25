//! What the GBot Settings window edits: the bot as `/api/gbots {op:"show"}` answered it, the
//! choices its controls offer, and the fields a Save sends.
use ghostex_settings_catalog::permission_level::PermissionLevel;
use serde_json::{Map, Value, json};

pub(crate) const GBOT_SETTINGS_MODAL_WIDTH: f32 = 880.0;
pub(crate) const GBOT_SETTINGS_MODAL_INITIAL_HEIGHT: f32 = 660.0;

/// A GBot's colours: gxserver's id and the hex it is drawn in.
/// SEE-ALSO: `COLORS` in server/src/gbots/record.rs (the ids gxserver accepts, CDXC:GBots 2026-11-08).
pub(crate) const GBOT_COLORS: [(&str, u32); 8] = [
    ("periwinkle", 0x9fb0ff),
    ("sky", 0x59d9ff),
    ("mint", 0x4ee6b8),
    ("gold", 0xf3cc5f),
    ("coral", 0xff8b6b),
    ("lavender", 0xd2a7ff),
    ("pink", 0xff9ee7),
    ("rose", 0xff5f73),
];

/// The icons the Look picker offers, each a file in apps/desktop/assets/titlebar/; `robot` (the
/// default every new bot gets) first.
pub(crate) const GBOT_ICONS: [&str; 16] = [
    "robot",
    "sparkles",
    "search",
    "pencil",
    "code",
    "bug",
    "rocket",
    "brain",
    "briefcase",
    "chart-bar",
    "bulb",
    "microscope",
    "book",
    "palette",
    "world",
    "shield-check",
];

/// The approval of a GBot that follows the computer's permission level (gxserver takes it in `edit`).
pub(crate) const GBOT_FOLLOW: &str = "follow";
pub(crate) const GBOT_FOLLOW_LABEL: &str = "Follow this computer";

/// The levels a GBot can have of its own, in gxserver's order, with their labels and the line under
/// the control. [`GBOT_FOLLOW`] comes before them ([`GbotSettingsRecord::approval_choices`]).
pub(crate) const GBOT_APPROVALS: [(&str, &str, &str); 4] = [
    (
        "ask",
        "Ask first",
        "It asks before anything that needs your approval.",
    ),
    (
        "edits",
        "Allow edits",
        "It edits files without asking and asks before anything else.",
    ),
    (
        "auto",
        "Autopilot",
        "For now this works like Allow edits: it edits files and asks before anything else.",
    ),
    (
        "full",
        "Full permissions",
        "The agent won't ask for permission before edits or commands. At your own risk. Only you can choose this.",
    ),
];

/// What a Codex GBot below Full permissions can't do, shown under the approval control while its level
/// is below it (server/src/gbots/session.rs `unattended_approval`).
pub(crate) const GBOT_CODEX_APPROVAL_NOTE: &str = "Below Full permissions (or Skip permissions), Codex's sandbox stops this GBot reaching Ghostex.";

/// The svg asset of a Ghostex icon name.
pub(crate) fn gbot_icon_path(icon: &str) -> String {
    let icon = if icon.trim().is_empty() {
        GBOT_ICONS[0]
    } else {
        icon.trim()
    };
    format!("titlebar/{icon}.svg")
}

/// The hex of colour `id`; the first colour for one gxserver does not know.
pub(crate) fn gbot_color_hex(id: &str) -> u32 {
    GBOT_COLORS
        .iter()
        .find(|(color, _)| *color == id)
        .map(|(_, hex)| *hex)
        .unwrap_or(GBOT_COLORS[0].1)
}

/// The editable part of a GBot as `show` answered it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GbotSettingsRecord {
    pub(crate) bot_id: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) soul: String,
    pub(crate) icon: String,
    pub(crate) color: String,
    pub(crate) agent_id: String,
    /// Empty for the agent's own default.
    pub(crate) model: String,
    /// One of [`GBOT_APPROVALS`], or [`GBOT_FOLLOW`].
    pub(crate) approval: String,
    /// What following the computer means right now ("Skip permissions"); `None` from a gxserver
    /// that can't follow it, which hides the choice.
    pub(crate) followed_level: Option<String>,
    /// Its chats run on another computer or a Cloud Box, whose own level they follow.
    pub(crate) runs_elsewhere: bool,
    pub(crate) department_id: Option<String>,
    /// Its department's name and whether it leads it (the Department tab changes them).
    pub(crate) department_name: Option<String>,
    pub(crate) is_lead: bool,
    /// Why SOUL.md no longer matches the saved instructions (gxserver's sentence).
    pub(crate) soul_drift_message: Option<String>,
    /// The voice it answers calls in; empty for the Voice agent's own (voice.rs).
    pub(crate) voice: String,
    /// What the voice picker offers (`show`'s `voiceChoices`; not saved).
    pub(crate) voice_choices: GbotVoiceChoices,
    /// Its face in the GBots space: `ghost:<expression>`, `emoji:<emoji>` or `picture`
    /// (server/src/gbots/look.rs); empty from a gxserver that predates faces, which hides the row.
    pub(crate) face: String,
    /// The picture as a data URL, when it has one.
    pub(crate) picture: Option<String>,
}

/// The ghost expressions a face can take (server/src/gbots/look.rs `GHOST_FACES`).
pub(crate) const GBOT_GHOST_FACES: [&str; 5] = ["eyes", "happy", "wink", "specs", "cheek"];

/// The emoji the Face row offers.
pub(crate) const GBOT_FACE_EMOJI: [&str; 12] = [
    "🤖", "🦊", "🐙", "🦉", "🐝", "🍜", "📈", "🧠", "🛠️", "🎨", "📚", "🌱",
];

/// The voices a GBot may answer calls in: the Voice agent provider's, and the one it uses when
/// none is picked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GbotVoiceChoices {
    pub(crate) provider_label: String,
    pub(crate) default_voice: String,
    pub(crate) voices: Vec<String>,
}

impl GbotVoiceChoices {
    fn from_show(choices: Option<&Value>) -> Self {
        let Some(choices) = choices else {
            return Self::default();
        };
        let provider = choices["provider"].as_str().unwrap_or("xai");
        Self {
            provider_label: choices["providerLabel"]
                .as_str()
                .unwrap_or("xAI")
                .to_string(),
            default_voice: choices["defaultVoice"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            voices: choices["voiceOptions"][provider]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        }
    }
}

impl GbotSettingsRecord {
    /// The record in a `show` answer's `bot`; `None` without a bot id.
    pub(crate) fn from_show(bot: &Value) -> Option<Self> {
        let text = |key: &str| {
            bot.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let optional = |key: &str| {
            bot.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let bot_id = text("botId");
        if bot_id.trim().is_empty() {
            return None;
        }
        Some(Self {
            bot_id,
            name: text("name"),
            title: text("title"),
            description: text("description"),
            soul: text("soul"),
            icon: optional("icon").unwrap_or_else(|| GBOT_ICONS[0].to_string()),
            color: optional("color").unwrap_or_else(|| GBOT_COLORS[0].0.to_string()),
            agent_id: text("agentId"),
            model: optional("model").unwrap_or_default(),
            approval: gbot_approval_of(bot),
            followed_level: optional("followedLevelLabel"),
            runs_elsewhere: optional("computer").is_some_and(|computer| computer != "this"),
            department_id: optional("departmentId"),
            department_name: optional("departmentName"),
            is_lead: bot.get("isLead").and_then(Value::as_bool) == Some(true),
            soul_drift_message: optional("soulDriftMessage"),
            voice: optional("voice").unwrap_or_default(),
            voice_choices: GbotVoiceChoices::from_show(bot.get("voiceChoices")),
            face: optional("face").unwrap_or_default(),
            picture: optional("picture"),
        })
    }

    /// The approval choices as `(id, label)`, following the computer first.
    pub(crate) fn approval_choices(&self) -> Vec<(&'static str, &'static str)> {
        self.followed_level
            .is_some()
            .then_some((GBOT_FOLLOW, GBOT_FOLLOW_LABEL))
            .into_iter()
            .chain(GBOT_APPROVALS.iter().map(|(id, label, _)| (*id, *label)))
            .collect()
    }

    /// The `edit` fields that differ from `before`, trimmed the way gxserver stores them; a model
    /// cleared back to the agent's default is sent as `null`.
    pub(crate) fn changes_from(&self, before: &Self) -> Map<String, Value> {
        let mut changes = Map::new();
        let mut text = |key: &str, now: &str, then: &str| {
            if now.trim() != then.trim() {
                changes.insert(key.to_string(), json!(now.trim()));
            }
        };
        text("name", &self.name, &before.name);
        text("title", &self.title, &before.title);
        text("description", &self.description, &before.description);
        text("soul", &self.soul, &before.soul);
        text("icon", &self.icon, &before.icon);
        text("color", &self.color, &before.color);
        text("agentId", &self.agent_id, &before.agent_id);
        text("approval", &self.approval, &before.approval);
        // Saved with `voiceSet`, not `edit` (gbot_settings_modal_lifecycle.rs).
        text("voice", &self.voice, &before.voice);
        // Saved with `setFace`, not `edit` (gbot_settings_modal_lifecycle.rs).
        if self.face != before.face || self.picture != before.picture {
            changes.insert("face".to_string(), json!(self.face));
            if self.face == "picture" && self.picture != before.picture {
                changes.insert("picture".to_string(), json!(self.picture));
            }
        }
        if self.model.trim() != before.model.trim() {
            let model = self.model.trim();
            changes.insert(
                "model".to_string(),
                if model.is_empty() {
                    Value::Null
                } else {
                    json!(model)
                },
            );
        }
        changes
    }
}

/// The approval of a GBot as `show` and `list` answer it: `approval` stays one of the four levels
/// for older apps, and `followsLevel` says it is the computer's (server/src/gbots/level.rs).
pub(crate) fn gbot_approval_of(bot: &Value) -> String {
    if bot["followsLevel"] == true {
        return GBOT_FOLLOW.to_string();
    }
    bot["approval"]
        .as_str()
        .map(str::trim)
        .filter(|approval| !approval.is_empty())
        .unwrap_or("ask")
        .to_string()
}

/// The rows of `/api/chief {op:"status"}` a GBot may run on: `gbotAgents` (every agent turned
/// on, CDXC:GBots 2026-11-30 in server/src/gbots/session.rs), or `agents` from a gxserver that
/// predates it (Chief of Staff's list, which was the GBots' list then).
fn gbot_agent_rows(status: Option<&Value>) -> Option<&Vec<Value>> {
    let status = status?;
    status["gbotAgents"]
        .as_array()
        .or_else(|| status["agents"].as_array())
}

/// The agents whose launch Ghostex can keep off the screen tools when Computer use is off
/// (server/src/agents/gbot_computer_use.rs: Claude Code and Codex).
pub(crate) fn gbot_screen_held_agents(status: Option<&Value>) -> Vec<String> {
    gbot_agent_rows(status)
        .map(|rows| {
            rows.iter()
                .filter(|row| matches!(row["family"].as_str(), Some("claude" | "codex")))
                .filter_map(|row| row["agentId"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The Codex agents among the GBot's choices (`GBOT_CODEX_APPROVAL_NOTE`).
pub(crate) fn gbot_codex_agents(status: Option<&Value>) -> Vec<String> {
    gbot_agent_rows(status)
        .map(|rows| {
            rows.iter()
                .filter(|row| row["family"].as_str() == Some("codex"))
                .filter_map(|row| row["agentId"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The agents that never ask before they act (Pi and OMP), so no level makes them ask.
pub(crate) fn gbot_never_asks_agents(status: Option<&Value>) -> Vec<String> {
    gbot_agent_rows(status)
        .map(|rows| {
            rows.iter()
                .filter(|row| matches!(row["family"].as_str(), Some("pi" | "omp")))
                .filter_map(|row| row["agentId"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The agents Ghostex can start without asking, so Full permissions does what it says: rows with
/// `skipsAsking` (server/src/chief/endpoint.rs), or Claude Code and Codex from a gxserver that
/// predates it.
pub(crate) fn gbot_skips_asking_agents(status: Option<&Value>) -> Vec<String> {
    gbot_agent_rows(status)
        .map(|rows| {
            rows.iter()
                .filter(|row| {
                    row["skipsAsking"].as_bool().unwrap_or_else(|| {
                        matches!(row["family"].as_str(), Some("claude" | "codex"))
                    })
                })
                .filter_map(|row| row["agentId"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The approval line under the control for a GBot on `agent` (named `agent_name`): what the level
/// does there. Allow edits is an accept-edits mode only Claude Code and Codex have (`edits_held`);
/// Full only stops an agent asking when Ghostex has a switch for it (`skips_asking`), and only
/// Codex at Full is kept out of the secret folders (server/src/agents/home_secret_folders.rs).
///
/// `followed` is the computer's level right now, for a GBot that follows it, and `elsewhere` says its
/// chats run on another computer.
pub(crate) fn gbot_approval_hint(
    approval: &str,
    followed: Option<&str>,
    elsewhere: bool,
    agent_name: &str,
    edits_held: bool,
    skips_asking: bool,
    codex: bool,
    never_asks: bool,
) -> String {
    let base = GBOT_APPROVALS
        .iter()
        .find(|(id, _, _)| *id == approval)
        .map(|(_, _, hint)| *hint)
        .unwrap_or(GBOT_APPROVALS[0].2);
    let mut lines = vec![match approval {
        GBOT_FOLLOW if elsewhere => {
            "Its chats run on another computer, so they start at that computer's own permission level.".to_string()
        }
        GBOT_FOLLOW => format!(
            "New chats start at this computer's permission level: {} now. Change it in Settings > Agent Permissions.",
            followed.unwrap_or("Ask for risky things")
        ),
        _ if never_asks => {
            format!("{agent_name} never asks before it acts, whichever level you pick.")
        }
        "edits" | "auto" if !edits_held => format!(
            "{agent_name} may still ask before edits: only Claude Code and Codex get an edit-without-asking mode from Ghostex."
        ),
        "full" if !skips_asking => format!(
            "Ghostex has no switch that stops {agent_name} asking, so it asks as its own settings say."
        ),
        _ => base.to_string(),
    }];
    if approval == "full" {
        lines.push(GBOT_SECRET_FOLDERS_NOTE.to_string());
    }
    let skips = approval == "full"
        || (approval == GBOT_FOLLOW && followed == Some(PermissionLevel::SkipPermissions.label()));
    if codex && !skips && !(approval == GBOT_FOLLOW && elsewhere) {
        lines.push(GBOT_CODEX_APPROVAL_NOTE.to_string());
    }
    lines.join("\n")
}

/// Which GBots Full permissions keeps out of the secret folders.
pub(crate) const GBOT_SECRET_FOLDERS_NOTE: &str =
    "Only Codex at Full permissions is kept out of your secret folders.";

/// What follows the name of a GBot's agent whose CLI is missing, in its picker.
pub(crate) const GBOT_AGENT_NOT_INSTALLED: &str = " (not installed)";

/// The agents a GBot may run on, as `(agentId, name)`: the installed rows of [`gbot_agent_rows`]
/// (the list gxserver checks a GBot's agent against), plus the bot's own agent when that list lacks
/// it, named "(not installed)" when its CLI is missing, so the picker always shows what the bot
/// runs on now.
pub(crate) fn gbot_agent_choices(status: Option<&Value>, current: &str) -> Vec<(String, String)> {
    let current = current.trim();
    let mut own: Option<(String, String)> = None;
    let mut agents: Vec<(String, String)> = Vec::new();
    for row in gbot_agent_rows(status).into_iter().flatten() {
        let Some(id) = row["agentId"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let name = row["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(id);
        if row["installed"] == false {
            if id == current {
                own = Some((id.to_string(), format!("{name}{GBOT_AGENT_NOT_INSTALLED}")));
            }
            continue;
        }
        agents.push((id.to_string(), name.to_string()));
    }
    if !current.is_empty() && !agents.iter().any(|(id, _)| id == current) {
        agents.insert(
            0,
            own.unwrap_or_else(|| (current.to_string(), current.to_string())),
        );
    }
    agents
}
