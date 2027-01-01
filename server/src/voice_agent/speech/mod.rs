//! Dictate's engines: Hex 3 on this computer (`hex`, live in `hex_live`), Superwhisper on Linux (`superwhisper`), the per-computer settings (`settings`,
//! `dictate`, `languages`), what is left of the retired local engine (`retired`) and their API
//! (`http`).

pub(crate) mod dictate;
pub(crate) mod hex;
pub(super) mod hex_live;
mod http;
pub(super) mod languages;
pub(super) mod retired;
pub(super) mod settings;
pub(super) mod superwhisper;
pub(crate) mod wav;

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod hex_live_tests;
#[cfg(test)]
mod hex_tests;
#[cfg(test)]
mod settings_tests;

pub(crate) use http::handle_dictate_http;
pub(crate) use retired::spawn_startup_delete as spawn_old_speech_models_delete;
pub(crate) use settings::uses_hex as dictate_uses_hex;

/// Whether a dictation app Dictate can use without a key (Hex or Superwhisper) is on this
/// computer. Starts neither.
pub(crate) fn local_dictation_installed(home: &std::path::Path) -> bool {
    crate::managed_tools::hex::find(home).is_some() || superwhisper::binary(home).is_some()
}
