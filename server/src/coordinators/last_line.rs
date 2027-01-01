//! What a coordinator said last, which Gx Air's sidebar shows under its project's name.

use serde_json::Value;

use super::records::SessionKey;
use crate::domain::DomainRepository;

/// Adds `lastMessage` (`{ text, at }`, like a GBot chat's) to a coordinator's presentation row.
///
/// CDXC:GxAir 2026-12-26 WHY: it reads the chat's transcript, so nothing is read or sent while Gx Air is off here. Clients that don't know the field ignore it.
pub(super) fn insert_last_line(
    session: &mut Value,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    raw: Option<&Value>,
) {
    if !gx_air_on() {
        return;
    }
    let read = match raw {
        Some(_) => None,
        None => repository.get_session(&key.0, &key.1).ok().flatten(),
    };
    let last = raw
        .or(read.as_ref())
        .and_then(crate::gbots::look::last_message);
    if let (Some(last), Some(object)) = (last, session.as_object_mut()) {
        object.insert("lastMessage".to_string(), last);
    }
}

pub(crate) fn gx_air_on() -> bool {
    let settings = crate::shared_settings_file::read_shared_settings_arc(
        &crate::paths::get_gxserver_paths(None),
    );
    settings
        .and_then(|settings| settings.get("gxAirEnabled")?.as_bool())
        .unwrap_or(false)
}
