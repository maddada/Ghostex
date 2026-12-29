//! Self-hosted GitLab hosts the GitLab CLI (`glab`) already knows.
//!
//! CDXC:Git 2026-12-10 WHY:
//! A self-hosted GitLab without "gitlab" in its host name (PR #799 comment) read as GitHub, so merge requests never showed. Any host `glab` is signed in to (the `hosts:` map of its config, or `GITLAB_HOST`/`GL_HOST`) counts as GitLab. It reads a local file, re-read only when its modified time changes, so a Git refresh never waits on the network; Ghostex can only work with merge requests through `glab` anyway, so its sign-in is the signal.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

struct CachedHosts {
    path: PathBuf,
    modified: Option<SystemTime>,
    hosts: HashSet<String>,
}

static CACHE: Mutex<Option<CachedHosts>> = Mutex::new(None);
static GLAB_HOSTS_GEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn glab_hosts_generation() -> u64 {
    GLAB_HOSTS_GEN.load(Ordering::Acquire)
}

/// Whether `host` (lowercase, no port) is a host `glab` is configured for.
pub(crate) fn glab_knows_host(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    if ["GITLAB_HOST", "GL_HOST"].iter().any(|name| {
        std::env::var(name)
            .ok()
            .and_then(|value| normalize_host(&value))
            .is_some_and(|value| value == host)
    }) {
        return true;
    }
    let Some(path) = glab_config_path() else {
        return false;
    };
    let modified = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok();
    let mut cache = CACHE.lock().unwrap_or_else(|poison| poison.into_inner());
    let fresh = cache
        .as_ref()
        .is_some_and(|cached| cached.path == path && cached.modified == modified);
    if !fresh {
        let hosts = modified
            .and_then(|_| std::fs::read_to_string(&path).ok())
            .map(|text| parse_glab_config_hosts(&text))
            .unwrap_or_default();
        *cache = Some(CachedHosts {
            path,
            modified,
            hosts,
        });
        GLAB_HOSTS_GEN.fetch_add(1, Ordering::AcqRel);
    }
    cache
        .as_ref()
        .is_some_and(|cached| cached.hosts.contains(&host))
}

/// `glab`'s config file: `$GLAB_CONFIG_DIR`, then `$XDG_CONFIG_HOME/glab-cli`, then the
/// platform's config folder (`~/.config/glab-cli`, `~/Library/Application Support/glab-cli`,
/// `%APPDATA%\glab-cli`), the first that has a `config.yml`.
fn glab_config_path() -> Option<PathBuf> {
    let env_dir = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let home = ghostex_paths::user_home_dir();
    let mut candidates = Vec::new();
    if let Some(dir) = env_dir("GLAB_CONFIG_DIR") {
        candidates.push(dir);
    }
    if let Some(dir) = env_dir("XDG_CONFIG_HOME") {
        candidates.push(dir.join("glab-cli"));
    }
    candidates.push(home.join(".config").join("glab-cli"));
    if cfg!(target_os = "macos") {
        candidates.push(home.join("Library/Application Support/glab-cli"));
    }
    if let Some(dir) = env_dir("APPDATA") {
        candidates.push(dir.join("glab-cli"));
    }
    candidates
        .into_iter()
        .map(|dir| dir.join("config.yml"))
        .find(|path| path.is_file())
}

/// Reads the keys of the top-level `hosts:` map (and `api_host` values inside it) from glab's
/// YAML config without a YAML parser: glab writes it with plain block indentation.
fn parse_glab_config_hosts(text: &str) -> HashSet<String> {
    let mut hosts = HashSet::new();
    let mut in_hosts = false;
    let mut host_indent: Option<usize> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - trimmed.len();
        if indent == 0 {
            in_hosts = trimmed.trim_end() == "hosts:";
            host_indent = None;
            continue;
        }
        if !in_hosts {
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let indent_of_hosts = *host_indent.get_or_insert(indent);
        if indent == indent_of_hosts {
            if let Some(host) = normalize_host(key) {
                hosts.insert(host);
            }
        } else if indent > indent_of_hosts && key.trim() == "api_host" {
            if let Some(host) = normalize_host(value) {
                hosts.insert(host);
            }
        }
    }
    hosts
}

/// A bare host from a config key or value: quotes, scheme, port and path removed, lowercased.
fn normalize_host(raw: &str) -> Option<String> {
    let value = raw.trim().trim_matches(['"', '\'']).trim();
    let value = value.split_once("://").map_or(value, |(_, rest)| rest);
    let value = value.split(['/', ':']).next().unwrap_or("").trim();
    let value = value.to_ascii_lowercase();
    (!value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-'))
    .then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_signed_in_host_from_glab_config() {
        let config = "git_protocol: ssh\nhost: gitlab.com\nhosts:\n    gitlab.com:\n        token: abc\n        api_host: gitlab.com\n    git.example.org:\n        token: def\n        api_host: api.example.org:8443\n        api_protocol: https\n    \"code.corp\":\n        token: ghi\naliases:\n    ci: pipeline ci\n";
        let hosts = parse_glab_config_hosts(config);
        assert!(hosts.contains("gitlab.com"));
        assert!(hosts.contains("git.example.org"));
        assert!(hosts.contains("api.example.org"));
        assert!(hosts.contains("code.corp"));
        assert!(!hosts.contains("ci"));
        assert!(!hosts.contains("token"));
    }
}
