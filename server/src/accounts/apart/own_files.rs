//! Which copies of a conversation lie in the own history of an account kept apart.
//!
//! CDXC:AgentProviders 2026-12-30 WHY:
//! The account a chat is saved with says whose conversation it is only as long as nothing went wrong: an older Ghostex may have saved another one, and an account removed from Ghostex is in no list any more. So where a chat may move goes by the real file too, links resolved, for removed accounts as well.
//! SEE-ALSO: apart.rs (`Moves`), conversation_link.rs (`copy_to_bring`), files.rs.

use std::path::{Path, PathBuf};

use super::{codex_home, files, resolved};
use crate::accounts::{claude_resets::ClaudeSlot, launch, model::*};

/// The own histories on this computer. The default knows none and holds nothing.
#[derive(Default)]
pub(crate) struct OwnFiles {
    /// An account kept apart and a folder only its chats are in, links resolved.
    folders: Vec<(String, PathBuf)>,
    /// A Codex account kept apart whose folder nobody can name: Codex Swap's folder then counts
    /// as its own, except what belongs to the accounts in `sharing`.
    unnamed: Option<(String, PathBuf)>,
    sharing: Vec<PathBuf>,
}

impl OwnFiles {
    pub(crate) fn read(home: &Path, data: &Path, registry: &Registry) -> Self {
        let mut own = Self::default();
        if registry.kept_apart.is_empty() {
            return own;
        }
        let real = |path: PathBuf| std::fs::canonicalize(path).ok();
        // An account that isn't settled yet may still link to a shared history.
        let shared: Vec<PathBuf> = [
            ghostex_paths::agent_homes::claude_default_home(home).join("projects"),
            ghostex_paths::agent_homes::codex_default_home(home),
            ghostex_paths::agent_homes::codex_home(home, true),
        ]
        .into_iter()
        .filter_map(real)
        .collect();
        let mut unnamed = None;
        for id in &registry.kept_apart {
            let account = registry.accounts.iter().find(|a| a.id == *id);
            let mut folders = Vec::new();
            match account.map(|a| a.provider) {
                Some(Provider::Grok) => continue,
                Some(Provider::Codex) => {
                    let selector = account.map_or("", |a| a.selector.as_str());
                    match codex_home(home, selector).ok().and_then(real) {
                        Some(folder) => folders.push(folder),
                        None => unnamed = Some(id.clone()),
                    }
                }
                Some(Provider::Claude) => {
                    folders.extend(real(files::store(data, id)));
                    let selector = account.map_or("", |a| a.selector.as_str());
                    if let Ok(slot) = ClaudeSlot::read(home, selector) {
                        folders.extend(real(PathBuf::from(slot.session_dir()).join("projects")));
                    }
                }
                None => {
                    folders.extend(real(files::store(data, id)));
                    if id.starts_with("codex") {
                        unnamed = Some(id.clone());
                    }
                }
            }
            folders.retain(|folder| !shared.contains(folder));
            own.folders
                .extend(folders.into_iter().map(|folder| (id.clone(), folder)));
        }
        if let Some((id, root)) = unnamed.zip(real(launch::xswap_root(home))) {
            own.unnamed = Some((id, root));
            own.sharing = registry
                .accounts
                .iter()
                .filter(|a| a.provider == Provider::Codex && !registry.kept_apart.contains(&a.id))
                .filter_map(|a| codex_home(home, &a.selector).ok().and_then(real))
                .collect();
        }
        own
    }

    /// The account kept apart whose own history has `file`.
    pub(crate) fn holder(&self, file: &Path) -> Option<&str> {
        if self.folders.is_empty() && self.unnamed.is_none() {
            return None;
        }
        let real = resolved(file)?;
        let inside = |(_, folder): &&(String, PathBuf)| real.starts_with(folder);
        if let Some((id, _)) = self.folders.iter().find(inside) {
            return Some(id);
        }
        let shares = self.sharing.iter().any(|folder| real.starts_with(folder));
        let (id, _) = self.unnamed.as_ref().filter(inside).filter(|_| !shares)?;
        Some(id)
    }

    /// Those folders, to look for a conversation in. A profile Claude Swap deleted no longer
    /// links to them.
    pub(crate) fn folders(&self) -> impl Iterator<Item = &Path> {
        self.folders.iter().map(|(_, folder)| folder.as_path())
    }
}
