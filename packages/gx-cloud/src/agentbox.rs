//! AgentBox (agent-box.sh, `@madarco/agentbox`): a free command that makes boxes in Docker, on this
//! computer or on a server of the user's own. For Ghostex it is a service without an account, a key
//! or a price. Its chats are older than Cloud Boxes and live in `server/src/agentbox/`; this is what
//! `ghostex cloud run --on agentbox` needs. gxserver runs what this module builds
//! (`server/src/agentbox/run_boxes.rs`).

use ghostex_gx_protocol::cloud_box::CloudProviderId;

use crate::run_box::RunSize;

pub const PROVIDER: &str = "agentbox";
/// The version Ghostex's commands were tried with, and the one its Install asks npm for. An older one
/// is refused; a newer one is used until it no longer takes a command ([`changed`]).
///
/// CDXC:AgentBox 2026-12-25 WHY: AgentBox is before 1.0, and three of its last releases changed
/// commands or settings. When this moves, make, start and delete a box with the new one first.
pub const TESTED_VERSION: &str = "0.38.0";
/// The image every box starts from. Its tag is another on a server than here.
pub const IMAGE: &str = "agentbox/box";
/// The ordinary user of a box, and its folder.
pub const USER: &str = "vscode";
pub const USER_HOME: &str = "/home/vscode";

/// The volumes AgentBox mounts in every box alike.
pub const SHARED_FOLDERS: [&str; 2] = [
    "/home/vscode/.vscode-server/extensions",
    "/home/vscode/.cursor-server/extensions",
];

/// The exact text the user's own click types into a terminal.
pub fn install_command() -> String {
    format!("npm install -g @madarco/agentbox@{TESTED_VERSION}")
}

/// Whose Docker a box runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Computer,
    /// A server the user added to AgentBox, by the name they gave it there.
    Server(String),
}

/// The place `--on` names: `agentbox`, or `agentbox:<server>`. `None` for every other service.
pub fn place(provider: &CloudProviderId) -> Option<Place> {
    let CloudProviderId::Other(name) = provider else {
        return None;
    };
    match name.strip_prefix(PROVIDER)? {
        "" => Some(Place::Computer),
        server => {
            let server = server.strip_prefix(':')?;
            is_server_name(server).then(|| Place::Server(server.to_string()))
        }
    }
}

/// Whether `provider` is AgentBox, wherever its boxes run.
pub fn is(provider: &CloudProviderId) -> bool {
    provider.as_str().split(':').next() == Some(PROVIDER)
}

/// AgentBox's own rule for a server's name.
pub fn is_server_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|first: char| first.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

impl Place {
    pub fn label(&self) -> String {
        match self {
            Self::Computer => "AgentBox on this computer".to_string(),
            Self::Server(name) => format!("AgentBox on your server {name}"),
        }
    }

    /// Why its boxes are $0 in Ghostex.
    pub fn price(&self) -> &'static str {
        match self {
            Self::Computer => "free",
            Self::Server(_) => "Ghostex doesn't know your server's price, so it isn't counted",
        }
    }
}

/// The Docker container of the box `name`.
pub fn container(name: &str) -> String {
    format!("agentbox-{name}")
}

/// Half of what Docker has, so the computer stays usable. `info` is Docker's `NCPU MemTotal`.
pub fn half_of(info: &str) -> Option<RunSize> {
    let mut numbers = info.split_whitespace().map(|word| word.parse::<u64>().ok());
    let (cpus, bytes) = (numbers.next()??, numbers.next()??);
    Some(RunSize {
        vcpus: (cpus / 2).max(1),
        mem_gib: (bytes / 2).div_ceil(1 << 30).max(1),
        usd_per_hour: 0.0,
        disk_gb: 0,
        kind: None,
    })
}

/// Makes a box with nothing in it: `folder` is an empty one, so no project, `agentbox.yaml` or
/// `.env` file reaches AgentBox. A server's box has no limits; the server is the user's to share.
pub fn create_args(name: &str, folder: &str, place: &Place, size: &RunSize) -> Vec<String> {
    let mut args: Vec<String> = [
        "create",
        "-y",
        "--workspace",
        folder,
        "--name",
        name,
        "--carry",
        "skip",
        "--no-skills",
        "--no-mcp",
        "--no-credential-sync",
        "--no-portless",
        "--no-vnc",
        "--provider",
    ]
    .map(str::to_string)
    .to_vec();
    match place {
        Place::Computer => args.extend([
            "docker".to_string(),
            "--cpus".to_string(),
            size.vcpus.to_string(),
            "--memory".to_string(),
            format!("{}g", size.mem_gib),
        ]),
        Place::Server(server) => args.push(format!("docker:{server}")),
    }
    args
}

/// The settings of the AgentBox home Ghostex keeps for these boxes.
pub fn settings(helper_port: u16) -> String {
    format!(
        "schema: 1\nrelay:\n  port: {helper_port}\nupdate:\n  check: false\nssh:\n  autoConfig: false\nbox:\n  vnc: false\n  credentialSync: false\n  autoApproveHostActions: false\n  autoApproveSafeHostActions: false\n"
    )
}

/// The Docker volumes only this box used, which AgentBox leaves behind when it deletes one. `mounts`
/// is Docker's list of them, where a folder of the computer has no name.
pub fn own_volumes(mounts: &str) -> Vec<String> {
    let mounts: Vec<serde_json::Value> = serde_json::from_str(mounts.trim()).unwrap_or_default();
    mounts
        .iter()
        .filter_map(|mount| mount.get("Name")?.as_str())
        .filter(|name| {
            *name != "agentbox-docker-cache"
                && [
                    "agentbox-docker-",
                    "agentbox-vscode-server-",
                    "agentbox-cursor-server-",
                ]
                .iter()
                .any(|own| name.starts_with(own))
        })
        .map(str::to_string)
        .collect()
}

/// Why AgentBox can't be used in the version `--version` printed.
pub fn too_old(printed: &str) -> Option<String> {
    let parts = |version: &str| -> Option<Vec<u64>> {
        let version = version.trim().trim_start_matches('v');
        let version = version.split(['-', '+']).next()?;
        let parts: Vec<u64> = version
            .split('.')
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        (parts.len() == 3).then_some(parts)
    };
    let found = printed.lines().rev().find_map(parts);
    let needed = parts(TESTED_VERSION);
    if found.is_some() && found >= needed {
        return None;
    }
    let found = found.map_or("a version Ghostex can't read".to_string(), |parts| {
        format!("{}.{}.{}", parts[0], parts[1], parts[2])
    });
    Some(format!(
        "This computer has AgentBox {found}, and Ghostex needs {TESTED_VERSION} or newer. The user updates it with `{}`.",
        install_command()
    ))
}

/// What to say when AgentBox doesn't know a command or an option Ghostex gave it.
pub fn changed(said: &str) -> Option<String> {
    let line = said
        .lines()
        .map(str::trim)
        .find(|line| line.contains("unknown option") || line.contains("unknown command"))?;
    Some(format!(
        "This version of AgentBox changed its commands ({line}). Ghostex works with {TESTED_VERSION}: update Ghostex, or the user goes back with `{}`.",
        install_command()
    ))
}
