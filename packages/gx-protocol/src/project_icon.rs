//! The icon a user gives a project, as its stored `identityIcon` says it.
//!
//! CDXC:Icons 2026-12-25 DECISION:
//! User (Q151 A, Q152 A on the page "Project icons for the sidebar Classic and Flow share"): a project's name and icon are changed in one window, Edit Project, with Automatic (the logo Ghostex finds), Letter, Icon (the 59 icons of Edit Space, in its colours) and Picture. An icon is set once per project; Classic, Flow and the phone all show it.
//!
//! CDXC:Icons 2026-12-25 WHY:
//! Whatever is chosen, `iconDataUrl` holds a small PNG of it, drawn by gxserver (server/src/project_icon/chosen.rs): phones from 11.2.1 and older desktops read only that, and so do this version's surfaces that draw no tile of their own (the breadcrumb, Quick Access, menus). `icon` says how it was made, so the sidebar draws a letter or an icon on the theme's own glass instead of that PNG. No `iconDataUrl` and no `icon` is Automatic.

use serde_json::Value;

/// The icon ids a project may take: the Space editor's (`SPACE_EDITOR_ICONS`), then the ones Gx Air's
/// Name and face window offers beside them. A client that does not know an id shows the letter.
pub const PROJECT_ICON_IDS: &[&str] = &[
    "playerPlay",
    "api",
    "archive",
    "bell",
    "bolt",
    "book",
    "brain",
    "braces",
    "brandDocker",
    "brandGithub",
    "brandPython",
    "brandReact",
    "brandVscode",
    "bug",
    "chartBar",
    "cloud",
    "checklist",
    "clock",
    "code",
    "command",
    "cpu",
    "database",
    "deviceDesktop",
    "deviceLaptop",
    "download",
    "fileCode",
    "fileDiff",
    "fileSearch",
    "fileText",
    "flask",
    "folder",
    "folderOpen",
    "gitBranch",
    "gitCommit",
    "gitMerge",
    "gitPullRequest",
    "key",
    "layoutDashboard",
    "link",
    "lock",
    "messageCircle",
    "package",
    "pencilCode",
    "refresh",
    "robot",
    "route",
    "rocket",
    "search",
    "server",
    "settings",
    "shieldSearch",
    "sparkles",
    "stack",
    "terminal",
    "testPipe",
    "tool",
    "upload",
    "wand",
    "world",
    "buildingStore",
    "leaf",
    "map",
    "receipt",
    "camera",
    "shoppingCart",
    "music",
    "home",
    "star",
];

/// A letter or an icon chosen for a project, drawn on the default glass tile.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProjectIconTile {
    /// The chosen icon's id; `None` is the first letter of the project's name.
    pub icon: Option<String>,
    /// `#rrggbb`; `None` is the sidebar's own letter colour.
    pub color: Option<String>,
    /// The letter of another name than the row's own: a worktree shows its project's. Never stored.
    pub letter: Option<String>,
}

impl ProjectIconTile {
    /// The tile a stored `identityIcon` asks for; `None` for a picture, for Automatic and for a
    /// newer version's kind, which all draw what `iconDataUrl` or the project's folder has.
    pub fn read(identity_icon: &Value) -> Option<Self> {
        Self::from_icon(identity_icon.get("icon")?)
    }

    /// The same from the `icon` inside it, as a sidebar row or a summary carries it.
    pub fn from_icon(icon: &Value) -> Option<Self> {
        let id = match icon.get("kind")?.as_str()? {
            "letter" => None,
            "tabler" => Some(project_icon_id(icon.get("icon")?.as_str()?)?.to_string()),
            _ => return None,
        };
        Some(Self {
            icon: id,
            color: icon
                .get("color")
                .and_then(Value::as_str)
                .and_then(project_icon_color),
            letter: icon
                .get("letter")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }

    /// The letter it draws on the row of `name`.
    pub fn letter_for(&self, name: &str) -> String {
        self.letter.clone().unwrap_or_else(|| project_letter(name))
    }

    /// What [`Self::from_icon`] reads.
    pub fn to_icon(&self) -> Value {
        let kind = match self.icon {
            Some(_) => "tabler",
            None => "letter",
        };
        serde_json::json!({ "kind": kind, "icon": self.icon, "color": self.color, "letter": self.letter })
    }
}

/// The colour of a project's ghost in Gx Air, from its stored `identityIcon`; it stays when the icon
/// changes, and Gx Max's icons never take it.
pub fn project_ghost_color(identity_icon: &Value) -> Option<String> {
    project_icon_color(identity_icon.get("ghostColor")?.as_str()?)
}

/// `id` when it is one of [`PROJECT_ICON_IDS`].
pub fn project_icon_id(id: &str) -> Option<&'static str> {
    PROJECT_ICON_IDS.iter().copied().find(|known| *known == id)
}

/// `value` as a storable `#rrggbb` colour.
pub fn project_icon_color(value: &str) -> Option<String> {
    let value = value.trim();
    (value.len() == 7
        && value.starts_with('#')
        && value.bytes().skip(1).all(|byte| byte.is_ascii_hexdigit()))
    .then(|| value.to_ascii_lowercase())
}

/// The letter a project without a picture shows.
pub fn project_letter(name: &str) -> String {
    name.trim().chars().next().map_or_else(
        || "?".to_owned(),
        |letter| letter.to_uppercase().to_string(),
    )
}
