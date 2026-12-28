//! The Codex a chat runs in: one shared with other chats, or one of its own.

use std::io::Read;

use super::codex_share;
use super::*;

/// What a chat needs to run in a shared Codex.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) struct CodexShare {
    pub(super) spec: codex_share::ShareSpec,
    /// This chat's flags and variables, for its conversation's `config`.
    pub(super) config: Map<String, Value>,
    /// Set once this chat must not share again ([`CodexSpawnConfig::stop_sharing`]).
    given_up: AtomicBool,
}

impl CodexShare {
    pub(super) fn new(spec: codex_share::ShareSpec, config: Map<String, Value>) -> Self {
        Self {
            spec,
            config,
            given_up: AtomicBool::new(false),
        }
    }
}

/// What the chat needs to share its Codex, or `None` for one of its own; the host's terminal says
/// why.
pub(super) fn share_of_chat(
    chat: &codex_share::ChatFacts,
    flags: &[String],
    connector_envs: &[(String, String)],
) -> Option<CodexShare> {
    let why = match codex_share::share_or_own(chat) {
        codex_share::Sharing::Own(why) => why,
        codex_share::Sharing::Shared(spec) => {
            match codex_share::per_chat_config(flags, connector_envs, chat.envs) {
                Some(config) => return Some(CodexShare::new(spec, config)),
                None => "one of its settings only works on Codex's command line".to_string(),
            }
        }
    };
    println!("[Codex Native] This chat has a Codex of its own: {why}.");
    None
}

impl CodexSpawnConfig {
    /// CDXC:AgentProviders 2026-12-28 WHY:
    /// A chat that makes Codex crash would take the others down each time it starts again. So a chat whose shared Codex crashed twice within ten minutes goes on in one of its own: every chat of that program does, and only the one at fault keeps crashing.
    pub(super) fn stop_sharing(&self) {
        if let Some(share) = self.share.as_ref() {
            share.given_up.store(true, Ordering::Release);
        }
    }
}

pub(super) enum CodexAgent {
    Own {
        child: Child,
        lifetime: super::child_lifetime::ChildLifetime,
    },
    #[cfg(unix)]
    Shared(codex_share::ShareLink),
}

impl CodexAgent {
    pub(super) fn is_shared(&self) -> bool {
        !matches!(self, Self::Own { .. })
    }

    /// The process that is this chat's alone; 0 in a shared Codex.
    pub(super) fn child_pid(&self) -> u32 {
        match self {
            Self::Own { child, .. } => child.id(),
            #[cfg(unix)]
            Self::Shared(_) => 0,
        }
    }

    /// For the host's state: which shared Codex, and which run of this chat in it.
    pub(super) fn shared_json(&self) -> Option<Value> {
        match self {
            Self::Own { .. } => None,
            #[cfg(unix)]
            Self::Shared(link) => Some(json!({
                "codexPid": link.codex_pid,
                "hostPid": std::process::id(),
                "linkedAtMs": link.linked_at_ms,
            })),
        }
    }

    pub(super) fn exit_of_failed_start(&mut self, error: &str) -> Option<std::process::ExitStatus> {
        match self {
            Self::Own { child, .. } => super::startup_error::exit_of_failed_start(child, error),
            #[cfg(unix)]
            Self::Shared(_) => None,
        }
    }
}

/// A Codex to talk to; `stderr` only of one of the chat's own.
pub(super) struct StartedCodex {
    pub(super) agent: CodexAgent,
    pub(super) stdin: Box<dyn Write + Send>,
    pub(super) stdout: Box<dyn Read + Send>,
    pub(super) stderr: Option<std::process::ChildStderr>,
}

/// Joins the shared Codex this chat may use, else starts one of its own. When the shared one can't
/// be had the chat's own start tells why Codex does not run, with Codex's own words.
pub(super) fn start_codex(
    cfg: &CodexSpawnConfig,
    deny_profiles: bool,
) -> Result<StartedCodex, String> {
    #[cfg(unix)]
    if let Some(share) = cfg
        .share
        .as_ref()
        .filter(|share| !share.given_up.load(Ordering::Acquire))
    {
        match join_shared(share, &cfg.cwd) {
            Ok(started) => return Ok(started),
            Err(why) => eprintln!("[Codex Native] This chat runs in a Codex of its own: {why}."),
        }
    }
    start_own(cfg, deny_profiles)
}

#[cfg(unix)]
fn join_shared(share: &CodexShare, cwd: &str) -> Result<StartedCodex, String> {
    let mut link = codex_share::connect(&share.spec)?;
    // `include_only` is applied after `set`, so this chat's commands would lose its session, and
    // the walk up from a command (agent_hooks/ancestor_session.rs) finds none above a shared Codex.
    let config = link.ask("config/read", json!({ "cwd": cwd, "includeLayers": false }))?;
    if config["config"]["shell_environment_policy"]["include_only"]
        .as_array()
        .is_some_and(|names| !names.is_empty())
    {
        return Err("Codex's config lets only named variables through to commands".to_string());
    }
    let pipes = |error: std::io::Error| error.to_string();
    Ok(StartedCodex {
        stdin: Box::new(link.writer().map_err(pipes)?),
        stdout: Box::new(link.reader().map_err(pipes)?),
        stderr: None,
        agent: CodexAgent::Shared(link),
    })
}

fn start_own(cfg: &CodexSpawnConfig, deny_profiles: bool) -> Result<StartedCodex, String> {
    let mut command = Command::new(&cfg.prog);
    command
        .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
        .envs(cfg.acp_envs.iter().cloned());
    // CDXC:AgentSandbox 2026-11-30 WHY:
    // Security review of PR #896, finding 1: Codex resolves a profile's `":tmpdir"` entry from the `TMPDIR` it runs with, each time it builds a command's sandbox. A `TMPDIR` inside the home folder is a path the chat's own commands can rename or re-link, and one that then led into a denied folder opened it (measured, codex-cli 0.172.0; inside `/tmp` it stayed closed). On Linux a chat on a deny profile therefore starts Codex without `TMPDIR`: the entry names nothing, temporary files go to `/tmp`, and Codex reports `excludeTmpdirEnvVar` true on every shape of the full-access profile, so the reply check compares that flag strictly (`check_thread_reply`).
    if cfg!(target_os = "linux") && deny_profiles {
        command.env_remove("TMPDIR");
    }
    let mut child = super::child_lifetime::end_with_host(&mut command)
        .args(&cfg.argv)
        .args(
            deny_profiles
                .then(|| keep_default::deny_launch_flags(cfg!(target_os = "linux")))
                .into_iter()
                .flatten(),
        )
        .current_dir(&cfg.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            format!(
                "Failed to start `{} {}`: {err}",
                cfg.prog,
                cfg.argv.join(" ")
            )
        })?;
    let mut lifetime =
        super::child_lifetime::ChildLifetime::attach(&child, cfg.record_target.as_ref());
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        super::child_lifetime::force_kill_child(&mut child);
        lifetime.cleanup();
        return Err("Codex app-server stdin or stdout unavailable.".to_string());
    };
    Ok(StartedCodex {
        stdin: Box::new(stdin),
        stdout: Box::new(stdout),
        stderr: child.stderr.take(),
        agent: CodexAgent::Own { child, lifetime },
    })
}

/// Ends this chat's Codex, or its part in a shared one: its turn stops and its conversation is
/// free for whatever opens it next.
pub(super) fn stop_codex_gracefully(
    transport: &CodexTransport,
    agent: &mut CodexAgent,
    child_pid: &AtomicU32,
) {
    transport.close_stdin();
    let (child, lifetime) = match agent {
        CodexAgent::Own { child, lifetime } => (child, lifetime),
        #[cfg(unix)]
        CodexAgent::Shared(link) => {
            link.leave();
            child_pid.store(0, Ordering::Release);
            return;
        }
    };
    let deadline = SystemTime::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                child_pid.store(0, Ordering::Release);
                lifetime.cleanup();
                return;
            }
            Ok(None) => {
                if SystemTime::now() >= deadline {
                    super::child_lifetime::force_kill_child(child);
                    child_pid.store(0, Ordering::Release);
                    lifetime.cleanup();
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                child_pid.store(0, Ordering::Release);
                lifetime.cleanup();
                return;
            }
        }
    }
}
