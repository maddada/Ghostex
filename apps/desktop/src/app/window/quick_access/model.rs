//! The Quick Access wire snapshot, the Rust half of packages/shared/native-quick-access.ts (deleted 2026-10-01).
//! Every field is already resolved for display: the controller owns filtering, sorting, grouping and
//! formatting, and this window only paints what arrives here.
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum QuickAccessTabId {
    #[default]
    All,
    RecentSessions,
    RecentProjects,
    Files,
    /// Live pages.
    Pages,
    Inbox,
    Commands,
    Settings,
    SavedPrompts,
}

impl QuickAccessTabId {
    pub(crate) fn modal_kind(self) -> crate::GpuiAppModalKind {
        match self {
            // The kinds without a window kind of their own share the search's.
            Self::All | Self::Pages | Self::Inbox | Self::Settings => {
                crate::GpuiAppModalKind::QuickAccess
            }
            Self::Commands => crate::GpuiAppModalKind::CommandPalette,
            Self::RecentProjects => crate::GpuiAppModalKind::RecentProjects,
            Self::RecentSessions => crate::GpuiAppModalKind::PreviousSessions,
            Self::SavedPrompts => crate::GpuiAppModalKind::StashedPrompts,
            Self::Files => crate::GpuiAppModalKind::QuickAccessFiles,
        }
    }

    pub(crate) fn wire_name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Inbox => "inbox",
            Self::Settings => "settings",
            Self::Commands => "commands",
            Self::RecentProjects => "recentProjects",
            Self::RecentSessions => "recentSessions",
            Self::SavedPrompts => "savedPrompts",
            Self::Files => "files",
            Self::Pages => "pages",
        }
    }

    pub(crate) fn from_wire_name(name: &str) -> Option<Self> {
        [
            Self::All,
            Self::RecentSessions,
            Self::Pages,
            Self::RecentProjects,
            Self::Files,
            Self::Inbox,
            Self::Commands,
            Self::Settings,
            Self::SavedPrompts,
        ]
        .into_iter()
        .find(|tab| tab.wire_name() == name)
    }

    pub(crate) fn from_modal_kind(kind: crate::GpuiAppModalKind) -> Option<Self> {
        match kind {
            crate::GpuiAppModalKind::QuickAccess => Some(Self::All),
            crate::GpuiAppModalKind::CommandPalette => Some(Self::Commands),
            crate::GpuiAppModalKind::RecentProjects => Some(Self::RecentProjects),
            crate::GpuiAppModalKind::PreviousSessions => Some(Self::RecentSessions),
            crate::GpuiAppModalKind::StashedPrompts => Some(Self::SavedPrompts),
            crate::GpuiAppModalKind::QuickAccessFiles => Some(Self::Files),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessTab {
    pub(crate) id: QuickAccessTabId,
    pub(crate) label: String,
    pub(crate) hotkey: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum QuickAccessIcon {
    Asset {
        name: String,
        #[serde(default)]
        color: Option<String>,
    },
    Image {
        url: String,
    },
    /// A project's chosen letter or icon (gx_store/quick_access_data.rs `gx_store_draw_chosen_tiles`).
    #[serde(skip)]
    Tile {
        tile: ghostex_gx_protocol::ProjectIconTile,
    },
    #[default]
    None,
}

/// The message a row was found by: whose, the one-line snippet, and the search words in it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct QuickAccessChatMatch {
    pub(crate) who: String,
    pub(crate) text: String,
    pub(crate) highlights: Vec<[usize; 2]>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum QuickAccessRow {
    #[serde(rename_all = "camelCase")]
    Command {
        key: String,
        title: String,
        #[serde(default)]
        icon: QuickAccessIcon,
        #[serde(default)]
        hotkey: String,
        /// Reads "Are you sure?" after its first press (gx-core confirm_in_place.rs).
        #[serde(default)]
        armed: bool,
    },
    #[serde(rename_all = "camelCase")]
    Project {
        key: String,
        title: String,
        #[serde(default)]
        icon: QuickAccessIcon,
        #[serde(default)]
        tooltip: String,
        #[serde(default)]
        session_count: u64,
        #[serde(default)]
        is_open: bool,
        #[serde(default)]
        is_hidden: bool,
    },
    #[serde(rename_all = "camelCase")]
    Session {
        key: String,
        title: String,
        #[serde(default)]
        icon: QuickAccessIcon,
        #[serde(default)]
        project_label: String,
        #[serde(default)]
        computer_icon: QuickAccessIcon,
        #[serde(default)]
        computer_letters: String,
        #[serde(default)]
        file_size: String,
        #[serde(default)]
        file_size_loading: bool,
        #[serde(default)]
        time: String,
        #[serde(default)]
        in_sidebar: bool,
        #[serde(default)]
        sleeping: bool,
        #[serde(default)]
        can_activate: bool,
    },
    #[serde(rename_all = "camelCase")]
    Prompt {
        key: String,
        title: String,
        #[serde(default)]
        tooltip: String,
        #[serde(default)]
        project_name: String,
        #[serde(default)]
        project_icon: QuickAccessIcon,
        #[serde(default)]
        session_title: String,
        #[serde(default)]
        tags: Vec<QuickAccessPromptChip>,
        #[serde(default)]
        time: String,
        #[serde(default)]
        is_favorite: bool,
    },
    #[serde(rename_all = "camelCase")]
    File {
        key: String,
        title: String,
        #[serde(default)]
        folder: String,
        #[serde(default)]
        icon: QuickAccessIcon,
        #[serde(default)]
        tooltip: String,
    },
    /// A search result of any kind (gx-core quick_access/search_rows.rs).
    #[serde(rename_all = "camelCase")]
    Found {
        key: String,
        title: String,
        /// Where the search words are in `title` (byte ranges).
        #[serde(default)]
        title_highlights: Vec<[usize; 2]>,
        #[serde(default)]
        detail: String,
        #[serde(default)]
        icon: QuickAccessIcon,
        /// The time, or a command's hotkey.
        #[serde(default)]
        trailing: String,
        #[serde(default)]
        trailing_is_key: bool,
        #[serde(default)]
        armed: bool,
        #[serde(default)]
        can_activate: bool,
        /// The message that holds the words, on a second line.
        #[serde(default)]
        chat_match: Option<QuickAccessChatMatch>,
        /// A Live page, whose small picture stands where the icon does.
        #[serde(default)]
        picture: Option<QuickAccessPicture>,
    },
}

impl QuickAccessRow {
    pub(crate) fn key(&self) -> &str {
        match self {
            Self::Command { key, .. }
            | Self::Project { key, .. }
            | Self::Session { key, .. }
            | Self::Prompt { key, .. }
            | Self::File { key, .. }
            | Self::Found { key, .. } => key,
        }
    }

    /// Rows that Enter or a click cannot activate keep their hover fill but do nothing.
    pub(crate) fn is_activatable(&self) -> bool {
        match self {
            Self::Session { can_activate, .. } | Self::Found { can_activate, .. } => *can_activate,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessPicture {
    pub(crate) page_id: String,
    /// Empty for this computer.
    #[serde(default)]
    pub(crate) machine_id: String,
    /// The page has a video on it.
    #[serde(default)]
    pub(crate) video: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessPromptChip {
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) color: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessGroup {
    #[serde(default)]
    pub(crate) heading: String,
    #[serde(default)]
    pub(crate) separated: bool,
    /// How many more there are, and the kind that lists them all.
    #[serde(default)]
    pub(crate) more: u64,
    #[serde(default)]
    pub(crate) more_tab: String,
    pub(crate) rows: Vec<QuickAccessRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessOption {
    pub(crate) value: String,
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) count: Option<usize>,
    #[serde(default)]
    pub(crate) detail: String,
    #[serde(default)]
    pub(crate) color: String,
    #[serde(default)]
    pub(crate) icon: QuickAccessIcon,
    #[serde(default)]
    pub(crate) disabled: bool,
    #[serde(default)]
    pub(crate) selected: bool,
    #[serde(default)]
    pub(crate) separated: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessSelect {
    #[serde(default)]
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) count: Option<usize>,
    #[serde(default)]
    pub(crate) detail: String,
    #[serde(default)]
    pub(crate) color: String,
    #[serde(default)]
    pub(crate) options: Vec<QuickAccessOption>,
    #[serde(default)]
    pub(crate) searchable: bool,
    #[serde(default)]
    pub(crate) search_placeholder: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessSegment {
    pub(crate) value: String,
    pub(crate) label: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum QuickAccessToolbar {
    #[default]
    None,
    #[serde(rename_all = "camelCase")]
    Sessions {
        scope: String,
        scopes: Vec<QuickAccessSegment>,
        #[serde(default)]
        scope_hotkey: String,
        #[serde(default)]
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

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessPromptEditor {
    pub(crate) heading: String,
    #[serde(default)]
    pub(crate) content: String,
    pub(crate) projects: QuickAccessSelect,
    pub(crate) tags: QuickAccessSelect,
    #[serde(default)]
    pub(crate) is_favorite: bool,
    #[serde(default)]
    pub(crate) error: String,
    #[serde(default)]
    pub(crate) saving: bool,
    pub(crate) submit_label: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessTagComposer {
    #[serde(default)]
    pub(crate) name: String,
    pub(crate) color: String,
    pub(crate) colors: Vec<String>,
    #[serde(default)]
    pub(crate) error: String,
    pub(crate) anchor: String,
}

/// The messages of the selected chat (gx-core quick_access/preview.rs).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct QuickAccessPreview {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) loading: bool,
    pub(crate) note: String,
    pub(crate) earlier: bool,
    pub(crate) later: bool,
    pub(crate) messages: Vec<QuickAccessPreviewMessage>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct QuickAccessPreviewMessage {
    pub(crate) who: String,
    pub(crate) user: bool,
    pub(crate) text: String,
    pub(crate) highlights: Vec<[usize; 2]>,
    pub(crate) time: String,
    pub(crate) found: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessSnapshot {
    pub(crate) version: u32,
    pub(crate) tab: QuickAccessTabId,
    pub(crate) tabs: Vec<QuickAccessTab>,
    #[serde(default)]
    pub(crate) placeholder: String,
    #[serde(default)]
    pub(crate) query: String,
    #[serde(default)]
    pub(crate) query_revision: u64,
    #[serde(default)]
    pub(crate) loading: bool,
    #[serde(default)]
    pub(crate) loading_label: String,
    #[serde(default)]
    pub(crate) empty: String,
    #[serde(default)]
    pub(crate) groups: Vec<QuickAccessGroup>,
    #[serde(default)]
    pub(crate) selected_key: String,
    #[serde(default)]
    pub(crate) selection_seq: u64,
    #[serde(default)]
    pub(crate) toolbar: QuickAccessToolbar,
    #[serde(default)]
    pub(crate) primary_action: String,
    #[serde(default)]
    pub(crate) action_hotkeys: Vec<String>,
    #[serde(default)]
    pub(crate) notices: Vec<String>,
    /// Lines under the results.
    #[serde(default)]
    pub(crate) notes: Vec<String>,
    #[serde(default)]
    pub(crate) preview: Option<QuickAccessPreview>,
    /// Space can show the selected row's chat at the right.
    #[serde(default)]
    pub(crate) can_preview: bool,
    #[serde(default)]
    pub(crate) editor: Option<QuickAccessPromptEditor>,
    #[serde(default)]
    pub(crate) tag_composer: Option<QuickAccessTagComposer>,
}

impl QuickAccessSnapshot {
    pub(crate) fn rows(&self) -> impl Iterator<Item = &QuickAccessRow> {
        self.groups.iter().flat_map(|group| group.rows.iter())
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuickAccessMenuItem {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) icon: QuickAccessIcon,
    #[serde(default)]
    pub(crate) hotkey: String,
    #[serde(default)]
    pub(crate) danger: bool,
    /// Asks "Are you sure?" in its own place before it runs (gx-core confirm_in_place.rs).
    #[serde(default)]
    pub(crate) confirm: bool,
    /// It was pressed by its key, so the menu opens with it asking.
    #[serde(default)]
    pub(crate) asking: bool,
    #[serde(default)]
    pub(crate) disabled: bool,
    #[serde(default)]
    pub(crate) separator: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum QuickAccessUpdate {
    Snapshot(QuickAccessSnapshot),
    #[serde(rename_all = "camelCase")]
    Menu {
        items: Vec<QuickAccessMenuItem>,
    },
    Close,
}
