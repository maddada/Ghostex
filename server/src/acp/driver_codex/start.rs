//! The Codex a chat runs in: one shared with other chats, or one of its own.

use std::io::Read;

use super::codex_share;
use super::*;

/// What a chat needs to run in a shared Codex.
#[cfg_attr(not(unix), allow(dead_code))]
pub(super) struct CodexShare {
    /// Codex's arguments without what is this chat's alone.
    argv: Vec<String>,
    /// This chat's flags and variables, for its conversation's `config`.
    pub(super) config: Map<String, Value>,
    /// Set once this chat must not share again ([`CodexSpawnConfig::stop_sharing`]).
    given_up: AtomicBool,
    /// The user's switch, asked again at every start of a Codex.
    turned_on: fn() -> bool,
}

impl CodexShare {
    pub(super) fn new(
        argv: Vec<String>,
        config: Map<String, Value>,
        turned_on: fn() -> bool,
    ) -> Self {
        Self {
            argv,
            config,
            given_up: AtomicBool::new(false),
            turned_on,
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
    // Unit tests drive a stand-in Codex over its own stdin.
    if cfg!(test) || !chat.turned_on {
        return None;
    }
    let why = match codex_share::share_or_own(chat) {
        codex_share::Sharing::Own(why) => why,
        // Which one it joins is looked up when it starts.
        codex_share::Sharing::Shared(_) => {
            match codex_share::per_chat_config(flags, connector_envs, chat.envs) {
                Some(config) => {
                    return Some(CodexShare::new(
                        chat.argv.to_vec(),
                        config,
                        codex_share::turned_on,
                    ))
                }
                None => "one of its settings only works on Codex's command line".to_string(),
            }
        }
    };
    println!("[Codex Native] This chat has a Codex of its own: {why}.");
    None
}

impl CodexSpawnConfig {
    /// CDXC:AgentProviders 2026-12-28 WHY:
    /// A chat that makes Codex crash would take the others down each time it starts again. So a chat whose shared Codex crashed twice within ten minutes goes on in one of its own: every chat of that program does, and only the one at fault keeps crashing. So does a chat whose shared Codex ended while it was opening its conversation there: that may be what ended it (`process::spawn_and_init_codex`).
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

    /// Whether the shared Codex this chat was in ended, and not only its connection there.
    pub(super) fn shared_codex_ended(&self) -> bool {
        match self {
            Self::Own { .. } => false,
            #[cfg(unix)]
            Self::Shared(link) => !link.codex_lives(),
        }
    }

    /// How it went, once its output ended; `goodbye` is what the program of a shared one said.
    #[cfg_attr(not(unix), allow(unused_variables))]
    pub(super) fn ending(&mut self, goodbye: Option<&str>) -> crate::acp::out_of_memory::Ending {
        match self {
            Self::Own { child, .. } => crate::acp::out_of_memory::ending(child),
            #[cfg(unix)]
            Self::Shared(_) => crate::acp::out_of_memory::Ending::told(
                goodbye == Some(codex_share::ENDED_BY_KERNEL),
            ),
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
        match join_shared(cfg, share) {
            Ok(started) => return Ok(started),
            Err(why) => eprintln!("[Codex Native] This chat runs in a Codex of its own: {why}."),
        }
    }
    start_own(cfg, deny_profiles)
}

/// How often a login that keeps changing is looked at again.
#[cfg(unix)]
const LOOKS: usize = 3;

#[cfg(unix)]
fn join_shared(cfg: &CodexSpawnConfig, share: &CodexShare) -> Result<StartedCodex, String> {
    let chat = codex_share::ChatFacts {
        turned_on: (share.turned_on)(),
        prog: &cfg.prog,
        argv: &share.argv,
        envs: &cfg.acp_envs,
        // `share_of_chat` asked with the chat's own; one of these never gets here.
        deny_profile: cfg.deny.is_some(),
        gbot_api_chat: false,
    };
    let mut link = None;
    let mut why = String::new();
    for _ in 0..LOOKS {
        let spec = match codex_share::share_or_own(&chat) {
            codex_share::Sharing::Shared(spec) => spec,
            codex_share::Sharing::Own(why) => return Err(why),
        };
        match codex_share::connect(&spec) {
            Ok(joined) => {
                link = Some(joined);
                break;
            }
            Err(not_shared) if not_shared.again => why = not_shared.why,
            Err(not_shared) => return Err(not_shared.why),
        }
    }
    let Some(mut link) = link else {
        return Err(why);
    };
    let cwd = &cfg.cwd;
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    const CONVERSATION: &str = "thread-of-this-chat";

    /// Stands in for the sharing program of the group `key`: it lets a chat in and is gone as soon
    /// as that one begins to open its conversation. Gives the methods it was asked for.
    fn shared_codex_that_ends(key: &str) -> mpsc::Receiver<String> {
        let paths = crate::paths::get_gxserver_paths(None);
        let dir = paths.runtime_dir.join("codex-share");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&paths.auth_dir).unwrap();
        std::fs::write(paths.auth_dir.join("codex-share.key"), "k".repeat(64)).unwrap();
        let socket = dir.join(format!("{key}.sock"));
        let listener = UnixListener::bind(&socket).unwrap();
        let (asked, methods) = mpsc::channel();
        thread::spawn(move || {
            let (mut chat, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(chat.try_clone().unwrap()).lines();
            lines.next();
            writeln!(chat, "{}", json!({ "codexPid": 1 })).unwrap();
            for line in lines.map_while(Result::ok) {
                let request: Value = serde_json::from_str(&line).unwrap();
                let method = request["method"].as_str().unwrap_or_default().to_string();
                let ends = method == "initialize";
                if ends {
                    let _ = std::fs::remove_file(&socket);
                }
                let _ = asked.send(method);
                if ends {
                    return;
                }
                writeln!(chat, "{}", json!({ "id": request["id"], "result": {} })).unwrap();
            }
        });
        methods
    }

    /// The host gave up here: the chat was gone, and with it the word that its last reply is not
    /// complete.
    #[test]
    fn a_chat_outlives_a_shared_codex_that_ends_while_it_opens_there() {
        let dir = std::env::temp_dir().join(format!("ghostex-codex-start-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let own_codex = dir.join("codex");
        let stand_in = format!(
            r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  [ -n "$id" ] && printf '{{"id":%s,"result":{{"thread":{{"id":"{CONVERSATION}"}}}}}}\n' "$id"
done
"#
        );
        std::fs::write(&own_codex, stand_in).unwrap();
        std::fs::set_permissions(&own_codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A login of its own: without a login file the chat would not share at all.
        std::fs::write(dir.join("auth.json"), r#"{"OPENAI_API_KEY":"made-up"}"#).unwrap();
        let envs = vec![("CODEX_HOME".to_string(), dir.to_string_lossy().to_string())];
        let argv = vec!["app-server".to_string(), "--stdio".to_string()];
        let spool_session_id = format!("test-codex-start-{}", std::process::id());
        let cfg = CodexSpawnConfig {
            prog: own_codex.to_string_lossy().to_string(),
            argv: argv.clone(),
            acp_envs: envs.clone(),
            cwd: dir.to_string_lossy().to_string(),
            spool_session_id: spool_session_id.clone(),
            record_target: None,
            deny: None,
            share: Some(CodexShare::new(argv.clone(), Map::new(), || true)),
        };
        let group = codex_share::share_or_own(&codex_share::ChatFacts {
            turned_on: true,
            prog: &cfg.prog,
            argv: &argv,
            envs: &envs,
            deny_profile: false,
            gbot_api_chat: false,
        });
        let asked = match group {
            codex_share::Sharing::Shared(spec) => shared_codex_that_ends(&spec.key),
            codex_share::Sharing::Own(why) => panic!("{why}"),
        };

        let mut state = CodexState::new(
            AcpApprovalLevel::Ask,
            false,
            false,
            CodexDenyMode::None,
            None,
            None,
            dir.clone(),
            vec![dir.clone()],
            None,
            None,
        );
        state.thread_id = Some(CONVERSATION.to_string());
        state.child_exited = true;
        state.cut_off = true;
        let state = Arc::new(Mutex::new(state));
        let child_pid = Arc::new(AtomicU32::new(0));
        let mut proc = None;
        restart_codex_process(
            &mut proc,
            &cfg,
            &state,
            &CodexActivityReporter { tx: None },
            &child_pid,
            &Arc::new(Mutex::new(None)),
            &Arc::new(AtomicU64::new(1)),
            OpenReason::Maintenance,
        )
        .expect("the chat opens in a Codex of its own");

        assert_eq!(asked.try_iter().last().as_deref(), Some("initialize"));
        assert!(cfg.share.as_ref().unwrap().given_up.load(Ordering::Acquire));
        let now = state.lock().unwrap().snapshot_json();
        assert_eq!(now["nativeSessionId"], CONVERSATION);
        assert!(now["sharedAgent"].is_null() && now["childPid"] != 0);
        assert!(now["lastError"]["message"]
            .as_str()
            .is_some_and(|said| said.contains("not complete")));

        let mut proc = proc.unwrap();
        stop_codex_gracefully(&proc.transport, &mut proc.agent, &child_pid);
        let _ = std::fs::remove_dir_all(&dir);
        let spool = crate::paths::get_gxserver_paths(None)
            .root_dir
            .join("acp-spool");
        let _ = std::fs::remove_file(spool.join(format!("{spool_session_id}.jsonl")));
    }
}
