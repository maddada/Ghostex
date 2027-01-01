//! The Storage extension's wire contracts: gxserver ↔ the `ghostex-storage` disk scanner it
//! downloads on Install, and the desktop ↔ gxserver `/api/storage*` calls (also relayed to the
//! owner's other computers).
//!
//! The scanner is a one-shot program: gxserver runs `ghostex-storage <verb>`, writes one request
//! JSON line on stdin, and reads newline-delimited [`HelperLine`]s on stdout until a `result` or
//! `error` line. It holds disktree's scanner, classifier and removal rules
//! (https://github.com/tobi/disktree, MIT), so the app download carries none of that code.
//!
//! SEE-ALSO: server/storage-scan (the scanner), server/src/storage_extension (gxserver's side),
//! apps/desktop/src/app/native_storage (the Storage page), .github/workflows/release-gpui-storage.yml.

use serde::{Deserialize, Serialize};

/// The component's name in the sealed on-demand manifest, the component store and the gate's
/// `installExtensionComponent` target.
pub const STORAGE_COMPONENT: &str = "storage";
/// The scanner executable's name (with `.exe` on Windows).
pub const STORAGE_HELPER_BINARY: &str = "ghostex-storage";
/// Bumped when this contract changes incompatibly; gxserver doesn't run a scanner that speaks
/// another version (the owner updates it in Settings › Updates).
pub const STORAGE_PROTOCOL_VERSION: u32 = 1;

// ---------------------------------------------------------------------------------------------
// gxserver ↔ scanner
// ---------------------------------------------------------------------------------------------

/// `ghostex-storage scan`: measure `root` and send back a tree cut to `depth` levels and the
/// `max_children` largest children per folder (the rest folded into `more_*`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRequest {
    pub protocol: u32,
    pub root: String,
    /// The scanner's cache folder (inside the component's data folder; removed on uninstall).
    pub cache_dir: String,
    pub depth: u8,
    pub max_children: u32,
    /// Skip the cache and walk again.
    #[serde(default)]
    pub fresh: bool,
}

/// `ghostex-storage sizes`: the disk usage of each path (a worktree, a build folder), from the
/// same cache.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SizesRequest {
    pub protocol: u32,
    pub cache_dir: String,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RemovalMode {
    /// `rm -rf` semantics, under disktree's refusal rules.
    #[default]
    Permanent,
    /// The system Trash (macOS Finder's, the XDG trash, the Recycle Bin).
    Trash,
}

/// `ghostex-storage remove`: remove `paths`, each under `root`, by disktree's rules (never the
/// root, home, a mount point, a system tree; links are unlinked, never followed).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveRequest {
    pub protocol: u32,
    pub root: String,
    pub paths: Vec<String>,
    #[serde(default)]
    pub mode: RemovalMode,
}

/// One stdout line from the scanner.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HelperLine {
    Progress(ScanProgress),
    Result(HelperResult),
    Error { message: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HelperResult {
    Scan(ScanResult),
    Sizes(SizesResult),
    Remove(RemoveResult),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub unreadable: u64,
    /// A recently measured folder, for the progress line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    /// Where the volume is mounted (`/`, `C:\`).
    pub mount: String,
    pub total_bytes: u64,
    /// Free now.
    pub free_bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanNode {
    pub name: String,
    /// Disk usage (allocated blocks), hardlinks counted once.
    pub bytes: u64,
    pub files: u64,
    pub is_dir: bool,
    /// disktree's kind of data: `code`, `agentScratch`, `toolchain`, `synced`, `git`, `media`,
    /// `documents`, `cache`, or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Why the space can be won back (`cache`, `buildOutput`, `packageStore`, `syncHistory`…),
    /// or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reclaim: Option<String>,
    /// Last write, Unix milliseconds.
    #[serde(default)]
    pub modified_ms: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ScanNode>,
    /// The children left out by `max_children` or `depth`, folded together.
    #[serde(default)]
    pub more_bytes: u64,
    #[serde(default)]
    pub more_count: u32,
}

/// A large thing that could plausibly go (disktree's "Worth a look").
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub path: String,
    pub bytes: u64,
    /// One short line: "build cache · makes again".
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub root: String,
    pub scanned_at_ms: i64,
    pub elapsed_ms: u64,
    pub files: u64,
    pub dirs: u64,
    pub unreadable: u64,
    pub volume: VolumeInfo,
    pub tree: ScanNode,
    #[serde(default)]
    pub worth_a_look: Vec<Finding>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PathSize {
    pub path: String,
    pub bytes: u64,
    /// Last write anywhere inside, Unix milliseconds.
    #[serde(default)]
    pub modified_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SizesResult {
    pub sizes: Vec<PathSize>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RefusedPath {
    pub path: String,
    /// Plain words: "holds your home folder", "3 commits not pushed anywhere".
    pub reason: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoveResult {
    pub removed: Vec<PathSize>,
    pub refused: Vec<RefusedPath>,
    pub failed: Vec<RefusedPath>,
    /// The change in the volume's free space, measured before and after.
    pub freed_bytes: i64,
}

// ---------------------------------------------------------------------------------------------
// desktop ↔ gxserver (`/api/storage*`, relayed to other computers through
// `/api/computers/<serverId>/relay/...`)
// ---------------------------------------------------------------------------------------------

/// `/api/storageState` → this computer's Storage state.
pub const STORAGE_STATE_ENDPOINT: &str = "/api/storageState";
/// `/api/storageScan` `{ root?, fresh? }` → [`StorageScanReply`]. Starts a scan or joins the one
/// running; the caller polls the same call until `result` is there.
pub const STORAGE_SCAN_ENDPOINT: &str = "/api/storageScan";
/// `/api/storageGhostexSpace` `{ refresh?, livePages? }` → [`GhostexSpace`].
pub const STORAGE_GHOSTEX_SPACE_ENDPOINT: &str = "/api/storageGhostexSpace";
/// `/api/storageRemove` [`StorageRemoveRequest`] → [`RemoveResult`].
pub const STORAGE_REMOVE_ENDPOINT: &str = "/api/storageRemove";
/// `/api/storageCleanUp` [`CleanUpRequest`] → [`CleanUpReply`]: Settings' Clean up now, with
/// `dryRun` for its preview.
pub const STORAGE_CLEAN_UP_ENDPOINT: &str = "/api/storageCleanUp";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StorageState {
    /// The scanner is installed on this computer.
    pub installed: bool,
    /// This app has a scanner it can install (a sealed one, or a development build).
    pub installable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// `idle`, `downloading`, `installing`, `removing`, `failed`.
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_detail: Option<String>,
    /// The folder a scan starts at: the user's home.
    pub home: String,
    /// The disk the home is on, read without the scanner.
    pub volume: VolumeInfo,
    /// `darwin`, `linux`, `windows`.
    pub platform: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StorageScanReply {
    /// `scanning`, `done`, `failed`, `notInstalled`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<ScanProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ScanResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a Ghostex space item is, which decides how it may go.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SpaceKind {
    /// A worktree Ghostex made whose branch is merged and which holds nothing uncommitted or
    /// unpushed.
    #[default]
    MergedWorktree,
    /// A worktree Ghostex made, idle past the limit; its unsaved work is first saved as one
    /// commit on a hidden ref (`refs/ghostex/kept/<name>`).
    IdleWorktree,
    /// A worktree that holds work or is in use: listed, never removed.
    KeptWorktree,
    /// target, node_modules, dist, .next inside an idle worktree.
    BuildOutput,
    /// Test servers, preview builds and old component versions agents left behind.
    TestCopy,
    /// Temp folders of chats that ended.
    AgentTemp,
    /// One project's Live pages and their recordings. They do not come back once deleted. Sent only
    /// to an app that asked for them (`livePages`): an older one can't read this kind.
    LivePages,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpaceItem {
    /// The folder, or for Live pages a name of their own (`live-pages:<projectId>`).
    pub path: String,
    pub title: String,
    /// One short line: "merged · nothing unpushed", "3 commits not pushed".
    pub detail: String,
    pub kind: SpaceKind,
    pub bytes: u64,
    pub last_used_ms: i64,
    /// Whether it may be removed now; when not, `detail` says why.
    pub removable: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpaceGroup {
    /// `worktrees`, `buildOutput`, `testCopies`, `agentTemp`, `livePages`.
    pub id: String,
    pub title: String,
    pub bytes: u64,
    pub items: Vec<SpaceItem>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GhostexSpace {
    pub groups: Vec<SpaceGroup>,
    /// Sizes come from the scanner; without it they are 0 and this is false.
    pub sized: bool,
    pub measured_at_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StorageRemoveRequest {
    /// What the map marked (any folder under the scan root) or Ghostex space items.
    pub paths: Vec<String>,
    /// The scan root the marks were made under; Ghostex space items pass none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(default)]
    pub mode: RemovalMode,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CleanUpRequest {
    /// Group ids to clean; empty means every cleanup that is switched on.
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CleanUpReply {
    /// For a dry run, what would go; otherwise what went.
    pub items: Vec<SpaceItem>,
    pub refused: Vec<RefusedPath>,
    pub freed_bytes: i64,
}
