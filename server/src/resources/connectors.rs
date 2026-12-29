//! The CONNECTORS rows of a Resources snapshot: one per connector (an MCP server program), with
//! the copies every chat's agent started and what they take together.
//!
//! CDXC:Resources 2026-12-28 DECISION:
//! User (S859 "Connectors use less memory when many chats are open"): Resources shows how much each connector takes, with the number of copies.
//! CDXC:Resources 2026-12-28 WHY:
//! They come beside `rows`, in `connectors`, and the agent rows keep their full memory with `connectorsMb` as the part these rows show: a desktop or phone from before this reads `rows` alone and stays right, while a new row kind there would fail its whole snapshot. A new client takes `connectorsMb` off an agent row, so nothing is counted twice.
//! SEE-ALSO: apps/desktop/src/app/window/titlebar_panels/resources.rs, server/src/ghostex_cli/resources.rs, apps/mobile/app/src/components/sessions/ComputerResourcesSheet.tsx.

use std::collections::{BTreeMap, HashSet};

use super::model::{
    bytes_to_mb, format_mb_compact, ProcessMember, ResourceChild, ResourceRow, ResourceRowKind,
    SampledProcess,
};
use super::snapshot::{is_agent_binary, is_mcp_helper, plain_process_label};

/// Swapped-out memory a row mentions; less is noise.
const SWAP_SHOW_MIN_MB: f64 = 100.0;
/// The name of the row for Ghostex's own tool servers.
const OWN_NAME: &str = "Ghostex";
/// Programs that only start another one, never a connector's name.
const STARTERS: [&str; 10] = [
    "uv", "uvx", "npm", "npx", "node", "bun", "bunx", "sh", "bash", "cmd",
];

/// The chat a copy belongs to.
pub(super) struct Chat<'a> {
    pub(super) project_id: &'a str,
    pub(super) session_id: &'a str,
    pub(super) title: &'a str,
}

struct ChatCopies<'a> {
    project_id: String,
    session_id: String,
    title: String,
    copies: usize,
    procs: Vec<&'a SampledProcess>,
}

/// Every connector's copies, gathered chat by chat.
#[derive(Default)]
pub(super) struct Connectors<'a> {
    by_name: BTreeMap<String, Vec<ChatCopies<'a>>>,
}

fn sum(procs: &[&SampledProcess], of: impl Fn(&SampledProcess) -> u64) -> f64 {
    bytes_to_mb(procs.iter().map(|proc| of(proc)).sum())
}

fn program(proc: &SampledProcess) -> &str {
    proc.exe_name.trim_end_matches(".exe")
}

/// `ghostex-mcp`, or the `ghostex` CLI as `connectors mcp` or `tools mcp` (chats from before
/// `ghostex-mcp`, and installs without it).
pub(super) fn is_ghostex_tool_server(proc: &SampledProcess) -> bool {
    let mut words = proc.command.split_whitespace().skip(1);
    match program(proc) {
        "ghostex-mcp" => true,
        "ghostex" | "gx" => matches!(
            (words.next(), words.next()),
            (Some("connectors" | "tools"), Some("mcp")) | (Some("connectors"), Some("relay"))
        ),
        _ => false,
    }
}

/// The connector a relay stands in for (server/agent-tools/src/relay.rs): its row counts the relay
/// and, while it runs, the program.
fn relayed_name(proc: &SampledProcess) -> Option<&str> {
    let mut words = proc.command.split_whitespace().skip(1);
    if !is_ghostex_tool_server(proc)
        || words.next() != Some("connectors")
        || words.next() != Some("relay")
    {
        return None;
    }
    words.find(|word| *word == "--name")?;
    words.next()
}

/// `sh -c …`: a command the agent runs, whatever words are in it.
fn is_shell_command(proc: &SampledProcess) -> bool {
    matches!(program(proc), "sh" | "bash" | "zsh" | "fish" | "dash")
        && proc
            .command
            .split_whitespace()
            .nth(1)
            .is_some_and(|word| word.starts_with('-') && word.contains('c'))
}

/// An MCP server, for a process an agent started itself: by its program or an `mcp` argument.
fn is_connector(proc: &SampledProcess) -> bool {
    if matches!(program(proc), "ghostex" | "gx") {
        return is_ghostex_tool_server(proc);
    }
    !is_shell_command(proc)
        && (is_mcp_helper(proc)
            || proc
                .command
                .split_whitespace()
                .skip(1)
                .any(|word| word == "mcp"))
}

/// `awslabs.aws-api-mcp-server@latest` as `awslabs.aws-api`.
fn plain_name(label: &str) -> String {
    let name = label.trim_end_matches(".exe");
    let name = name.rsplit('/').next().unwrap_or(name);
    let name = match name.find('@') {
        Some(at) if at > 0 => &name[..at],
        _ => name,
    };
    let short = ["-mcp-server", "_mcp_server", "-mcp", "_mcp"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .or_else(|| {
            ["mcp-server-", "mcp_server_", "mcp-"]
                .iter()
                .find_map(|start| name.strip_prefix(start))
        })
        .filter(|short| !short.is_empty());
    short.unwrap_or(name).to_string()
}

/// What a copy is called: its own program, not the `uvx` or `npx` that started it.
fn name_of(copy: &[&SampledProcess]) -> String {
    if let Some(name) = copy.first().and_then(|root| relayed_name(root)) {
        return plain_name(name);
    }
    if copy
        .first()
        .is_some_and(|root| is_ghostex_tool_server(root))
    {
        return OWN_NAME.to_string();
    }
    copy.iter()
        .map(|proc| plain_process_label(proc))
        .find(|label| !STARTERS.contains(&label.trim_end_matches(".exe")))
        .or_else(|| copy.first().map(|proc| plain_process_label(proc)))
        .map(|label| plain_name(&label))
        .unwrap_or_default()
}

impl<'a> Connectors<'a> {
    /// Takes the connector copies out of one chat's processes and returns their pids.
    pub(super) fn gather(
        &mut self,
        chat: Chat<'_>,
        procs: &[&'a SampledProcess],
        agent_pid: Option<u32>,
    ) -> HashSet<u32> {
        // A Native chat's `acp-host` starts the agent, which may be a script under Node with `mcp` in
        // its arguments: what the host starts is the agent, and only what an agent starts counts.
        let hosts: HashSet<u32> = procs
            .iter()
            .filter(|proc| crate::acp::is_acp_host_command(&proc.command))
            .map(|proc| proc.pid)
            .collect();
        let agents: HashSet<u32> = procs
            .iter()
            .filter(|proc| is_agent_binary(proc) || hosts.contains(&proc.ppid))
            .map(|proc| proc.pid)
            .chain(agent_pid.filter(|pid| !hosts.contains(pid)))
            .collect();
        let mut taken = HashSet::new();
        for root in procs
            .iter()
            .filter(|proc| agents.contains(&proc.ppid) && !agents.contains(&proc.pid))
            .filter(|proc| is_connector(proc))
        {
            let mut copy: Vec<&SampledProcess> = vec![root];
            taken.insert(root.pid);
            let mut next = 0;
            while let Some(parent) = copy.get(next).map(|proc| proc.pid) {
                next += 1;
                for child in procs {
                    if child.ppid == parent && taken.insert(child.pid) {
                        copy.push(child);
                    }
                }
            }
            let chats = self.by_name.entry(name_of(&copy)).or_default();
            match chats.last_mut().filter(|last| {
                last.project_id == chat.project_id && last.session_id == chat.session_id
            }) {
                Some(last) => {
                    last.copies += 1;
                    last.procs.extend(copy);
                }
                None => chats.push(ChatCopies {
                    project_id: chat.project_id.to_string(),
                    session_id: chat.session_id.to_string(),
                    title: chat.title.to_string(),
                    copies: 1,
                    procs: copy,
                }),
            }
        }
        taken
    }

    /// The rows, the one that takes the most first, counting what the system swapped out.
    pub(super) fn into_rows(self) -> Vec<ResourceRow> {
        let mut rows: Vec<ResourceRow> = self
            .by_name
            .into_iter()
            .map(|(name, chats)| row(&name, chats))
            .collect();
        rows.sort_by(|a, b| {
            (b.memory_mb + b.swap_mb)
                .total_cmp(&(a.memory_mb + a.swap_mb))
                .then_with(|| a.title.cmp(&b.title))
        });
        rows
    }
}

fn copies_text(copies: usize) -> String {
    if copies == 1 {
        "1 copy".to_string()
    } else {
        format!("{copies} copies")
    }
}

fn row(name: &str, chats: Vec<ChatCopies<'_>>) -> ResourceRow {
    let all: Vec<&SampledProcess> = chats.iter().flat_map(|chat| chat.procs.clone()).collect();
    let swap_mb = sum(&all, |proc| proc.swap_bytes);
    let mut subtitle = copies_text(chats.iter().map(|chat| chat.copies).sum());
    if swap_mb >= SWAP_SHOW_MIN_MB {
        subtitle = format!("{subtitle} · {} in swap", format_mb_compact(swap_mb));
    }
    let mut children: Vec<ResourceChild> = chats
        .into_iter()
        .map(|chat| {
            let swap_mb = sum(&chat.procs, |proc| proc.swap_bytes);
            ResourceChild {
                label: chat.title,
                subtitle: (chat.copies > 1).then(|| copies_text(chat.copies)),
                pid: None,
                cpu: Some(chat.procs.iter().map(|proc| proc.cpu).sum()),
                memory_mb: sum(&chat.procs, |proc| proc.memory_bytes),
                swap_mb: (swap_mb > 0.0).then_some(swap_mb),
                safe_to_clean: None,
                connector: false,
                owner_project_id: Some(chat.project_id),
                owner_session_id: Some(chat.session_id),
            }
        })
        .collect();
    children.sort_by(|a, b| {
        b.memory_mb
            .total_cmp(&a.memory_mb)
            .then_with(|| a.label.cmp(&b.label))
    });
    ResourceRow {
        id: format!("connector-{name}"),
        kind: ResourceRowKind::App,
        title: name.to_string(),
        subtitle,
        icon: if name == OWN_NAME { "ghostex" } else { "plug" }.to_string(),
        agent_id: None,
        project_id: None,
        project_title: None,
        session_id: None,
        owner_project_id: None,
        owner_session_id: None,
        owner_title: None,
        cpu: Some(all.iter().map(|proc| proc.cpu).sum()),
        memory_mb: sum(&all, |proc| proc.memory_bytes),
        swap_mb,
        connectors_mb: 0.0,
        pids: all.iter().map(|proc| proc.pid).collect(),
        members: all
            .iter()
            .map(|proc| ProcessMember {
                pid: proc.pid,
                start: proc.start,
            })
            .collect(),
        children,
        idle: false,
        native_chat: false,
        has_active_build: false,
        bloated: false,
        can_focus: false,
        can_stop_build: false,
        can_restart_agent: false,
        can_sleep: false,
        can_close: false,
        can_clean_tmp: false,
        can_open_tmp: false,
        stop_tooltip: None,
        restart_tooltip: None,
        clean_tooltip: None,
    }
}
