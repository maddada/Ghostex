//! Fetching a sound another server names: only over https, only from a host that may hold it, with
//! a size limit, and only kept when the bytes themselves are a sound.

use std::io::Read as _;
use std::time::Duration;

use ghostex_gx_protocol::sound_file;

/// Hosts an address may lead to, each with its subdomains.
pub struct Hosts(pub &'static [&'static str]);

/// Any host with a public name: a provider's own answer decides where its files are.
pub const PUBLIC_HOSTS: Hosts = Hosts(&[]);

impl Hosts {
    fn may(&self, address: &str) -> bool {
        if super::endpoint::stand_in().is_some_and(|base| address.starts_with(&format!("{base}/")))
        {
            return true;
        }
        let Ok(address) = url::Url::parse(address.trim()) else {
            return false;
        };
        let Some(url::Host::Domain(host)) = address.host() else {
            return false;
        };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let named = if self.0.is_empty() {
            host.contains('.')
                && ![".local", ".internal", ".localhost", ".lan", ".home.arpa"]
                    .iter()
                    .any(|inside| host.ends_with(inside))
        } else {
            self.0.iter().any(|allowed| {
                host.strip_suffix(allowed)
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
            })
        };
        named
            && address.scheme() == "https"
            && address.port().is_none()
            && address.username().is_empty()
            && address.password().is_none()
    }
}

/// The sound at `address`. No key goes with it. Blocking.
pub fn fetch_sound(
    address: &str,
    hosts: &Hosts,
    most: u64,
    timeout: Duration,
) -> Result<Vec<u8>, &'static str> {
    if !hosts.may(address) {
        return Err("its address is not one Ghostex fetches from");
    }
    let agent = crate::http_agent::build_agent(
        crate::http_agent::config()
            // Another address is not one that was checked.
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .build(),
    );
    let answer = agent
        .get(address)
        .call()
        .map_err(|_| "the server it is on did not answer")?;
    if answer.status() != 200 {
        return Err("the server it is on no longer has it");
    }
    let mut bytes = Vec::new();
    answer
        .into_body()
        .into_reader()
        .take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "the connection broke off")?;
    if bytes.len() as u64 > most {
        return Err("it is too large");
    }
    sound_file::sniff(&bytes).ok_or("it is no sound")?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a provider or a voice list answers must not send gxserver into the user's own network.
    #[test]
    fn an_answer_cant_lead_into_the_users_network() {
        for bad in [
            "http://v3.fal.media/a.mp3",
            "https://127.0.0.1/a.mp3",
            "https://[::1]/a.mp3",
            "https://2130706433/a.mp3",
            "https://localhost/a.mp3",
            "https://nas.local/a.mp3",
            "https://fal.media@192.168.1.1/a.mp3",
            "https://fal.media:8443/a.mp3",
            "file:///etc/passwd",
        ] {
            assert!(!PUBLIC_HOSTS.may(bad), "{bad}");
        }
        assert!(PUBLIC_HOSTS.may("https://v3.fal.media/files/a.mp3"));
        let google = Hosts(&["storage.googleapis.com"]);
        assert!(google.may("https://storage.googleapis.com/a/b.mp3"));
        assert!(!google.may("https://evilstorage.googleapis.com.example/a.mp3"));
        assert!(!google.may("https://xstorage.googleapis.com/a.mp3"));
    }
}
