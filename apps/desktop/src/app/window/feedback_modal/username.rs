//! The GitHub username field, for Send Bug / Feedback and the report before a downgrade.

/// The username in the field, without its `@`: `Ok(None)` when the field is empty, `Err` when it
/// is not a GitHub username (letters, digits and single hyphens, no hyphen at either end, up to 39
/// characters).
pub(crate) fn github_username(raw: &str) -> Result<Option<&str>, ()> {
    let name = raw.trim();
    let name = name.strip_prefix('@').unwrap_or(name);
    if name.is_empty() {
        return Ok(None);
    }
    let valid = name.len() <= 39
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if valid { Ok(Some(name)) } else { Err(()) }
}
