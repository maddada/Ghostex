//! What the Quick Access window paints: the snapshot, a row's actions menu, and the close request.
//! Field names and shapes are packages/shared/native-quick-access.ts (deleted 2026-10-01), so the window's reader
//! (apps/desktop/src/app/window/quick_access/model.rs) takes these unchanged.

use serde::Serialize;

/// A row glyph: a bundled `titlebar/<name>.svg`, a data URL, or an empty slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QuickAccessIcon {
    Asset {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    Image {
        url: String,
    },
    None,
}

impl QuickAccessIcon {
    /// `assetIcon(name, color)`: the color key is absent, not empty, when there is none.
    pub(crate) fn asset(name: &str, color: Option<&str>) -> Self {
        Self::Asset {
            name: name.to_string(),
            color: color.filter(|color| !color.is_empty()).map(str::to_string),
        }
    }

    /// `imageIcon(url)`: nothing for an empty or missing URL.
    pub(crate) fn image(url: Option<&str>) -> Option<Self> {
        url.filter(|url| !url.is_empty()).map(|url| Self::Image {
            url: url.to_string(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessTab {
    pub id: &'static str,
    pub label: &'static str,
    pub hotkey: String,
}

/// A session row's matched chat words: whose they are (`You`, or the agent's name), a one-line
/// snippet that starts near the match, and where the search words are in it (byte ranges).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessChatMatch {
    pub who: String,
    pub text: String,
    pub highlights: Vec<[usize; 2]>,
}

/// The small picture of a Live page, which the window asks its computer for (`""` is this one).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessPicture {
    pub page_id: String,
    pub machine_id: String,
    /// The page shows a video: a play sign on the picture.
    pub video: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QuickAccessRow {
    #[serde(rename_all = "camelCase")]
    Command {
        key: String,
        title: String,
        icon: QuickAccessIcon,
        hotkey: String,
        /// The row took its first press and reads "Are you sure?" (crate::confirm_in_place).
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        armed: bool,
    },
    #[serde(rename_all = "camelCase")]
    Project {
        key: String,
        title: String,
        icon: QuickAccessIcon,
        tooltip: String,
        session_count: u64,
        is_open: bool,
        is_hidden: bool,
    },
    #[serde(rename_all = "camelCase")]
    Session {
        key: String,
        title: String,
        icon: QuickAccessIcon,
        project_label: String,
        /// The icon of the computer `project_label` names, while History lists a project's copies
        /// on several computers; `None` otherwise.
        computer_icon: QuickAccessIcon,
        /// The letters on `computer_icon`, empty when none.
        computer_letters: String,
        file_size: String,
        file_size_loading: bool,
        time: String,
        in_sidebar: bool,
        sleeping: bool,
        can_activate: bool,
    },
    #[serde(rename_all = "camelCase")]
    Prompt {
        key: String,
        title: String,
        tooltip: String,
        project_name: String,
        project_icon: QuickAccessIcon,
        session_title: String,
        tags: Vec<QuickAccessPromptChip>,
        time: String,
        is_favorite: bool,
    },
    #[serde(rename_all = "camelCase")]
    File {
        key: String,
        /// The file name.
        title: String,
        /// The folder it is in, relative to the project; empty at the root.
        folder: String,
        icon: QuickAccessIcon,
        /// The project-relative path.
        tooltip: String,
    },
    /// A search result of any kind (search_rows.rs).
    #[serde(rename_all = "camelCase")]
    Found {
        key: String,
        title: String,
        /// Where the typed words are in `title`, as byte ranges.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        title_highlights: Vec<[usize; 2]>,
        /// What it is or where it is from: a chat's project, a setting's page.
        detail: String,
        icon: QuickAccessIcon,
        /// The time, or a command's hotkey, at the right end.
        trailing: String,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        trailing_is_key: bool,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        armed: bool,
        can_activate: bool,
        /// The message, or the words of a Live page, that hold what was typed, as a second line.
        #[serde(skip_serializing_if = "Option::is_none")]
        chat_match: Option<QuickAccessChatMatch>,
        /// Drawn in place of `icon` once it is there.
        #[serde(skip_serializing_if = "Option::is_none")]
        picture: Option<QuickAccessPicture>,
    },
}

impl QuickAccessRow {
    pub fn key(&self) -> &str {
        match self {
            Self::Command { key, .. }
            | Self::Project { key, .. }
            | Self::Session { key, .. }
            | Self::Prompt { key, .. }
            | Self::File { key, .. }
            | Self::Found { key, .. } => key,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QuickAccessPromptChip {
    pub label: String,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessGroup {
    pub key: String,
    pub heading: String,
    pub separated: bool,
    /// How many more there are than the rows shown, and the kind that lists them all.
    pub more: u64,
    pub more_tab: &'static str,
    pub rows: Vec<QuickAccessRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessOption {
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    pub detail: String,
    pub color: String,
    pub icon: QuickAccessIcon,
    pub disabled: bool,
    pub selected: bool,
    pub separated: bool,
}

impl QuickAccessOption {
    /// An option with the defaults every picker in this module uses.
    pub(crate) fn plain(value: &str, label: &str, selected: bool) -> Self {
        Self {
            value: value.to_string(),
            label: label.to_string(),
            count: None,
            detail: String::new(),
            color: String::new(),
            icon: QuickAccessIcon::None,
            disabled: false,
            selected,
            separated: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessSelect {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    pub detail: String,
    pub color: String,
    pub options: Vec<QuickAccessOption>,
    pub searchable: bool,
    pub search_placeholder: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct QuickAccessSegment {
    pub value: &'static str,
    pub label: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QuickAccessToolbar {
    None,
    #[serde(rename_all = "camelCase")]
    Sessions {
        scope: String,
        scopes: Vec<QuickAccessSegment>,
        scope_hotkey: String,
        tag_filter_active: bool,
        tags: QuickAccessSelect,
        projects: QuickAccessSelect,
    },
    #[serde(rename_all = "camelCase")]
    Prompts {
        view: String,
        views: Vec<QuickAccessSegment>,
        projects: QuickAccessSelect,
        tags: QuickAccessSelect,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessPromptEditor {
    pub heading: String,
    pub content: String,
    pub projects: QuickAccessSelect,
    pub tags: QuickAccessSelect,
    pub is_favorite: bool,
    pub error: String,
    pub saving: bool,
    pub submit_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessTagComposer {
    pub name: String,
    pub color: String,
    pub colors: Vec<String>,
    pub error: String,
    pub anchor: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessSnapshot {
    pub kind: &'static str,
    pub version: u32,
    pub revision: u64,
    pub tab: &'static str,
    pub tabs: Vec<QuickAccessTab>,
    pub placeholder: &'static str,
    pub query: String,
    pub query_revision: u64,
    pub loading: bool,
    pub loading_label: String,
    pub empty: String,
    pub groups: Vec<QuickAccessGroup>,
    pub selected_key: String,
    pub selection_seq: u64,
    pub toolbar: QuickAccessToolbar,
    pub primary_action: String,
    pub action_hotkeys: Vec<String>,
    pub hint: String,
    /// Short lines over the list, such as "<computer> is offline" for a computer History could
    /// not read.
    pub notices: Vec<String>,
    /// Lines under the results, such as "<computer> needs a newer Ghostex before its
    /// messages can be searched."
    pub notes: Vec<String>,
    /// The messages of the selected chat, while the preview is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<QuickAccessPreview>,
    /// Space on the selected row turns the preview on.
    pub can_preview: bool,
    pub editor: Option<QuickAccessPromptEditor>,
    pub tag_composer: Option<QuickAccessTagComposer>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessPreview {
    /// The row it belongs to.
    pub key: String,
    pub title: String,
    pub detail: String,
    /// Nothing was read yet.
    pub loading: bool,
    /// Said in place of the messages when there are none.
    pub note: String,
    /// The chat goes on before and after these messages.
    pub earlier: bool,
    pub later: bool,
    pub messages: Vec<QuickAccessPreviewMessage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessPreviewMessage {
    pub who: String,
    pub user: bool,
    pub text: String,
    pub highlights: Vec<[usize; 2]>,
    pub time: String,
    /// The message the row was found by.
    pub found: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessMenuItem {
    pub id: String,
    pub label: String,
    pub icon: QuickAccessIcon,
    pub hotkey: String,
    pub danger: bool,
    /// Asks "Are you sure?" in its own place before it runs (crate::confirm_in_place): every
    /// `danger` row here acts at once (Delete Session, Delete, Close project, Remove project).
    pub confirm: bool,
    /// It was pressed by its key, so the menu opens with it asking.
    pub asking: bool,
    pub disabled: bool,
    pub separator: bool,
}

/// One message to the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickAccessUpdate {
    Snapshot(Box<QuickAccessSnapshot>),
    Menu(Vec<QuickAccessMenuItem>),
    Close,
}

impl QuickAccessUpdate {
    /// The JSON the window reads, exactly as `postNativeQuickAccessSnapshot` carried it.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Snapshot(snapshot) => serde_json::to_value(snapshot).unwrap_or_default(),
            Self::Menu(items) => {
                serde_json::json!({ "kind": "menu", "version": 1, "items": items })
            }
            Self::Close => serde_json::json!({ "kind": "close", "version": 1 }),
        }
    }
}
