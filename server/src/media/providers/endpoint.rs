//! Where the providers' APIs are, and the stand-in a debug build can ask in their place.

/// The address of the stand-in, for trying Media Gen without a real key, account or price.
///
/// CDXC:MediaGen 2026-12-29 WHY:
/// Sound can't be tried for real without spending the user's money. Only a debug build reads this, and only an address of this computer counts, so a shipped Ghostex can't be made to hand its keys to somebody else.
pub fn stand_in() -> Option<String> {
    #[cfg(debug_assertions)]
    {
        let base = std::env::var("GHOSTEX_MEDIA_STAND_IN").ok()?;
        let base = base.trim().trim_end_matches('/');
        let port = base.strip_prefix("http://127.0.0.1:")?;
        return port.parse::<u16>().is_ok().then(|| base.to_string());
    }
    #[cfg(not(debug_assertions))]
    None
}

fn at(name: &str, real: &str, path: &str) -> String {
    match stand_in() {
        Some(base) => format!("{base}/{name}{path}"),
        None => format!("{real}{path}"),
    }
}

pub fn openrouter(path: &str) -> String {
    at("openrouter", "https://openrouter.ai", path)
}

pub fn gemini(path: &str) -> String {
    at("gemini", "https://generativelanguage.googleapis.com", path)
}

/// fal.ai's list of models, which tells whether a key is good.
pub fn fal_api(path: &str) -> String {
    at("fal-api", "https://api.fal.ai", path)
}

/// fal.ai's queue, which every job goes through.
pub fn fal_queue(path: &str) -> String {
    at("fal", "https://queue.fal.run", path)
}
