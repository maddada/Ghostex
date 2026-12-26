//! The sizes each provider offers and Ghostex's about-$ per running hour for them (the picker
//! footer's "≈ $/h", the chip's estimate).

use ghostex_gx_protocol::cloud_box::{CloudBoxSize, CloudPrice, CloudPrices, CloudProviderId};

use crate::run_box::run_sizes;

/// The day the prices here were last read on the services' pages.
pub const PRICES_AS_OF: &str = "2026-12-26";

fn size(
    provider: CloudProviderId,
    vcpus: u64,
    mem_gib: u64,
    usd_per_hour: f64,
    is_default: bool,
) -> CloudBoxSize {
    CloudBoxSize {
        id: CloudBoxSize::id_for(vcpus, mem_gib * 1024),
        provider,
        vcpus,
        mem_mib: mem_gib * 1024,
        label: format!("{vcpus} CPU · {mem_gib} GB"),
        usd_per_hour: Some(usd_per_hour),
        is_default,
    }
}

/// The sizes of one provider, default first.
pub fn sizes(provider: &CloudProviderId) -> Vec<CloudBoxSize> {
    match provider {
        // Docker limits only; it costs nothing.
        CloudProviderId::Local => vec![
            size(CloudProviderId::Local, 2, 4, 0.0, true),
            size(CloudProviderId::Local, 4, 8, 0.0, false),
        ],
        // About-$ from the 2026-11-02 research page (4 vCPU / 8 GiB ≈ $0.034/h).
        // CDXC:CloudBoxes 2026-11-21 WHY: an Instabox sandbox has one fixed size; a create asking
        // for 2 CPU · 4 GB was refused ("sandbox sizes are fixed: this sandbox gets 4 vCPU, 8 GB
        // memory…") after `ghostex cloud sizes` and the pickers had offered it. Only that size is
        // listed, and asking for another is refused before a box is made (`refused_size`).
        CloudProviderId::Instabox => vec![size(CloudProviderId::Instabox, 4, 8, 0.034, true)],
        // Boat's list prices (docs.boat.dev/pricing, 2026-11-02): small, default, large, xlarge.
        CloudProviderId::Boat => vec![
            size(CloudProviderId::Boat, 2, 4, 0.018, false),
            size(CloudProviderId::Boat, 4, 8, 0.036, true),
            size(CloudProviderId::Boat, 8, 16, 0.072, false),
            size(CloudProviderId::Boat, 16, 32, 0.200, false),
        ],
        // Standard shapes with the default disk. Agent 37 bills a month as 730 hours.
        CloudProviderId::Agent37 => vec![
            size(CloudProviderId::Agent37, 2, 4, 4.72 / 730.0, true),
            size(CloudProviderId::Agent37, 4, 8, 9.28 / 730.0, false),
            size(CloudProviderId::Agent37, 4, 16, 15.36 / 730.0, false),
            size(CloudProviderId::Agent37, 4, 32, 27.52 / 730.0, false),
        ],
        CloudProviderId::Other(_) => Vec::new(),
    }
}

/// What `provider` charges for every size Ghostex can ask it for, a chat's box or one that runs
/// commands. None of the services has an API for its prices, so this is fixed text with its date.
///
/// CDXC:CloudBoxes 2026-12-25 DECISION:
/// User: "let ppl know agent 37 has free 1 box 5$ test and list the prices with for each box". Agent
/// 37's own page gives the $5 to a workspace that adds a card, for any of its sizes.
pub fn price_list(provider: &CloudProviderId) -> Option<CloudPrices> {
    let (plan, free, url) = match provider {
        CloudProviderId::Instabox => (
            "Paid from a plan of $20 a month or more, all of it usable as hours.",
            "Free plan: one 4 CPU · 8 GB box with limited use a month; new accounts add a card.",
            "https://instabox.sh/pricing",
        ),
        CloudProviderId::Boat => (
            "Paid from a plan of $20 a month or more, all of it usable as hours.",
            "Free for 7 days with a card: 25 hours, up to 4 CPU · 8 GB.",
            "https://docs.boat.dev/pricing",
        ),
        CloudProviderId::Agent37 => (
            "No plan. Disk is $0.08 per GB a month until the box is deleted.",
            "$5 free once you add a card, which isn't charged: about a month of its smallest box.",
            "https://www.agent37.com/pricing",
        ),
        _ => return None,
    };
    let needs = |vcpus| match (provider, vcpus) {
        (CloudProviderId::Instabox, 8) => Some("$20 plan"),
        (CloudProviderId::Boat, 8) => Some("$100 plan"),
        (CloudProviderId::Boat, 16) => Some("$250 plan"),
        _ => None,
    };
    let mut all: Vec<CloudPrice> = Vec::new();
    let chats = sizes(provider).into_iter().map(|size| {
        let usd = size.usd_per_hour.unwrap_or_default();
        (size.vcpus, size.mem_mib / 1024, usd)
    });
    let runs = run_sizes(provider, false);
    let heavy = (runs.iter()).map(|size| (size.vcpus, size.mem_gib, size.usd_per_hour));
    for (vcpus, mem_gib, usd_per_hour) in chats.chain(heavy) {
        let id = CloudBoxSize::id_for(vcpus, mem_gib * 1024);
        if all.iter().all(|price| price.id != id) {
            all.push(CloudPrice {
                id,
                vcpus,
                mem_mib: mem_gib * 1024,
                label: format!("{vcpus} CPU · {mem_gib} GB"),
                usd_per_hour,
                heavy_work: (1..)
                    .zip(&runs)
                    .find(|(_, run)| (run.vcpus, run.mem_gib) == (vcpus, mem_gib))
                    .map(|(at, _)| at),
                needs: needs(vcpus).map(str::to_string),
            });
        }
    }
    all.sort_by_key(|price| (price.vcpus, price.mem_mib));
    Some(CloudPrices {
        provider: provider.clone(),
        sizes: all,
        plan: plan.to_string(),
        free: free.to_string(),
        as_of: PRICES_AS_OF.to_string(),
        url: url.to_string(),
    })
}

/// A provider's size by id, or its default when `id` is absent or unknown.
pub fn size_or_default(provider: &CloudProviderId, id: Option<&str>) -> Option<CloudBoxSize> {
    let all = sizes(provider);
    id.and_then(|id| all.iter().find(|size| size.id == id).cloned())
        .or_else(|| all.iter().find(|size| size.is_default).cloned())
}

/// Why a size someone asked for by name can't be had at `provider`, or `None` when it's offered.
/// (A size saved earlier on a snapshot or a project still falls back to the default.)
pub fn refused_size(provider: &CloudProviderId, id: &str) -> Option<String> {
    let all = sizes(provider);
    if all.is_empty() || all.iter().any(|size| size.id == id) {
        return None;
    }
    Some(match (provider, all.as_slice()) {
        (CloudProviderId::Instabox, [only]) => format!(
            "Instabox: sandbox sizes are fixed: every box gets {}; leave the size out.",
            only.label
        ),
        _ => format!(
            "There is no {id} size here; the sizes are {}.",
            all.iter()
                .map(|size| size.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

/// About-$ for `seconds` of running at `usd_per_hour`.
pub fn estimate_usd(seconds: u64, usd_per_hour: f64) -> f64 {
    (seconds as f64 / 3600.0) * usd_per_hour
}
