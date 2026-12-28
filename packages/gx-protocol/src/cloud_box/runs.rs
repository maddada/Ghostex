//! `ghostex cloud run` and `look`: the params of the `run*` actions of `/api/cloudBoxes`. Their
//! results are read by the `ghostex` CLI alone (server/src/cloud_boxes/runs/endpoint.rs).

use serde::{Deserialize, Serialize};

use super::enums::CloudProviderId;

/// `runStart`: runs one command of the project `cwd` is in on a cloud box.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunStartParams {
    pub cwd: String,
    /// Shell text. With `look`, what starts the app (empty: the one that is open).
    #[serde(default)]
    pub command: String,
    /// Files and folders that come back, relative to `cwd`.
    #[serde(default, deserialize_with = "crate::de::lenient_strings")]
    pub get: Vec<String>,
    /// A second box beside the worktree's own (`main`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<CloudProviderId>,
    /// Keep the box as the project's starting point when the command worked.
    #[serde(default)]
    pub save: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_minutes: Option<u64>,
    /// Explicitly allow uploading uncommitted/untracked changes from the shared main checkout or
    /// uncommitted local security-boundary edits (SAF-1; defaults to `false`).
    #[serde(default)]
    pub include_dirty: bool,
    /// User-only confirmation that a matched security/advisory name (such as a public dependency
    /// bump naming a CVE/GHSA) is public work safe to upload (SAF-1; refused for agents).
    #[serde(default)]
    pub confirm_public: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<CloudRunLook>,
}

/// What `ghostex cloud look` opens and does on the box's screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `1600x1000`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// How long the app may take to open its window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_seconds: Option<u64>,
    /// In order: `click:10,20`, `type:hello`, `key:ctrl+s`, `shot:name` and the like.
    #[serde(default, deserialize_with = "crate::de::lenient_strings")]
    pub steps: Vec<String>,
}

/// `runStop`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunParams {
    pub run_id: String,
}

/// `runRead`: what is new since `offset` and `steps`, waiting up to `waitMs` for something.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunReadParams {
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// How many of Ghostex's own lines the caller has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
    /// Start this far from the end instead of at `offset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_bytes: Option<u64>,
}

/// `runs` and `runDrop` (the boxes of `cwd`'s worktree, or the one named).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunsParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

/// `runLimit`: reads the daily limit, or sets it. An agent raising it asks the owner.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunLimitParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    /// The caller means to raise it. Without this only a lower one is taken.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub raise: bool,
    /// Why, for the owner's card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// `runGuide`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunFolderParams {
    pub cwd: String,
}

/// `runProject`: the projects whose agents may use boxes; with `allowed`, changes `cwd`'s.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunProjectParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed: Option<bool>,
}

/// `runPurpose`: what the user added a service's key for, in their words.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRunPurposeParams {
    pub provider: CloudProviderId,
    pub purpose: String,
}
