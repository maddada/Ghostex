//! Official Ghostex release catalog for downgrading (W1559).
//!
//! Fetches ONLY hardcoded official Ghostex feeds (never `api.github.com`, avoiding GitHub's 60/hr
//! unauthenticated API limit):
//! - `https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml`
//! - `https://raw.githubusercontent.com/maddada/Ghostex/main/release-go-back.json`
//! - Per-platform release assets on `https://github.com/maddada/Ghostex/releases/download/v<ver>/`
//!
//! Also caches parsed non-secret metadata in `state_dir/downgrade-catalog-cache.json` and carries
//! a compiled-in baseline so offline computers still see the five previous versions, with the
//! locally kept copy usable and others marked `Unavailable(NoInternet)`.

#![allow(dead_code)] // Platform-specific helpers are compiled across all OS targets for tests.

use std::collections::{BTreeMap, HashSet};
use std::io::Read as _;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::downgrade::{DataCompatibility, IncompatibleReason};
use super::{older, parse_plain_version};

/// Official Sparkle appcast feed on `main` (raw GitHub CDN; no API rate limit).
pub(crate) const APPCAST_URL: &str =
    "https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml";
/// Official downgrade policy on `main` (`noGoBackBelow`, `withdrawnVersions`).
pub(crate) const GO_BACK_POLICY_URL: &str =
    "https://raw.githubusercontent.com/maddada/Ghostex/main/release-go-back.json";
/// Official GitHub release download prefix.
pub(crate) const RELEASES_DOWNLOAD_PREFIX: &str =
    "https://github.com/maddada/Ghostex/releases/download/v";
/// Official latest Windows feed prefix (`releases.win-{arch}-stable.json`).
pub(crate) const RELEASES_LATEST_DOWNLOAD_PREFIX: &str =
    "https://github.com/maddada/Ghostex/releases/latest/download";

/// Maximum feed response size we will ever read into memory.
const FEED_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum size for `release-go-back.json`.
const POLICY_MAX_BYTES: u64 = 64 * 1024;
/// Number of released versions shown before the current one (user decision).
pub(crate) const CATALOG_RECENT_LIMIT: usize = 5;
/// First version that refuses to wake a moved-away chat (`server/src/joined_chat/moved_away.rs`).
pub(crate) const MOVED_CHATS_SAFE_MIN: (u64, u64, u64) = (14, 3, 0);

const CACHE_FILE: &str = "downgrade-catalog-cache.json";

/// Compiled-in `release-go-back.json` floor and withdrawn list.
const COMPILED_POLICY_JSON: &str = include_str!("../../../../release-go-back.json");

/// Parsed official release entry (derived from `appcast.xml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OfficialRelease {
    pub(crate) version: String,
    pub(crate) released_at: Option<String>,
    pub(crate) macos_build: Option<String>,
    pub(crate) macos_dmg_bytes: Option<u64>,
    pub(crate) macos_ed_signature: Option<String>,
}

/// Merged policy from compiled-in and live `release-go-back.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GoBackPolicy {
    pub(crate) no_go_back_below: Option<String>,
    pub(crate) withdrawn_versions: HashSet<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawPolicy {
    no_go_back_below: Option<String>,
    withdrawn_versions: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct CachedCatalog {
    releases: Vec<OfficialRelease>,
    no_go_back_below: Option<String>,
    withdrawn_versions: Vec<String>,
}

/// Compiled-in baseline of recent published releases (15.0.0 is withdrawn via `release-go-back.json`)
/// so even a freshly installed offline machine can show the five versions before 15.1 without ever
/// hitting the network.
fn baseline_releases() -> Vec<OfficialRelease> {
    const ROWS: &[(&str, &str, &str, u64, &str)] = &[
        (
            "15.0.2",
            "2026-12-29",
            "150002",
            81_023_622,
            "RA8+Jhjpdmag1rqf2J4ugXpis5uveQOq3cNHxpeU4cSlb62Wi6BIBpDIErXa4+zSUuglU4Nezc2e1fOfHjAvCA==",
        ),
        (
            "15.0.1",
            "2026-12-29",
            "150001",
            80_905_214,
            "r1J+VP1Cdv0SFgfZkTPDvKTkhwvzSmzyfzDYsxKQsdtV7pd23YA1oUe/B+gHGN3eEBaebUSgM2Yfqktnh8VtDQ==",
        ),
        (
            "14.3.0",
            "2026-12-27",
            "140300",
            103_821_208,
            "TYXq4Al2nE2AOPfWtsgpWi2Sr7l9MafADliDimI6QY81SVucp9RYQF8vFMvYFG9n4Cvc+z4aYTOLtbGn8Fj7Aw==",
        ),
        (
            "14.2.0",
            "2026-12-24",
            "140200",
            99_393_696,
            "EG77EecJYIOv8yjGUGCURiIXvFG9SBaolY8BMxeJnQoGeUeWaZg9eLWFJgONS6sCI+yARJF0aXDDcucqfwSXAw==",
        ),
        (
            "14.1.0",
            "2026-12-23",
            "140100",
            89_719_353,
            "vjHwO06qXhVBcyNTONN4KTsDOLvLC0hM3lcaLAGwDRwSKgw8SdIfx40JZb2YeFRBpehfUHtmnFEifmARpWhUCA==",
        ),
        (
            "14.0.0",
            "2026-12-22",
            "140000",
            88_170_047,
            "b1jLo0uh8hSf8eHS2h6/lkAHBdYakHJ5uNtMI08O43LZw/wz/e1c8+vYWlXNjmQQB80T1qc/e1FLgXNR2R34Aw==",
        ),
    ];
    ROWS.iter()
        .map(
            |(version, released_at, build, bytes, sig)| OfficialRelease {
                version: (*version).to_string(),
                released_at: Some((*released_at).to_string()),
                macos_build: Some((*build).to_string()),
                macos_dmg_bytes: Some(*bytes),
                macos_ed_signature: Some((*sig).to_string()),
            },
        )
        .collect()
}

/// Shared TLS-verified HTTP agent (platform root verifier, HTTPS only via official URLs).
pub(crate) fn http_agent(timeout: Duration) -> ureq::Agent {
    let tls_config = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(12)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_global(Some(timeout))
        .tls_config(tls_config)
        .build();
    ureq::Agent::new_with_config(config)
}

/// Fetches a UTF-8 text body up to `max_bytes` from an official HTTPS URL.
pub(crate) fn fetch_text(
    url: &str,
    timeout: Duration,
    max_bytes: u64,
) -> Result<String, ureq::Error> {
    let mut response = http_agent(timeout).get(url).call()?;
    let mut body = String::new();
    response
        .body_mut()
        .as_reader()
        .take(max_bytes)
        .read_to_string(&mut body)
        .map_err(ureq::Error::Io)?;
    Ok(body)
}

/// Probes an official release asset with HTTP `HEAD` and returns `Ok(Some(content_length))` on
/// 200, `Ok(None)` on 404, or `Err` on network/transport failure.
pub(crate) fn head_asset_size(url: &str) -> Result<Option<Option<u64>>, ureq::Error> {
    match http_agent(Duration::from_secs(15)).head(url).call() {
        Ok(response) => {
            let size = response
                .headers()
                .get("content-length")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .filter(|size| *size > 0);
            Ok(Some(size))
        }
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(other) => Err(other),
    }
}

/// True when a `ureq::Error` indicates the host could not be reached (offline / DNS / timeout).
pub(crate) fn is_no_internet_error(error: &ureq::Error) -> bool {
    !matches!(error, ureq::Error::StatusCode(_))
}

/// Official macOS DMG download URL for `version` (exact `ghostex-<ver>-arm64.dmg`, never
/// `-installer.dmg`).
pub(crate) fn macos_dmg_url(version: &str) -> Option<String> {
    parse_plain_version(version)?;
    Some(format!(
        "{RELEASES_DOWNLOAD_PREFIX}{version}/ghostex-{version}-arm64.dmg"
    ))
}

/// Official Windows full `.nupkg` download URL for `version` and `channel`.
pub(crate) fn windows_nupkg_url(version: &str, channel: &str) -> Option<String> {
    let file = super::verify_windows::windows_full_nupkg_name(version, channel)?;
    Some(format!("{RELEASES_DOWNLOAD_PREFIX}{version}/{file}"))
}

/// Official per-version Windows Velopack feed URL (`releases.<channel>.json`).
pub(crate) fn windows_version_feed_url(version: &str, channel: &str) -> Option<String> {
    parse_plain_version(version)?;
    Some(format!(
        "{RELEASES_DOWNLOAD_PREFIX}{version}/releases.{channel}.json"
    ))
}

/// Official latest Windows Velopack feed URL (`releases.<channel>.json`).
pub(crate) fn windows_latest_feed_url(channel: &str) -> String {
    format!("{RELEASES_LATEST_DOWNLOAD_PREFIX}/releases.{channel}.json")
}

/// Official Linux AppImage download URL for `version` and Rust target arch.
pub(crate) fn linux_appimage_url(version: &str, rust_arch: &str) -> Option<String> {
    parse_plain_version(version)?;
    let arch = match rust_arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    Some(format!(
        "{RELEASES_DOWNLOAD_PREFIX}{version}/ghostex-{version}-linux-{arch}.AppImage"
    ))
}

/// Parses compiled-in `release-go-back.json`.
pub(crate) fn compiled_policy() -> GoBackPolicy {
    parse_policy(COMPILED_POLICY_JSON).unwrap_or_default()
}

/// Parses a `release-go-back.json` payload.
pub(crate) fn parse_policy(json_text: &str) -> Option<GoBackPolicy> {
    let raw: RawPolicy = serde_json::from_str(json_text).ok()?;
    let no_go_back_below = raw
        .no_go_back_below
        .map(|value| value.trim().trim_start_matches('v').to_string())
        .filter(|value| parse_plain_version(value).is_some());
    let withdrawn_versions = raw
        .withdrawn_versions
        .into_iter()
        .map(|value| value.trim().trim_start_matches('v').to_string())
        .filter(|value| parse_plain_version(value).is_some())
        .collect();
    Some(GoBackPolicy {
        no_go_back_below,
        withdrawn_versions,
    })
}

/// Merges a base (compiled-in) policy with an extra (cached or live) policy for `current_version`.
/// The stricter (higher) `noGoBackBelow` wins ONLY when it is not newer than `current_version`
/// (a later release raising `noGoBackBelow` on `main` for its own future schema must never lock
/// older clients out of downgrading). `withdrawn_versions` is always the union.
pub(crate) fn merge_policies(
    base: &GoBackPolicy,
    extra: &GoBackPolicy,
    current_version: &str,
) -> GoBackPolicy {
    let extra_floor = extra
        .no_go_back_below
        .as_deref()
        .filter(|floor| !older(current_version, floor));
    let no_go_back_below = match (base.no_go_back_below.as_deref(), extra_floor) {
        (Some(a), Some(b)) => {
            if older(a, b) {
                Some(b.to_string())
            } else {
                Some(a.to_string())
            }
        }
        (Some(a), None) => Some(a.to_string()),
        (None, Some(b)) => Some(b.to_string()),
        (None, None) => None,
    };
    let mut withdrawn_versions = base.withdrawn_versions.clone();
    withdrawn_versions.extend(extra.withdrawn_versions.iter().cloned());
    GoBackPolicy {
        no_go_back_below,
        withdrawn_versions,
    }
}

/// Evaluates whether `version` can safely read and write this release's data.
///
/// Only two rules apply (no other lower limit, per PM decision 30 Dec):
/// 1. `noGoBackBelow` from `release-go-back.json` -> `CannotReadData`.
/// 2. `<= 14.2.0` -> `StartsMovedChatsTwice` (`moved_away.rs` landed in 14.3.0).
pub(crate) fn compatibility_for(version: &str, policy: &GoBackPolicy) -> DataCompatibility {
    let Some(parsed) = parse_plain_version(version) else {
        return DataCompatibility::Incompatible(IncompatibleReason::CannotReadData);
    };
    if let Some(floor) = policy.no_go_back_below.as_deref()
        && older(version, floor)
    {
        return DataCompatibility::Incompatible(IncompatibleReason::CannotReadData);
    }
    if parsed < MOVED_CHATS_SAFE_MIN {
        return DataCompatibility::Incompatible(IncompatibleReason::StartsMovedChatsTwice);
    }
    DataCompatibility::Compatible
}

/// Loads official releases + merged policy, preferring fresh live fetches from `raw.githubusercontent.com`
/// and falling back cleanly to the local cache + compiled-in baseline when offline.
pub(crate) struct LoadedReleaseIndex {
    pub(crate) releases: Vec<OfficialRelease>,
    pub(crate) policy: GoBackPolicy,
    pub(crate) offline: bool,
}

pub(crate) fn load_release_index() -> LoadedReleaseIndex {
    let compiled = compiled_policy();
    let cached = read_cache();
    let mut policy = merge_policies(
        &compiled,
        &GoBackPolicy {
            no_go_back_below: cached.no_go_back_below.clone(),
            withdrawn_versions: cached.withdrawn_versions.iter().cloned().collect(),
        },
        super::THIS_VERSION,
    );

    let live_appcast = fetch_text(APPCAST_URL, Duration::from_secs(15), FEED_MAX_BYTES).ok();
    let live_policy_text = fetch_text(
        GO_BACK_POLICY_URL,
        Duration::from_secs(10),
        POLICY_MAX_BYTES,
    )
    .ok();

    let live_releases = live_appcast
        .as_deref()
        .map(parse_appcast_releases)
        .filter(|list| !list.is_empty());
    if let Some(live_policy) = live_policy_text.as_deref().and_then(parse_policy) {
        policy = merge_policies(&policy, &live_policy, super::THIS_VERSION);
    }

    let offline = live_releases.is_none();
    let merged = merge_release_lists(
        live_releases.as_deref().unwrap_or(&[]),
        &cached.releases,
        &baseline_releases(),
    );
    if !offline {
        write_cache(&CachedCatalog {
            releases: merged.clone(),
            no_go_back_below: policy.no_go_back_below.clone(),
            withdrawn_versions: policy.withdrawn_versions.iter().cloned().collect(),
        });
    }
    LoadedReleaseIndex {
        releases: merged,
        policy,
        offline,
    }
}

/// Merges release lists newest-first, deduplicating by version (earlier sources win).
pub(crate) fn merge_release_lists(
    primary: &[OfficialRelease],
    secondary: &[OfficialRelease],
    baseline: &[OfficialRelease],
) -> Vec<OfficialRelease> {
    let mut by_version: BTreeMap<(u64, u64, u64), OfficialRelease> = BTreeMap::new();
    for source in [baseline, secondary, primary] {
        for item in source {
            if let Some(parsed) = parse_plain_version(&item.version) {
                by_version.insert(parsed, item.clone());
            }
        }
    }
    by_version.into_values().rev().collect()
}

/// Selects the five newest non-withdrawn released versions strictly older than `current_version`,
/// plus `previous_version` as a sixth if it is older than those five, not withdrawn, and
/// compatible with this release's data.
pub(crate) fn select_candidate_versions(
    all_releases: &[OfficialRelease],
    current_version: &str,
    previous_version: Option<&str>,
    policy: &GoBackPolicy,
) -> Vec<OfficialRelease> {
    let Some(current_parsed) = parse_plain_version(current_version) else {
        return Vec::new();
    };
    let mut eligible: Vec<OfficialRelease> = all_releases
        .iter()
        .filter(|item| {
            parse_plain_version(&item.version).is_some_and(|parsed| parsed < current_parsed)
                && !policy.withdrawn_versions.contains(&item.version)
        })
        .cloned()
        .collect();
    eligible.sort_by(|a, b| parse_plain_version(&b.version).cmp(&parse_plain_version(&a.version)));
    eligible.dedup_by(|a, b| a.version == b.version);

    let mut picked: Vec<OfficialRelease> = eligible
        .iter()
        .take(CATALOG_RECENT_LIMIT)
        .cloned()
        .collect();

    if let Some(prev) = previous_version
        && parse_plain_version(prev).is_some_and(|parsed| parsed < current_parsed)
        && !policy.withdrawn_versions.contains(prev)
        && !picked.iter().any(|item| item.version == prev)
        && compatibility_for(prev, policy) == DataCompatibility::Compatible
    {
        if let Some(found) = eligible.into_iter().find(|item| item.version == prev) {
            picked.push(found);
        } else {
            picked.push(OfficialRelease {
                version: prev.to_string(),
                released_at: None,
                macos_build: None,
                macos_dmg_bytes: None,
                macos_ed_signature: None,
            });
        }
    }
    picked
}

/// Parses Ghostex's `appcast.xml`, strictly validating each `<item>`'s version and official DMG
/// enclosure URL (`ghostex-<ver>-arm64.dmg`).
pub(crate) fn parse_appcast_releases(xml: &str) -> Vec<OfficialRelease> {
    let mut out = Vec::new();
    let mut cursor = xml;
    while let Some(item_start) = cursor.find("<item>") {
        let after_start = &cursor[item_start + "<item>".len()..];
        let Some(item_end) = after_start.find("</item>") else {
            break;
        };
        let block = &after_start[..item_end];
        cursor = &after_start[item_end + "</item>".len()..];

        let Some(short_version) = extract_element(block, "sparkle:shortVersionString")
            .map(str::trim)
            .filter(|ver| parse_plain_version(ver).is_some())
        else {
            continue;
        };
        let build = extract_element(block, "sparkle:version")
            .map(str::trim)
            .filter(|val| !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit()))
            .map(str::to_string);
        let released_at = extract_element(block, "pubDate").and_then(parse_rfc2822_ymd);

        let expected_url = match macos_dmg_url(short_version) {
            Some(url) => url,
            None => continue,
        };
        let enclosure = extract_enclosure_tag(block);
        let (macos_dmg_bytes, macos_ed_signature) = match enclosure {
            Some(tag) if extract_attr(tag, "url").is_some_and(|url| url == expected_url) => {
                let length = extract_attr(tag, "length")
                    .and_then(|val| val.parse::<u64>().ok())
                    .filter(|len| *len > 0 && *len <= super::verify_macos::MAX_DMG_BYTES);
                let sig = extract_attr(tag, "sparkle:edSignature")
                    .map(str::trim)
                    .filter(|val| !val.is_empty())
                    .map(str::to_string);
                (length, sig)
            }
            _ => (None, None),
        };

        out.push(OfficialRelease {
            version: short_version.to_string(),
            released_at,
            macos_build: build,
            macos_dmg_bytes,
            macos_ed_signature,
        });
    }
    merge_release_lists(&out, &[], &[])
}

fn extract_element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

fn extract_enclosure_tag(xml: &str) -> Option<&str> {
    let start = xml.find("<enclosure ")?;
    let rest = &xml[start..];
    let end = rest.find('>')?;
    Some(&rest[..=end])
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(&tag[start..end])
}

/// Converts an RFC-2822 Sparkle `<pubDate>` (e.g. `Tue, 29 Dec 2026 16:29:23 +0000`) to
/// `YYYY-MM-DD`.
pub(crate) fn parse_rfc2822_ymd(date: &str) -> Option<String> {
    let after_comma = date.split_once(',').map_or(date, |(_, rest)| rest).trim();
    let mut parts = after_comma.split_whitespace();
    let day: u32 = parts.next()?.parse().ok()?;
    let month_str = parts.next()?;
    let year: u32 = parts.next()?.parse().ok()?;
    let month = match month_str {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    if !(1..=31).contains(&day) || !(2020..=2100).contains(&year) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn cache_path() -> PathBuf {
    super::state_dir().join(CACHE_FILE)
}

fn read_cache() -> CachedCatalog {
    std::fs::read(cache_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_cache(cache: &CachedCatalog) {
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(cache) {
        let _ = ghostex_paths::durable_file::write_durably(&path, &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_appcast_items_and_rejects_spoofed_or_installer_urls() {
        let xml = r#"
        <rss><channel>
          <item>
            <pubDate>Tue, 29 Dec 2026 16:29:23 +0000</pubDate>
            <sparkle:version>150002</sparkle:version>
            <sparkle:shortVersionString>15.0.2</sparkle:shortVersionString>
            <enclosure url="https://github.com/maddada/Ghostex/releases/download/v15.0.2/ghostex-15.0.2-arm64.dmg" length="81023622" type="application/octet-stream" sparkle:edSignature="SIG1502=="/>
          </item>
          <item>
            <pubDate>Tue, 29 Dec 2026 14:27:41 +0000</pubDate>
            <sparkle:version>150001</sparkle:version>
            <sparkle:shortVersionString>15.0.1</sparkle:shortVersionString>
            <enclosure url="https://evil.example/ghostex-15.0.1-arm64.dmg" length="80905214" sparkle:edSignature="EVIL=="/>
          </item>
          <item>
            <pubDate>Sun, 27 Dec 2026 11:18:10 +0000</pubDate>
            <sparkle:version>140300</sparkle:version>
            <sparkle:shortVersionString>14.3.0</sparkle:shortVersionString>
            <enclosure url="https://github.com/maddada/Ghostex/releases/download/v14.3.0/ghostex-14.3.0-arm64-installer.dmg" length="72000000" sparkle:edSignature="INST=="/>
          </item>
        </channel></rss>
        "#;
        let parsed = parse_appcast_releases(xml);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].version, "15.0.2");
        assert_eq!(parsed[0].released_at.as_deref(), Some("2026-12-29"));
        assert_eq!(parsed[0].macos_build.as_deref(), Some("150002"));
        assert_eq!(parsed[0].macos_dmg_bytes, Some(81_023_622));
        assert_eq!(parsed[0].macos_ed_signature.as_deref(), Some("SIG1502=="));

        // Spoofed host enclosure and -installer.dmg enclosure are both rejected.
        assert_eq!(parsed[1].version, "15.0.1");
        assert_eq!(parsed[1].macos_ed_signature, None);
        assert_eq!(parsed[2].version, "14.3.0");
        assert_eq!(parsed[2].macos_ed_signature, None);
    }

    #[test]
    fn selects_five_newest_excluding_withdrawn_and_appends_older_usable_previous_as_sixth() {
        let mut all = baseline_releases();
        all.push(OfficialRelease {
            version: "15.0.0".to_string(),
            released_at: Some("2026-12-29".to_string()),
            macos_build: Some("150000".to_string()),
            macos_dmg_bytes: Some(80_961_334),
            macos_ed_signature: Some("SIG1500==".to_string()),
        });
        // Add an extra newer release so 14.3.0 sits outside top 5 (to test 6th previous slot).
        for (ver, build) in [
            ("15.0.5", "150005"),
            ("15.0.4", "150004"),
            ("15.0.3", "150003"),
        ] {
            all.push(OfficialRelease {
                version: ver.to_string(),
                released_at: Some("2026-12-30".to_string()),
                macos_build: Some(build.to_string()),
                macos_dmg_bytes: Some(81_000_000),
                macos_ed_signature: Some("SIG==".to_string()),
            });
        }
        let policy = compiled_policy();
        assert!(policy.withdrawn_versions.contains("15.0.0"));

        // From 15.1.0 with previous = 14.3.0 (usable, older than top 5): 5 newest + 14.3.0 as 6th.
        let picked = select_candidate_versions(&all, "15.1.0", Some("14.3.0"), &policy);
        let versions: Vec<&str> = picked.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(
            versions,
            vec!["15.0.5", "15.0.4", "15.0.3", "15.0.2", "15.0.1", "14.3.0"]
        );
        assert!(!versions.contains(&"15.0.0"));

        // From 15.1.0 with previous = 14.1.0 (incompatible <= 14.2.0): NOT added as 6th.
        let picked_incompat = select_candidate_versions(&all, "15.1.0", Some("14.1.0"), &policy);
        assert_eq!(picked_incompat.len(), 5);
    }

    #[test]
    fn compatibility_enforces_moved_chats_floor_and_policy_floor_only() {
        let mut policy = compiled_policy();
        assert_eq!(
            compatibility_for("15.0.2", &policy),
            DataCompatibility::Compatible
        );
        assert_eq!(
            compatibility_for("14.3.0", &policy),
            DataCompatibility::Compatible
        );
        assert_eq!(
            compatibility_for("14.2.0", &policy),
            DataCompatibility::Incompatible(IncompatibleReason::StartsMovedChatsTwice)
        );
        assert_eq!(
            compatibility_for("14.1.0", &policy),
            DataCompatibility::Incompatible(IncompatibleReason::StartsMovedChatsTwice)
        );

        // Policy floor overrides to CannotReadData for versions below it.
        policy.no_go_back_below = Some("15.0.1".to_string());
        assert_eq!(
            compatibility_for("15.0.1", &policy),
            DataCompatibility::Compatible
        );
        assert_eq!(
            compatibility_for("14.3.0", &policy),
            DataCompatibility::Incompatible(IncompatibleReason::CannotReadData)
        );
    }

    #[test]
    fn policy_merge_keeps_stricter_applicable_floor_ignores_future_floor_and_unions_withdrawn() {
        let base =
            parse_policy(r#"{"noGoBackBelow":"14.3.0","withdrawnVersions":["15.0.0"]}"#).unwrap();
        let weaker =
            parse_policy(r#"{"noGoBackBelow":"14.1.0","withdrawnVersions":["15.0.1"]}"#).unwrap();
        let merged = merge_policies(&base, &weaker, "15.1.0");
        assert_eq!(merged.no_go_back_below.as_deref(), Some("14.3.0"));
        assert!(merged.withdrawn_versions.contains("15.0.0"));
        assert!(merged.withdrawn_versions.contains("15.0.1"));

        let stricter = parse_policy(r#"{"noGoBackBelow":"15.0.2"}"#).unwrap();
        assert_eq!(
            merge_policies(&base, &stricter, "15.1.0")
                .no_go_back_below
                .as_deref(),
            Some("15.0.2")
        );

        // A future release raising noGoBackBelow on main (e.g. 15.3.0) must not block 15.1.0,
        // while any newly withdrawn version in that policy still takes effect.
        let future =
            parse_policy(r#"{"noGoBackBelow":"15.3.0","withdrawnVersions":["15.0.1"]}"#).unwrap();
        let merged_future = merge_policies(&base, &future, "15.1.0");
        assert_eq!(merged_future.no_go_back_below.as_deref(), Some("14.3.0"));
        assert!(merged_future.withdrawn_versions.contains("15.0.0"));
        assert!(merged_future.withdrawn_versions.contains("15.0.1"));
    }
}
