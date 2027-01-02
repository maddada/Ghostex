//! What each service in Settings > Cloud Boxes says: its price and offer in its row, and behind its
//! (i) what is special about it, what is free to try, what a normal box costs, and what our own runs
//! showed. The prices come from `prices.rs`, so a new price there changes these lines and which
//! service is called the cheapest.
//!
//! CDXC:CloudBoxes 2026-12-26 DECISION:
//! User: "let's put an "i" icon next to each one, and the "i" icon needs to explain what each one's special thing is. Agent 37, for example, is like $5 free, things like that. Which one is cheapest? Things like "we found through our runs" or something like this". So at most four short lines each, only facts, and a finding only for a service we really ran.
//!
//! CDXC:AgentBox 2026-12-26 DECISION:
//! User, of AgentBox's text: "The text here about local Docker being free is useless. No one uses this for local [...] you have to talk about the cloud. Compare it against others. [...] not really talk about local", and of the install command in it: "How can they copy an npm command from inside the tooltip?". So its lines compare the clouds it reaches, and no command goes in them.
//!
//! To update: read the pages below, change the words and [`crate::prices::PRICES_AS_OF`].
//! - Instabox: https://instabox.sh/docs/account/pricing, .../docs/machines/auto-pause, and
//!   https://instabox.sh/changelog/free-plan-card.md (the card isn't charged)
//! - Boat: https://docs.boat.dev/pricing
//! - Agent 37: https://www.agent37.com/pricing
//! - AgentBox: https://agent-box.sh/docs, a page per cloud (the user's own account and key; a
//!   stopped Hetzner or DigitalOcean box still bills)
//! - Its clouds' list prices ([`HETZNER`], [`OTHER_CLOUDS`]): https://www.hetzner.com/cloud/cost-optimized
//!   (CX33, in euros without VAT), https://www.digitalocean.com/pricing/droplets (Basic),
//!   https://www.daytona.io/pricing and https://e2b.dev/pricing (both $0.0504 a CPU and $0.0162 a GB
//!   an hour). Vercel (https://vercel.com/docs/sandbox/pricing) bills the processor time really
//!   used, so it has no price for a size.
//!
//! Our runs, 24 to 26 December 2026, all of them builds of Ghostex:
//! - A new box from our saved image: Agent 37 in 1 to 6 seconds (36 of 36); Instabox about half a
//!   minute in the middle case of 92 (8 seconds to almost 4 minutes, longer with a larger disk).
//! - The same build of Ghostex's web app, middle case: Instabox (8 CPU, 16 GB) 231 seconds in 15
//!   runs, Agent 37 (4 CPU, 16 GB, its VM type) 319 seconds in 7 runs. With the disk that is half a
//!   cent on both.
//! - AgentBox: run in Docker only, never on its clouds, so it has no such line either.
//! - Boat: never run, so it has no such line.
use ghostex_gx_protocol::cloud_box::{CloudBoxSize, CloudProviderId, ServiceAbout};

use crate::prices::sizes;
use crate::run_box::run_sizes;

const PAID: [CloudProviderId; 3] = [
    CloudProviderId::Instabox,
    CloudProviderId::Boat,
    CloudProviderId::Agent37,
];

/// The clouds AgentBox reaches that have a price for [`NORMAL`], per hour: the cheapest, then the
/// others.
const HETZNER: &str = "€0.014";
const OTHER_CLOUDS: &str = "DigitalOcean $0.071, Daytona and E2B $0.331";

/// The box the services are compared by: all three have this size.
const NORMAL: (u64, u64) = (4, 8);

fn normal_price(provider: &CloudProviderId) -> Option<f64> {
    let id = CloudBoxSize::id_for(NORMAL.0, NORMAL.1 * 1024);
    sizes(provider)
        .into_iter()
        .find(|size| size.id == id)?
        .usd_per_hour
}

/// The least a box with 8 CPUs costs, the size for builds and tests.
fn eight_cpu_price(provider: &CloudProviderId) -> Option<f64> {
    run_sizes(provider, false)
        .into_iter()
        .filter(|size| size.vcpus == 8)
        .map(|size| size.usd_per_hour)
        .min_by(f64::total_cmp)
}

fn is_cheapest(provider: &CloudProviderId, price: fn(&CloudProviderId) -> Option<f64>) -> bool {
    price(provider).is_some_and(|own| {
        (PAID.iter().filter(|other| *other != provider))
            .filter_map(price)
            .all(|other| own < other)
    })
}

/// The biggest box of the three, when it is this service's.
fn biggest(provider: &CloudProviderId) -> Option<CloudBoxSize> {
    let top = |provider: &CloudProviderId| sizes(provider).into_iter().max_by_key(|s| s.vcpus);
    let own = top(provider)?;
    (PAID.iter().filter(|other| *other != provider))
        .filter_map(top)
        .all(|other| own.vcpus > other.vcpus)
        .then_some(own)
}

/// At most four lines, each short enough to be read at a glance: the user on this page's rows, "bro
/// way too much text under them wtf?".
fn about(provider: &CloudProviderId) -> Vec<String> {
    let (plan, rest): (&str, &[&str]) = match provider {
        CloudProviderId::Instabox => (
            "Plans from $20 a month.",
            &[
                "Free plan: one 4 CPU box. The card isn't charged.",
                "In our runs: ready in about 30 seconds, built our web app in 4 minutes on 8 CPUs.",
            ],
        ),
        CloudProviderId::Boat => (
            "Plans from $20 a month.",
            &[
                "Free for 7 days with a card: 25 hours.",
                "Stopping a box ends its programs but keeps its files.",
            ],
        ),
        CloudProviderId::Agent37 => (
            "No plan.",
            &[
                "$5 free once you add a card, which isn't charged.",
                "Disk costs money until you delete the box.",
                "In our runs: ready in about 5 seconds, built our web app in 5 minutes on 4 CPUs.",
            ],
        ),
        CloudProviderId::Other(id) if id == crate::agentbox::PROVIDER => {
            let agent37 = normal_price(&CloudProviderId::Agent37)
                .map(|usd| format!(" Agent 37 is ${usd:.3}."))
                .unwrap_or_default();
            return vec![
                "Hetzner, DigitalOcean, Daytona, Vercel and E2B.".to_string(),
                format!(
                    "{} CPU · {} GB an hour: Hetzner {HETZNER}, {OTHER_CLOUDS}.{agent37}",
                    NORMAL.0, NORMAL.1
                ),
                "$200 free on Daytona without a card. Hetzner bills stopped boxes too.".to_string(),
                "For chats only, with your agent and git sign-ins.".to_string(),
            ];
        }
        _ => return Vec::new(),
    };
    let mut lines = Vec::new();
    if let Some(usd) = eight_cpu_price(provider).filter(|_| is_cheapest(provider, eight_cpu_price))
    {
        lines.push(format!("Cheapest for 8 CPUs: ${usd:.3} an hour."));
    }
    if let Some(size) = biggest(provider) {
        lines.push(format!("The biggest box here: {}.", size.label));
    }
    if let Some(usd) = normal_price(provider) {
        let size = format!("{} CPU · {} GB: ${usd:.3} an hour.", NORMAL.0, NORMAL.1);
        let cheapest = is_cheapest(provider, normal_price);
        let start = if cheapest { "Cheapest for " } else { "" };
        lines.push(format!("{start}{size} {plan}"));
    }
    lines.extend(rest.iter().map(|line| line.to_string()));
    lines
}

/// One line for someone who hasn't connected the service: what is free, and what it takes then.
fn offer(provider: &CloudProviderId) -> &'static str {
    match provider {
        CloudProviderId::Instabox => {
            "Free plan with one box and a card, which isn't charged. Then from $20 a month."
        }
        CloudProviderId::Boat => "Free for 7 days with a card. Then from $20 a month.",
        CloudProviderId::Agent37 => "$5 free with a card, which isn't charged. No plan needed.",
        CloudProviderId::Other(id) if id == crate::agentbox::PROVIDER => {
            "Free tool for your own server or five more clouds."
        }
        _ => "",
    }
}

/// The price beside the service's name, and which box it is for.
fn price(provider: &CloudProviderId) -> (String, String) {
    let normal = format!("{} CPU · {} GB", NORMAL.0, NORMAL.1);
    match provider {
        CloudProviderId::Other(id) if id == crate::agentbox::PROVIDER => (
            format!("from {HETZNER} an hour"),
            format!("{normal} at Hetzner"),
        ),
        _ => match normal_price(provider) {
            Some(usd) if is_cheapest(provider, normal_price) => {
                (format!("${usd:.3} an hour"), format!("{normal}, cheapest"))
            }
            Some(usd) => (format!("${usd:.3} an hour"), normal),
            None => Default::default(),
        },
    }
}

/// Every service the page lists.
pub fn all() -> Vec<ServiceAbout> {
    (PAID.into_iter())
        .chain([CloudProviderId::Other(
            crate::agentbox::PROVIDER.to_string(),
        )])
        .map(|provider| {
            let (price, price_of) = price(&provider);
            ServiceAbout {
                lines: about(&provider),
                offer: offer(&provider).to_string(),
                price,
                price_of,
                provider,
            }
        })
        .collect()
}
