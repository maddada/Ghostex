//! Every computer's icon: the one picked for it, else its system's logo.
//!
//! CDXC:RemoteMachines 2026-11-12 DECISION:
//! User: "please show the machine icon on all sessions in the sidebar even local ones when we hav multiple machines connected. i want each machine to please have a different icon but i'm not able to set this so far. pls fix. no need to show WN for short machine name i just want different icon that i can pick per machine in settings". A computer's mark is an icon, picked per computer in Settings > Devices from [`COMPUTER_ICONS`], and drawn with no short name beside it (its full name is in the tooltip). The pick is kept on the computer itself, by its gxserver (server/src/computer_icon.rs), so every desktop and phone that reaches it shows the same icon. This supersedes the short names of 2026-11-06 (machine_short_names.rs) as the computer's mark.
//!
//! CDXC:RemoteMachines 2026-11-14 DECISION:
//! User: "why can't i set apple logo here for my mac? ... also same for arch logo and windows logos, we need to show all the logos in the picker for machine icons pls. And we need to be smarter about the icon shown". The picker offers the systems' logos (Apple, Windows, Tux and the Linux distributions in [`COMPUTER_ICONS`]) before the plain icons, and a computer with no pick wears its own system's logo, its Linux distribution's where its gxserver can tell ([`system_logo`]), not the laptop or desktop its kind gave it on 2026-11-12. Kind is left only for a computer whose system is unknown.
//!
//! CDXC:RemoteMachines 2026-11-16 DECISION:
//! User: a Linux computer with no pick "should show its distro's icon (Arch, Ubuntu, Fedora, Debian, Linux Mint, Pop!_OS, openSUSE, Manjaro, NixOS, CachyOS, EndeavourOS, Omarchy uses Arch's, others fall back to the penguin)", as "proper, recognisable monochrome logo glyphs", not letters in squares. The distributions Tabler draws no logo for wear Simple Icons' glyphs (CC0; NixOS's is CC-BY-4.0, credited in THIRD_PARTY_NOTICES.md), scaled into the 18px box the Tabler outlines fill so they sit at the same size. A derivative with its own logo now wears it (Manjaro, EndeavourOS, CachyOS and Pop!_OS no longer wear Arch's or Ubuntu's); a derivative without one still wears its parent's, through `ID_LIKE`.
//!
//! CDXC:RemoteMachines 2026-12-24 DECISION:
//! User, of the Arch icon beside the Apple one with letters: "just make the size of the os icons without the text same as the ones with the text on top of them ... needs to match the apple logo size in height. same for all other icons for machines need to have same size basically". Every computer icon, with letters or not, is drawn at one size (`ComputerGlyph` in the desktop's lettered_mark.rs, `ComputerIconGlyph` on the phone), and its drawing in `titlebar/computers/` has a viewBox cut so its longest side is as long as the Apple logo is high. They are copies: the same drawings in `titlebar/` keep their own box for everything that is not a computer. The phone's drawings carry the same viewBoxes.
//! SEE-ALSO: server/src/computer_icon.rs (where it is kept), apps/desktop/src/app/gx_store/computer_icons.rs (the desktop's copy of every computer's), apps/desktop/src/app/native_sidebar/machines.rs (the computers row), native_sidebar/threads.rs (`computer_badge`), the phone's src/machines/computerIcons.ts and src/components/sessions/computerIconPaths.ts (its copy of the list and drawings).

/// One icon a computer can wear: its id (what gxserver keeps), its name in the picker, and its
/// drawing among the app's `titlebar/computers/` icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComputerIcon {
    pub id: &'static str,
    pub label: &'static str,
    pub asset: &'static str,
}

const fn icon(id: &'static str, label: &'static str, asset: &'static str) -> ComputerIcon {
    ComputerIcon { id, label, asset }
}

/// The icons Settings offers, in the picker's order.
pub const COMPUTER_ICONS: [ComputerIcon; 33] = [
    icon("apple", "Apple", "titlebar/computers/brand-apple.svg"),
    icon("windows", "Windows", "titlebar/computers/brand-windows.svg"),
    icon("linux", "Linux", "titlebar/computers/brand-linux.svg"),
    icon("ubuntu", "Ubuntu", "titlebar/computers/brand-ubuntu.svg"),
    icon("debian", "Debian", "titlebar/computers/brand-debian.svg"),
    icon("fedora", "Fedora", "titlebar/computers/brand-fedora.svg"),
    icon("arch", "Arch Linux", "titlebar/computers/brand-arch.svg"),
    icon("manjaro", "Manjaro", "titlebar/computers/brand-manjaro.svg"),
    icon(
        "endeavouros",
        "EndeavourOS",
        "titlebar/computers/brand-endeavouros.svg",
    ),
    icon("cachyos", "CachyOS", "titlebar/computers/brand-cachyos.svg"),
    icon("mint", "Linux Mint", "titlebar/computers/brand-mint.svg"),
    icon("popos", "Pop!_OS", "titlebar/computers/brand-popos.svg"),
    icon(
        "opensuse",
        "openSUSE",
        "titlebar/computers/brand-opensuse.svg",
    ),
    icon("nixos", "NixOS", "titlebar/computers/brand-nixos.svg"),
    icon("redhat", "Red Hat", "titlebar/computers/brand-redhat.svg"),
    icon("laptop", "Laptop", "titlebar/computers/device-laptop.svg"),
    icon(
        "desktop",
        "Desktop",
        "titlebar/computers/device-desktop.svg",
    ),
    icon("server", "Server", "titlebar/computers/server.svg"),
    icon("cloud", "Cloud", "titlebar/computers/cloud.svg"),
    icon("terminal", "Terminal", "titlebar/computers/terminal-2.svg"),
    icon("cpu", "Chip", "titlebar/computers/cpu.svg"),
    icon("database", "Database", "titlebar/computers/database.svg"),
    icon("home", "House", "titlebar/computers/home.svg"),
    icon("building", "Building", "titlebar/computers/building.svg"),
    icon("briefcase", "Work", "titlebar/computers/briefcase.svg"),
    icon("world", "Globe", "titlebar/computers/world.svg"),
    icon("bolt", "Lightning", "titlebar/computers/bolt.svg"),
    icon("star", "Star", "titlebar/computers/star.svg"),
    icon("moon", "Moon", "titlebar/computers/moon.svg"),
    icon("leaf", "Leaf", "titlebar/computers/leaf.svg"),
    icon("rocket", "Rocket", "titlebar/computers/rocket.svg"),
    icon("flask", "Flask", "titlebar/computers/flask.svg"),
    icon("coffee", "Coffee", "titlebar/computers/coffee.svg"),
];

/// The icon with this id, when it is one of [`COMPUTER_ICONS`].
pub fn computer_icon(id: &str) -> Option<&'static ComputerIcon> {
    let id = id.trim();
    COMPUTER_ICONS.iter().find(|icon| icon.id == id)
}

/// What gxserver can tell of the computer it runs on: it has a battery (a laptop) or not.
pub const COMPUTER_KIND_LAPTOP: &str = "laptop";
pub const COMPUTER_KIND_DESKTOP: &str = "desktop";

/// The logo of a Linux distribution, from `/etc/os-release`'s `ID` and `ID_LIKE` (a derivative
/// without a logo of its own wears its parent's), else Tux.
pub fn linux_distribution_logo(id: &str, id_like: &str) -> &'static str {
    fn logo(name: &str) -> Option<&'static str> {
        let name = name.trim().trim_matches('"').to_ascii_lowercase();
        match name.as_str() {
            "ubuntu" => Some("ubuntu"),
            "debian" | "raspbian" => Some("debian"),
            "fedora" => Some("fedora"),
            // Omarchy is Arch with a desktop set up, and wears Arch's logo.
            "arch" | "archarm" | "archlinux" | "omarchy" => Some("arch"),
            "manjaro" | "manjaro-arm" => Some("manjaro"),
            "endeavouros" => Some("endeavouros"),
            "cachyos" => Some("cachyos"),
            "linuxmint" | "lmde" => Some("mint"),
            "pop" | "pop-os" | "popos" => Some("popos"),
            "nixos" => Some("nixos"),
            "rhel" | "centos" | "rocky" | "almalinux" => Some("redhat"),
            // `opensuse-tumbleweed`, `opensuse-leap`, `opensuse-microos`, and `suse` in ID_LIKE.
            name if name == "suse" || name == "sles" || name.starts_with("opensuse") => {
                Some("opensuse")
            }
            _ => None,
        }
    }
    // A derivative names its parents nearest first (Linux Mint: "ubuntu debian").
    logo(id)
        .or_else(|| id_like.split_whitespace().find_map(logo))
        .unwrap_or("linux")
}

/// [`linux_distribution_logo`] of an `os-release` file's text (`/etc/os-release`).
pub fn linux_distribution_logo_from_os_release(release: &str) -> &'static str {
    let field = |name: &str| {
        release
            .lines()
            .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_default()
            .trim()
            .trim_matches(|quote| quote == '"' || quote == '\'')
            .to_string()
    };
    linux_distribution_logo(&field("ID"), &field("ID_LIKE"))
}

/// The logo (an id in [`COMPUTER_ICONS`]) a computer with no pick wears: its system's
/// (`macos`, `windows`, `linux`), and for Linux its distribution's when known (`linux_logo`, from
/// [`linux_distribution_logo`]).
pub fn system_logo(system: Option<&str>, linux_logo: Option<&str>) -> Option<&'static str> {
    match system? {
        "windows" => Some("windows"),
        "macos" => Some("apple"),
        "linux" => Some(
            linux_logo
                .and_then(computer_icon)
                .map_or("linux", |icon| icon.id),
        ),
        _ => None,
    }
}

/// A system logo's drawing in the plain 24px box its neighbours in a row of icons have, for a place
/// that names the system and not a computer; `None` for an icon that is no system's.
pub fn system_logo_asset(logo: &str) -> Option<&'static str> {
    Some(match logo {
        "apple" => "titlebar/brand-apple.svg",
        "windows" => "titlebar/brand-windows.svg",
        "linux" => "titlebar/brand-linux.svg",
        "ubuntu" => "titlebar/brand-ubuntu.svg",
        "debian" => "titlebar/brand-debian.svg",
        "fedora" => "titlebar/brand-fedora.svg",
        "arch" => "titlebar/brand-arch.svg",
        "manjaro" => "titlebar/brand-manjaro.svg",
        "endeavouros" => "titlebar/brand-endeavouros.svg",
        "cachyos" => "titlebar/brand-cachyos.svg",
        "mint" => "titlebar/brand-mint.svg",
        "popos" => "titlebar/brand-popos.svg",
        "opensuse" => "titlebar/brand-opensuse.svg",
        "nixos" => "titlebar/brand-nixos.svg",
        "redhat" => "titlebar/brand-redhat.svg",
        _ => return None,
    })
}

/// The drawing a computer wears: the picked icon, else the system logo its gxserver named
/// (`logo`, which knows its Linux distribution and that a WSL computer is Windows), else its
/// system's logo (`windows`, `macos`, `linux`), else its kind's (`laptop`, `desktop`), else the
/// desktop.
pub fn computer_icon_asset(
    picked: Option<&str>,
    logo: Option<&str>,
    kind: Option<&str>,
    system: Option<&str>,
) -> &'static str {
    picked
        .and_then(computer_icon)
        .or_else(|| logo.and_then(computer_icon))
        .or_else(|| system_logo(system, None).and_then(computer_icon))
        .or_else(|| kind.and_then(computer_icon))
        .map_or("titlebar/computers/device-desktop.svg", |icon| icon.asset)
}
