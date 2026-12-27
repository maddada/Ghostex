//! The folders an agent may write in, and where a path really leads.

use super::*;

const MAX_SYMLINK_HOPS: usize = 40;

/// Canonicalize `cwd` and any additional writable roots, dropping duplicates and empty paths.
pub fn canonicalize_writable_roots(cwd: &Path, extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for raw in std::iter::once(cwd).chain(extra_roots.iter().map(PathBuf::as_path)) {
        if raw.as_os_str().is_empty() {
            continue;
        }
        let resolved = resolve_path_with_symlinks(raw, cwd).or_else(|| fs::canonicalize(raw).ok());
        if let Some(path) = resolved {
            if !roots.iter().any(|existing| existing == &path) {
                roots.push(path);
            }
        }
    }
    roots
}

pub(super) enum OwnedComponent {
    Prefix(std::ffi::OsString),
    RootDir,
    CurDir,
    ParentDir,
    Normal(std::ffi::OsString),
}

fn owned_components(path: &Path) -> VecDeque<OwnedComponent> {
    path.components()
        .map(|comp| match comp {
            Component::Prefix(prefix) => OwnedComponent::Prefix(prefix.as_os_str().to_os_string()),
            Component::RootDir => OwnedComponent::RootDir,
            Component::CurDir => OwnedComponent::CurDir,
            Component::ParentDir => OwnedComponent::ParentDir,
            Component::Normal(part) => OwnedComponent::Normal(part.to_os_string()),
        })
        .collect()
}

/// Char-safe ASCII case-insensitive prefix strip. Never panics on multi-byte UTF-8 boundaries.
fn strip_ascii_prefix_ignore_case<'a>(input: &'a str, ascii_prefix: &str) -> Option<&'a str> {
    let prefix_bytes = ascii_prefix.as_bytes();
    if input
        .as_bytes()
        .get(..prefix_bytes.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix_bytes))
    {
        input.get(prefix_bytes.len()..)
    } else {
        None
    }
}

fn percent_decode_strict(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            let byte = ((hi << 4) | lo) as u8;
            if byte == 0 {
                return None;
            }
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Parse a `file://` URI strictly into a local filesystem path. Fails closed (`None`) for remote
/// authorities, query/fragment components, malformed percent-encoding, or non-absolute paths.
fn parse_file_uri(text: &str) -> Option<PathBuf> {
    let rest = strip_ascii_prefix_ignore_case(text, "file://")?;
    if rest.contains('?') || rest.contains('#') {
        return None;
    }
    let path_part = if let Some(after_slash) = rest.strip_prefix('/') {
        format!("/{after_slash}")
    } else if let Some(after_host) = strip_ascii_prefix_ignore_case(rest, "localhost/") {
        format!("/{after_host}")
    } else {
        return None;
    };
    let decoded = percent_decode_strict(&path_part)?;
    if decoded.is_empty() || decoded.contains('\0') {
        return None;
    }
    #[cfg(windows)]
    {
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            return Some(PathBuf::from(&decoded[1..]));
        }
    }
    Some(PathBuf::from(decoded))
}

fn is_windows_drive_relative(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && !matches!(bytes.get(2), Some(b'\\' | b'/'))
}

/// Matches any RFC 3986 URI scheme prefix of length >= 2 (e.g. `file:/etc/passwd`, `http://...`,
/// `vscode:...`), without colliding with single-letter Windows drive prefixes (`C:\...`).
fn has_uri_scheme_prefix(text: &str) -> bool {
    let Some((scheme, _)) = text.split_once(':') else {
        return false;
    };
    if scheme.len() < 2 {
        return false;
    }
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
}

/// Matches Windows `%ENVVAR%` expansion syntax (e.g. `%USERPROFILE%\.ssh`).
fn has_windows_percent_env(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start && bytes.get(end) == Some(&b'%') {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Matches shell variable/command substitution (`${...}`, `$(...)`, a leading `$IDENT` path
/// segment like `$HOME/.bashrc` or `$home/.bashrc`, or a mid-path all-uppercase `$ENV_VAR`
/// segment) while allowing legitimate filenames and framework dynamic route segments containing
/// `$` (`app/routes/users.$id.tsx`, `app/routes/$id/page.tsx`, `src/routes/$types.d.ts`,
/// `store$.ts`).
fn has_shell_var_syntax(text: &str) -> bool {
    if text.contains("${") || text.contains("$(") {
        return true;
    }
    for (idx, segment) in text.split(['/', '\\']).enumerate() {
        if let Some(ident) = segment.strip_prefix('$') {
            let valid_ident = !ident.is_empty()
                && ident
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
                && ident
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
            if valid_ident {
                let all_upper_env = ident.chars().any(|ch| ch.is_ascii_uppercase())
                    && !ident.chars().any(|ch| ch.is_ascii_lowercase());
                if idx == 0 || all_upper_env {
                    return true;
                }
            }
        }
    }
    false
}

fn has_unsafe_path_syntax(text: &str) -> bool {
    text.trim().is_empty()
        || text.contains('\0')
        || text.starts_with('~')
        || text.contains("://")
        || has_uri_scheme_prefix(text)
        || is_windows_drive_relative(text)
        || has_windows_percent_env(text)
        || has_shell_var_syntax(text)
}

/// Resolve `raw_path` relative to `cwd` while following every symlink component, including
/// dangling symlinks whose final target does not exist yet. Fails closed (`None`) on tilde paths,
/// shell/env variable expansion (`$HOME`, `${VAR}`, `$(...)`, `%USERPROFILE%`), URI schemes other
/// than valid local `file://` URIs, Windows drive-relative paths (`C:foo`), symlink loops, NUL
/// bytes, or non-`NotFound` filesystem errors.
pub fn resolve_path_with_symlinks(raw_path: &Path, cwd: &Path) -> Option<PathBuf> {
    let text = raw_path.to_str()?;
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let parsed_path = if strip_ascii_prefix_ignore_case(trimmed, "file://").is_some() {
        let uri_path = parse_file_uri(trimmed)?;
        let uri_text = uri_path.to_str()?;
        if has_unsafe_path_syntax(uri_text) {
            return None;
        }
        uri_path
    } else {
        if has_unsafe_path_syntax(trimmed) {
            return None;
        }
        PathBuf::from(trimmed)
    };

    // On Windows, a Prefix component without a RootDir is drive-relative (`C:foo`): fail closed.
    let mut has_prefix = false;
    let mut has_root = false;
    for comp in parsed_path.components() {
        match comp {
            Component::Prefix(_) => has_prefix = true,
            Component::RootDir => has_root = true,
            _ => {}
        }
    }
    if has_prefix && !has_root {
        return None;
    }

    let abs = if parsed_path.is_absolute() {
        parsed_path
    } else {
        cwd.join(parsed_path)
    };
    let mut queue = owned_components(&abs);
    let mut resolved = PathBuf::new();
    let mut hops = 0usize;

    while let Some(comp) = queue.pop_front() {
        match comp {
            OwnedComponent::Prefix(prefix) => {
                resolved.push(prefix);
            }
            OwnedComponent::RootDir => {
                resolved.push(Component::RootDir.as_os_str());
            }
            OwnedComponent::CurDir => {}
            OwnedComponent::ParentDir => {
                resolved.pop();
            }
            OwnedComponent::Normal(part) => {
                let candidate = resolved.join(&part);
                match fs::symlink_metadata(&candidate) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        hops += 1;
                        if hops > MAX_SYMLINK_HOPS {
                            return None;
                        }
                        let target = fs::read_link(&candidate).ok()?;
                        if target.as_os_str().is_empty()
                            || target.to_str().is_some_and(|s| s.contains('\0'))
                        {
                            return None;
                        }
                        let target_components = owned_components(&target);
                        if target.is_absolute() {
                            resolved.clear();
                        }
                        for target_comp in target_components.into_iter().rev() {
                            queue.push_front(target_comp);
                        }
                    }
                    Ok(_) => {
                        resolved = fs::canonicalize(&candidate).unwrap_or(candidate);
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        resolved = candidate;
                    }
                    Err(_) => {
                        return None;
                    }
                }
            }
        }
    }
    if resolved.as_os_str().is_empty() {
        return None;
    }
    Some(resolved)
}
