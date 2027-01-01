//! Which folders of one repository share a strip: as many as share an entry in the sidebar
//! (`sidebar_view/merged.rs`, CDXC:RemoteMachines 2026-11-09 there).

use std::collections::HashMap;

use crate::sidebar_view::merged::folder_name;
use crate::sidebar_view::SidebarSettings;

use super::keys::{flow_project_key, flow_repo_keys, FlowProjectIdentity};
use super::FlowDocument;

/// How the sidebar lists the copies of one repository.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlowCopies {
    /// All of them are one entry.
    #[default]
    Together,
    /// The ones on different computers are one entry, two on one computer are two.
    OnePerComputer,
    /// Each is an entry of its own.
    Apart,
}

impl FlowCopies {
    pub fn listed_by(settings: &SidebarSettings) -> Self {
        Self::of(
            settings.separate_by_machine,
            settings.merge_repository_copies,
        )
    }

    /// From Settings' Separate by machine and Merge copies of the same repository.
    pub fn of(separate_by_machine: bool, merge_repository_copies: bool) -> Self {
        match (separate_by_machine, merge_repository_copies) {
            (true, _) => Self::Apart,
            (false, true) => Self::Together,
            (false, false) => Self::OnePerComputer,
        }
    }
}

struct Entry<'a> {
    key: String,
    copies: Vec<&'a FlowProjectIdentity>,
}

/// The key of each of `projects` by its computer and its id. They come in the order the sidebar has
/// them, this computer's first: the first copy of a repository has the repository's key, and one
/// that shares no entry with it the key of a folder that is only itself.
pub fn flow_project_keys<'a>(
    projects: impl IntoIterator<Item = &'a FlowProjectIdentity>,
    document: &FlowDocument,
    copies: FlowCopies,
) -> HashMap<(&'a str, &'a str), String> {
    let projects: Vec<&FlowProjectIdentity> = projects.into_iter().collect();
    let repos = flow_repo_keys(projects.iter().copied(), document);
    let mut keys: HashMap<(&str, &str), String> = HashMap::new();
    let mut entries: HashMap<String, Vec<Entry<'_>>> = HashMap::new();
    for project in projects {
        let of = (project.server_id.as_str(), project.project_id.as_str());
        if keys.contains_key(&of) {
            continue;
        }
        let key = flow_project_key(project, &repos);
        if copies == FlowCopies::Together {
            keys.insert(of, key);
            continue;
        }
        let entries = entries.entry(key.clone()).or_default();
        let is_free = |entry: &Entry<'_>| {
            let taken = |copy: &&FlowProjectIdentity| copy.server_id == project.server_id;
            copies == FlowCopies::OnePerComputer && !entry.copies.iter().any(taken)
        };
        let name = folder_name(&project.path);
        let is_named_so = |entry: &Entry<'_>| {
            let mut copies = entry.copies.iter();
            copies.any(|copy| folder_name(&copy.path) == name)
        };
        let joins = entries
            .iter()
            .position(|entry| is_free(entry) && is_named_so(entry))
            .or_else(|| {
                let mut entries = entries.iter();
                entries.position(|entry| is_free(entry))
            });
        let at = joins.unwrap_or_else(|| {
            let key = match entries.is_empty() {
                true => key,
                false => project.key_of_its_own(),
            };
            entries.push(Entry {
                key,
                copies: Vec::new(),
            });
            entries.len() - 1
        });
        entries[at].copies.push(project);
        keys.insert(of, entries[at].key.clone());
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(server: &str, id: &str, path: &str) -> FlowProjectIdentity {
        FlowProjectIdentity {
            server_id: server.into(),
            project_id: id.into(),
            path: path.into(),
            title: folder_name(path).into(),
            origin_url: Some("https://github.com/shop/web-shop.git".into()),
            repository_root_path: Some(path.into()),
        }
    }

    fn strips(copies: FlowCopies) -> Vec<String> {
        let projects = [
            copy("S1", "P1", "/dev/web-shop"),
            copy("S1", "P2", "/dev/web-shop-two"),
            copy("S2", "P3", "/home/web-shop-two"),
            copy("S2", "P4", "/home/other"),
        ];
        let keys = flow_project_keys(&projects, &FlowDocument::default(), copies);
        projects
            .iter()
            .map(|of| keys[&(of.server_id.as_str(), of.project_id.as_str())].clone())
            .collect()
    }

    #[test]
    fn copies_share_a_strip_as_they_share_an_entry_of_the_sidebar() {
        let [a, b, c, d] = strips(FlowCopies::Together).try_into().unwrap();
        assert!(a == b && b == c && c == d);
        let first = a;

        let [a, b, c, d] = strips(FlowCopies::OnePerComputer).try_into().unwrap();
        assert_eq!(a, first);
        assert_ne!(a, b);
        assert_eq!(b, c, "another computer's copy joins the folder of its name");
        assert_eq!(a, d);

        let mut apart = strips(FlowCopies::Apart);
        assert_eq!(apart[0], first);
        apart.sort();
        apart.dedup();
        assert_eq!(apart.len(), 4);
    }
}
