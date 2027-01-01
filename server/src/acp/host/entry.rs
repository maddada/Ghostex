//! The host's start: the driver for the agent, stopping its process, and Switch to Terminal.

use super::*;

pub(in crate::acp) const POLL_RETRY_DELAY: Duration = Duration::from_millis(300);

pub(super) fn stop_child_gracefully(
    transport: &AcpTransport,
    child: &mut Child,
    lifetime: &mut super::child_lifetime::ChildLifetime,
    child_pid: &AtomicU32,
) {
    transport.close_stdin();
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

pub(in crate::acp) fn exec_interactive_cli(
    spec: &AcpAgentSpec,
    cli_command: Option<&str>,
    native_session_id: Option<&str>,
    approval_level: AcpApprovalLevel,
    read_only: bool,
    profile: &AcpLaunchProfile,
    cwd: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
) -> i32 {
    // Never the computer's own account in place of the chat's.
    if let Some(Err(why)) = crate::acp::spec::grok_account_folder(spec.family, profile) {
        eprintln!("\r\n{why}");
        return 1;
    }
    let (mut envs, program, mut args) = build_cli_switch_argv_with_options(
        spec,
        cli_command,
        native_session_id,
        approval_level,
        read_only,
        profile,
        cwd,
        model,
        effort,
    );
    if spec.family == "codex" {
        crate::codex_workers::apply(&mut envs, &program, &mut args, native_session_id);
    }
    println!(
        "\r\nSwitching to interactive {} terminal...",
        spec.display_name
    );
    let _ = std::io::stdout().flush();

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = Command::new(&program)
            .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
            .envs(envs)
            .args(&args)
            .exec();
        eprintln!("Failed to launch {program}: {err}");
        1
    }

    #[cfg(not(unix))]
    {
        match Command::new(&program)
            .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
            .envs(envs)
            .args(&args)
            .status()
        {
            Ok(status) => status.code().unwrap_or(0),
            Err(err) => {
                eprintln!("Failed to launch {program}: {err}");
                1
            }
        }
    }
}

/// Ends what is left of the agent an earlier host of this chat started and left behind when it died.
///
/// CDXC:AgentProviders 2026-12-30 WHY: Only the self-heal looked for it. A chat started again any other way (the queue once the self-heal had given up, an account change, a chat the user opens) got a second agent beside the first, on one conversation: in a try with a stand-in agent that ignores SIGTERM both were still there 20 s after the first host was killed, and the first could take a message the second was sent too. Every start passes here, and this host holds the chat's lock, so no other host's agent can be meant.
fn stop_agent_of_dead_host(paths: &crate::paths::GxserverPaths) -> Result<(), String> {
    let chat = std::env::var("GHOSTEX_GLOBAL_SESSION_REF")
        .ok()
        .map(|value| crate::agent_hooks::probing::parse_global_session_ref(value.trim()));
    let Some((Some(project_id), Some(session_id))) = chat else {
        return Ok(());
    };
    super::child_lifetime::ensure_dead_host_child_stopped(paths, &project_id, &session_id)
}

/// Keeps the host alive when it writes to an agent that has closed; the agent itself starts with
/// the usual rule again (`std::process::Command` resets it).
///
/// CDXC:AgentProviders 2026-12-31 WHY:
/// The CLI lets a closed pipe end it (`reset_sigpipe`). An agent that closed while it opened a saved conversation took the host with it at the host's next request, before the host could say why: the chat stayed on Starting for a minute and then blamed the shell's startup files.
fn outlive_closed_pipes() {
    #[cfg(unix)]
    // SAFETY: only the disposition of one signal, before any thread starts.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

/// Entry point for `ghostex acp-host`.
pub fn run(args: &[String]) -> i32 {
    outlive_closed_pipes();
    let mut parsed = match parse_args(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };
    // Named by the terminal's start; an account switch names one in the arguments. Taken out of the
    // environment before any thread starts, so the agent never learns of it.
    let named_by_start = std::env::var(super::channel::ACP_CHANNEL_SECRET_FILE_ENV).ok();
    std::env::remove_var(super::channel::ACP_CHANNEL_SECRET_FILE_ENV);
    parsed.channel_secret_file = parsed.channel_secret_file.or(named_by_start);
    let Some(spec) = spec_for_family(&parsed.family) else {
        eprintln!(
            "Agent `{}` does not support Native mode yet.",
            parsed.family
        );
        return 2;
    };
    // The owner's Claude profile folder is this host's too, so its transcript, resume and task
    // lookups read that profile (claude_config_dir.rs). Set before any thread starts.
    if parsed.profile.account_wrapper.is_none() && parsed.profile.hub_id.is_none() {
        if let Some((key, folder)) =
            super::claude_config_dir::launch_env(&parsed.family, &parsed.profile, &[])
        {
            std::env::set_var(key, folder);
        }
    }
    let gx_paths = crate::paths::get_gxserver_paths(None);
    let host_lock = match super::host_lock::acquire_for_current_session(&gx_paths) {
        super::host_lock::AcquireResult::NotApplicable => None,
        super::host_lock::AcquireResult::Acquired(lock) => Some(lock),
        super::host_lock::AcquireResult::AlreadyHeld {
            session_ref,
            owner_pid,
        } => {
            if let Some(secret_file) = parsed
                .channel_secret_file
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let _ = super::channel::read_and_remove_channel_secret_file(Path::new(secret_file));
            }
            if let Some(pid) = owner_pid.filter(|p| *p > 0) {
                eprintln!(
                    "Ghostex Native Host · {} · Another host (pid {pid}) is already running for {session_ref}; exiting.",
                    spec.display_name
                );
            } else {
                eprintln!(
                    "Ghostex Native Host · {} · Another host is already running for {session_ref}; exiting.",
                    spec.display_name
                );
            }
            return 1;
        }
        super::host_lock::AcquireResult::Unavailable { session_ref, error } => {
            eprintln!("[Native] Warning: could not acquire host lock for {session_ref}: {error}");
            None
        }
    };
    if host_lock.is_some() {
        if let Err(message) = stop_agent_of_dead_host(&gx_paths) {
            if let Some(secret_file) = parsed.channel_secret_file.as_deref() {
                let _ = super::channel::read_and_remove_channel_secret_file(Path::new(
                    secret_file.trim(),
                ));
            }
            eprintln!(
                "Ghostex Native Host · {} · {message} Exiting.",
                spec.display_name
            );
            return 1;
        }
    }
    crate::agent_model_catalog::adopt_cached_copy(&gx_paths);
    crate::agent_model_catalog::follow_cached_copy(&gx_paths);
    if spec.family == "claude" {
        return super::driver_claude::run(spec, parsed);
    }
    if spec.family == "codex" {
        return super::driver_codex::run(spec, parsed);
    }
    if spec.family == "opencode" {
        return super::driver_opencode::run(spec, parsed);
    }
    if spec.family == "grok" {
        return super::driver_grok::run(spec, parsed);
    }
    if spec.family == "pi" {
        return super::driver_pi::run(spec, parsed);
    }
    if spec.family == "muse" {
        return super::driver_muse::run(spec, parsed);
    }
    let endpoint = GxserverEndpoint::from_env_or_secret_file(parsed.channel_secret_file.as_deref());
    run_waiting_for_updates(spec, &parsed, endpoint)
}

/// What [`run_generic`] answers when its agent refused to start because it is updating itself
/// (acp/agent_updating.rs). Never a process exit code.
pub(super) const EXIT_AGENT_UPDATING: i32 = i32::MIN + 75;

/// Runs the generic Native host, starting its agent again every
/// [`super::agent_updating::UPDATE_RETRY_EVERY`] while the agent says it is updating, so the
/// message queued in gxserver goes out once the update is done (CDXC:AgentProviders 2026-12-15 in
/// agent_updating.rs). The endpoint is read once: its channel secret file is gone after the first
/// read.
fn run_waiting_for_updates(
    spec: &'static AcpAgentSpec,
    parsed: &HostArgs,
    endpoint: Option<GxserverEndpoint>,
) -> i32 {
    let first_start = std::time::Instant::now();
    loop {
        let code = run_generic(spec, parsed, endpoint.clone(), first_start.elapsed());
        if code != EXIT_AGENT_UPDATING {
            return code;
        }
        if let Some(ep) = endpoint.as_ref() {
            ep.report_agent_updating(spec.family);
        }
        println!(
            "Ghostex Native Host · {} · Updating; starting it again when the update is done...",
            spec.display_name
        );
        let _ = std::io::stdout().flush();
        thread::sleep(super::agent_updating::UPDATE_RETRY_EVERY);
    }
}
