//! `cargo xtask test-server`: a throwaway gxserver for agents and threads to test against, kept apart from the user's real one.
//!
//! CDXC:Build 2026-11-06 DECISION:
//! User: "Build a one-command throwaway gxserver for agents and threads to test against, so nobody has to piece one together by hand or touch the user's real gxserver." Threads each spent about 20 minutes on zmx links, a dev port, GHOSTEX_HOME and the CLI environment, and some left login-recovery LaunchAgents behind.
//! Each server keeps its record, copies and logs in ~/.local/share/agent-work/Ghostex/test-servers/<name>/ and its GHOSTEX_HOME (state, auth, the zmx socket folder `zmx/`) in /tmp/gxts-<uid>-<name>/ (see `tmp_home`); a server made before that move keeps its `home/` in the folder. `gxserver/bin/` holds copies of the debug gxserver and ghostex CLI next to a `zmx` link (gxserver resolves zmx beside its own binary, server/src/toolchain.rs), and `env.sh` points a shell at it. The copies keep a running server and its CLI stable while other threads rebuild server/target.
//! CDXC:Build 2026-11-09 WHY: the home is in /tmp because a socket path is capped at 103 bytes, and on a computer whose home sits on another volume (`/Volumes/<disk>/<user>`) `<home>/zmx` was already too long for any `--name`, so no test server could start. Keeping the zmx folder inside GHOSTEX_HOME also keeps gxserver's own ownership rule (`zmx_socket_directory_is_shared`: ZMX_DIR inside GHOSTEX_HOME) true, so its unowned-daemon cleanup works without any change in gxserver. /tmp is shared by every account, so the folder is named after the user id and is used only while it is a real directory of this user that nobody else can open (`create_private_home`). A /tmp home disappears when the computer restarts, which is fine for a throwaway server: `remove` still clears its record. The checks stop another account's folder or a link from being used; they do not defend against another process of the same user swapping the folder between check and use, since that process can already read the token file and stop any server directly.
//! The server starts with every inherited GHOSTEX_*/ZMX_* variable removed: an agent's shell carries its own session's identity and the real server's base URL and token file, which would otherwise reach the CLI and the sessions it starts.
//! CDXC:Build 2026-11-06 WHY: the agent CLIs' own variables are removed too (`INHERITED_PREFIXES`). A test server started from a Claude thread inherited its `CLAUDE_CONFIG_DIR` (that thread's claude-swap account folder) and `CLAUDECODE`/`CLAUDE_CODE_*`, so every Claude session it started ran on the thread's account folder instead of the plain login; Codex's `CODEX_HOME` and `CODEX_*` sandbox variables would do the same for Codex.
//! CDXC:Build 2026-11-16 WHY: a thread loaded a test server's variables with `source <(cargo xtask test-server env <name> 2>/dev/null | grep -v '^#')`. macOS /bin/bash 3.2 reads a process substitution given to `source` as empty and reports nothing, so the shell kept its own session's GHOSTEX_* variables (port 58744, its session token) and the Homebrew `ghostex`: `ghostex computer-code --once` put a pending approval on the user's real gxserver, and its security status showed the real owner keys. The test server itself never touched the real `auth/` (its security.json and approval-requests.json are under its GHOSTEX_HOME, `GxserverPaths::auth_dir`). `env` printed the help around the lines, so on a shell that does read it the `ghostex sessions` and `ghostex web` lines ran before the exports, against the real server. `env` now prints only the env lines on stdout and the help on stderr, so `eval "$(cargo xtask test-server env <name>)"` is safe on every shell.
//! SEE-ALSO: server/src/server/macos_login_recovery.rs (an isolated profile installs no login-recovery agent), ai/testing.md "Throwaway gxserver".

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::bail;
use crate::gxserver::health;
mod screen;

use crate::util::{home_dir, kill_pid, output, root, sleep_ms, stdout_if_ok, xdg_state_root, Res};

const USAGE: &str = "Usage: cargo xtask test-server <command>
  start [--name <n>] [--projects <path>...] [--port <p>] [--network online|offline|probe] [--no-build] [--dry-run] [--binaries <dir>] [--display <:n>] [--real-home] [--keep]
                build (or reuse) the debug gxserver, start it on its own GHOSTEX_HOME and port,
                add the projects, and print the env lines for the ghostex CLI and `ghostex web`;
                --binaries runs the gxserver and ghostex in <dir> instead (an older release's, to check
                compatibility); --network sets what its online check sees (online by default, probe for
                the real check). By default it runs with a HOME of its own (<home>/user-home), the
                XDG config, data, state and cache folders inside it and no session bus (so no desktop
                keyring), so its agents use no login of yours (~/.claude, ~/.claude.json, ~/.codex,
                saved accounts, keyring logins) and pairing writes no SSH key line into your ~/.ssh;
                it and what you start from its env.sh never open a browser, folder or notification on
                your screen: the address goes into opened.log in its folder; --display :150 names a
                display of the test's own (from :10 up), where pages then open;
                --real-home gives it your real HOME, XDG folders and session bus instead
                (warned: its agents then run on your own logins and write into your home files);
                a server nobody used for 3 hours (no `source env.sh`, `env`, `start` or `network`) is
                stopped by the next `start` or `list` (folders kept; `start` brings it back);
                --keep exempts it, for long debugging runs (GHOSTEX_TEST_SERVER_IDLE_HOURS changes the 3)
  network <name> online|offline|probe
                switch what a running test server's online check sees: offline holds Autopilot and
                coordinator reports as a real outage does, online brings them back, probe uses the real check
  env <name>    print those env lines again: only them on stdout (the help goes to stderr), so
                `eval \"$(cargo xtask test-server env <name>)\"` loads them; never `source <(...)`,
                which macOS /bin/bash 3.2 reads as empty
  stop <name>   close its sessions, stop it, remove any LaunchAgent it created, and end anything still
                running its programs (a `ghostex web` started from its env.sh)
  remove <name> stop it and delete its folder
  list          show the test servers and whether they run (and stop idle ones, see start)";

/// Ports the test servers pick from: clear of the real gxserver (58744/58745/58746) and the isolated app variants (58747, 58751).
const PORT_RANGE: std::ops::RangeInclusive<u16> = 58900..=58999;
const RECORD_FILE: &str = "test-server.json";
/// Touched by every `source env.sh`, `env`, `start` and `network`: when the server was last used.
const LAST_USED_FILE: &str = "last-used";
/// Present when started with `--keep`: the idle reaper leaves the server running.
const KEEP_FILE: &str = "keep";
/// How long a server may go unused before the next `start` or `list` stops it.
const DEFAULT_IDLE_HOURS: u64 = 3;
/// Present (holding the tailcat helper's path) for a server with its own HOME: every server unless started with `--real-home`.
const ISOLATED_HOME_MARKER: &str = "isolated-home";
/// The session bus address a server with its own HOME gets: a socket that cannot exist (only root
/// can make `/nonexistent`), so every D-Bus client, and through it the desktop keyring, fails at once.
const NO_SESSION_BUS: &str = "unix:path=/nonexistent/ghostex-test-server-has-no-session-bus";
/// Variables that lead to the caller's own logins outside HOME, dropped for a server with its own
/// HOME (CLAUDE_* and CODEX_* go for every server, `INHERITED_PREFIXES`): gnome-keyring's control
/// socket, a GnuPG home or old agent socket, the pass store, a forwarded p11-kit token server, and
/// every other agent CLI's config or account folder gxserver knows (server/src/agents, accounts) and
/// gh's. SSH_AUTH_SOCK stays (see ai/testing.md).
const LOGIN_STORE_VARIABLES: &[&str] = &[
    "GNOME_KEYRING_CONTROL",
    "GNOME_KEYRING_PID",
    "GNUPGHOME",
    "GPG_AGENT_INFO",
    "PASSWORD_STORE_DIR",
    "P11_KIT_SERVER_ADDRESS",
    "GH_CONFIG_DIR",
    "XSWAP_HOME",
    "GEMINI_CLI_HOME",
    "OPENCODE_CONFIG",
    "OPENCODE_CONFIG_DIR",
    "COPILOT_HOME",
    "CURSOR_CONFIG_DIR",
    "CURSOR_DATA_DIR",
    "PI_CODING_AGENT_DIR",
    "PI_CONFIG_DIR",
    "GROK_HOME",
    "HERMES_HOME",
    "KIRO_HOME",
    "KIMI_CODE_HOME",
    "QODER_CONFIG_DIR",
    "CODEBUDDY_CONFIG_DIR",
    "FREEBUFF_CONFIG_DIR",
    "DSH_HOME",
    "GOOGLE_WORKSPACE_CLI_CONFIG_DIR",
    "GWS_CONFIG_DIR",
    // Keys and tokens an agent or the tools it runs sign in with; every `*_API_KEY` goes too
    // (`is_login_store_variable`).
    "ANTHROPIC_AUTH_TOKEN",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "AWS_BEARER_TOKEN_BEDROCK",
    "AWS_SHARED_CREDENTIALS_FILE",
    "AWS_CONFIG_FILE",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "COPILOT_GITHUB_TOKEN",
    "HF_TOKEN",
    "SLACK_BOT_TOKEN",
    "OP_SERVICE_ACCOUNT_TOKEN",
];
const MAX_NAME_LENGTH: usize = 20;

pub fn run(args: &[String]) -> Res<i32> {
    let Some(command) = args.first() else {
        println!("{USAGE}");
        return Ok(2);
    };
    let rest = &args[1..];
    match command.as_str() {
        "start" => start(rest),
        "env" => {
            let server = Server::load(single_name(rest)?)?;
            server.touch_last_used();
            print!("{}", env_lines(&server)?);
            eprint!("{}", env_help(&server));
            Ok(0)
        }
        "stop" => {
            let _lock = lock()?;
            stop(&Server::load(single_name(rest)?)?)?;
            Ok(0)
        }
        "remove" => {
            let _lock = lock()?;
            let name = single_name(rest)?;
            let folder = servers_root().join(name);
            if folder.join(RECORD_FILE).is_file() {
                // Loading checks the recorded home before anything is stopped or deleted; only that server's own home is ever removed.
                let server = Server::load(name)?;
                stop(&server)?;
                // Folders outside the server's own folder: the home, and a socket folder that is not inside it.
                if !server.home.starts_with(&folder) {
                    remove_private_home(&server.home)?;
                } else {
                    remove_dead_cef_singleton_socket_dir(&server.home);
                }
                if !server.zmx_dir.starts_with(&folder) && !server.zmx_dir.starts_with(&server.home)
                {
                    // A separate socket folder goes only when it is empty: sockets left in it belong to daemons that may still run (stop could not list them), and deleting the folder would make them unreachable.
                    if is_private_directory(&server.zmx_dir).unwrap_or(false)
                        && fs::remove_dir(&server.zmx_dir).is_err()
                    {
                        println!(
                            "Kept {}: it still holds zmx sockets of sessions that may be running.",
                            server.zmx_dir.display()
                        );
                    }
                }
            } else if !folder.is_dir() && fs::symlink_metadata(tmp_home(name)).is_err() {
                bail!("No test server named {name} ({}).", folder.display());
            } else {
                // CDXC:Build 2026-11-10 WHY: a start that died after it made /tmp/gxts-<uid>-<name> but before its record was written leaves that home with no record to name it; `remove` clears it here (it is derived from the name, and only removed while it is a private folder of this user), so the name is free again and nothing lingers in /tmp.
                #[cfg(unix)]
                remove_private_home(&tmp_home(name))?;
            }
            if folder.is_dir() {
                #[cfg(target_os = "macos")]
                test_bundles::unregister(&folder);
                fs::remove_dir_all(&folder)?;
            }
            println!("Removed {}.", folder.display());
            Ok(0)
        }
        "network" => {
            let [name, state] = rest else {
                bail!("Usage: cargo xtask test-server network <name> online|offline|probe");
            };
            validate_name(name)?;
            let _lock = lock()?;
            let server = Server::load(name)?;
            require_network_flag(&server)?;
            set_network(&server, state)?;
            server.touch_last_used();
            println!("Test server {name}'s online check now sees: {state}.");
            warn_if_other_build(&server);
            Ok(0)
        }
        "list" => {
            reap_idle(None)?;
            list()
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(0)
        }
        other => bail!("unknown test-server command `{other}`.\n\n{USAGE}"),
    }
}

fn servers_root() -> PathBuf {
    home_dir().join(".local/share/agent-work/Ghostex/test-servers")
}

struct Server {
    name: String,
    port: u16,
    folder: PathBuf,
    /// GHOSTEX_HOME: `tmp_home` for a server made now, the record's `home` (`<folder>/home` or `tmp_home`) for one that exists.
    home: PathBuf,
    /// ZMX_DIR: `<home>/zmx`, or `tmp_home` for the few servers made while the socket folder alone was in /tmp (their record names it).
    zmx_dir: PathBuf,
}

impl Server {
    fn new(name: &str, port: u16) -> Self {
        Self {
            name: name.to_string(),
            port,
            folder: servers_root().join(name),
            home: tmp_home(name),
            zmx_dir: tmp_home(name).join("zmx"),
        }
    }

    fn load(name: &str) -> Res<Self> {
        let record_path = servers_root().join(name).join(RECORD_FILE);
        let text = fs::read_to_string(&record_path).map_err(|_| {
            format!(
                "No test server named {name} ({} is missing). `cargo xtask test-server list` shows them.",
                record_path.display()
            )
        })?;
        let record: serde_json::Value = serde_json::from_str(&text)?;
        let Some(port) = record["port"].as_u64().and_then(|p| u16::try_from(p).ok()) else {
            bail!("{} has no port.", record_path.display());
        };
        let mut server = Self::new(name, port);
        // The paths the record names are used only when they are one of the two places this command puts them, and then always in the spelling built here, never the recorded one (a trailing slash compares equal but makes the system follow a link), so a hand-edited record never makes `remove` delete some other folder.
        let own_home = server.folder.join("home");
        server.home = match record["home"].as_str().map(PathBuf::from) {
            None => own_home,
            Some(recorded) if recorded == own_home => own_home,
            Some(recorded) if recorded == tmp_home(name) => tmp_home(name),
            Some(recorded) => bail!(
                "{} names the home {}, which is neither {} nor {}. Nothing was touched; fix or delete that folder by hand.",
                record_path.display(),
                recorded.display(),
                own_home.display(),
                tmp_home(name).display()
            ),
        };
        server.zmx_dir = server.home.join("zmx");
        if let Some(zmx_dir) = record["zmxDir"].as_str().map(PathBuf::from) {
            if zmx_dir == tmp_home(name) {
                server.zmx_dir = tmp_home(name);
            } else if zmx_dir != server.zmx_dir {
                bail!(
                    "{} names the zmx folder {}, not {}. Nothing was touched; fix or delete that folder by hand.",
                    record_path.display(),
                    zmx_dir.display(),
                    server.zmx_dir.display()
                );
            }
        }
        // Before any command reads this server's token or sends it a stop: a home that exists must be a real private directory of this user, not a link to another server's home.
        #[cfg(unix)]
        for dir in [&server.home, &server.zmx_dir] {
            if fs::symlink_metadata(dir).is_ok() && !is_private_directory(dir)? {
                bail!(
                    "{} is not a private folder of this user (a link, another owner or open permissions), so test server {name} is left alone. Nothing was touched; fix or delete it by hand.",
                    dir.display()
                );
            }
        }
        Ok(server)
    }

    fn home(&self) -> PathBuf {
        self.home.clone()
    }
    fn bin(&self) -> PathBuf {
        self.folder.join("gxserver/bin")
    }
    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    fn token_file(&self) -> PathBuf {
        self.home().join("state/gxserver/auth/token")
    }
    fn pid_file(&self) -> PathBuf {
        self.folder.join("gxserver.pid")
    }
    fn log_file(&self) -> PathBuf {
        self.folder.join("gxserver.log")
    }
    /// Its own zmx socket folder (ZMX_DIR) inside its home, never the default one the real server uses (CDXC:Build 2026-11-06 at `ensure_isolated`).
    fn zmx_dir(&self) -> PathBuf {
        self.zmx_dir.clone()
    }
    fn identity_file(&self) -> PathBuf {
        self.home().join("state/gxserver/identity.json")
    }
    fn server_id(&self) -> Option<String> {
        read_server_id(&self.identity_file())
    }
    #[cfg(target_os = "macos")]
    fn label_prefix(&self) -> String {
        // ghostex_paths::launchd_label_prefix for a profile with GHOSTEX_HOME: every launchd job this server creates (zmx sessions, login recovery) starts with it.
        format!("com.madda.ghostex-isolated.{}.", self.port)
    }

    fn record_has_own_zmx_dir(&self) -> bool {
        fs::read_to_string(self.folder.join(RECORD_FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .is_some_and(|record| record["zmxDir"].is_string())
    }

    /// The server's token, read only through a home that is a real private directory of this user at the moment of reading; a missing home (a /tmp home lost in a restart) or a link there means "not running" and nothing is read, so the token is never sent anywhere through it.
    fn token(&self) -> Option<String> {
        let token = read_private_token(&self.home, "state/gxserver/auth/token")?;
        let token = token.trim();
        (!token.is_empty()).then(|| token.to_string())
    }

    fn health(&self) -> Option<serde_json::Value> {
        health(&self.base_url(), &self.token()?, Duration::from_secs(2))
    }

    fn pid(&self) -> Option<u32> {
        fs::read_to_string(self.pid_file())
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// The variables that point the ghostex CLI, `ghostex web` and gxserver at this server.
    fn environment(&self) -> Vec<(&'static str, String)> {
        let gxserver = self.bin().join("gxserver").display().to_string();
        vec![
            ("GHOSTEX_HOME", self.home().display().to_string()),
            ("GHOSTEX_GXSERVER_DEV_PORT", self.port.to_string()),
            ("GHOSTEX_GXSERVER_BASE_URL", self.base_url()),
            (
                "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE",
                self.token_file().display().to_string(),
            ),
            ("GHOSTEX_GXSERVER_BIN", gxserver.clone()),
            ("GHOSTEX_GXSERVER_CLI", gxserver),
            ("ZMX_DIR", self.zmx_dir().display().to_string()),
            // Skill installs would fetch GitHub main into this throwaway profile on every start.
            ("GHOSTEX_AGENT_SKILLS_REMOTE", "off".into()),
            // A test copy started from this env keeps its owner keys in GHOSTEX_HOME/owner-keys
            // and never asks the login Keychain, Credential Manager or the Secret Service
            // (CDXC:Security 2026-11-26 in packages/owner-keys/src/store.rs).
            ("GHOSTEX_OWNER_KEYS_STORE", "file".into()),
            // CDXC:Telemetry 2026-12-06 WHY: throwaway test servers (and the CLI, `ghostex web` or test app copies started from this env) made about 43% of a week's PostHog counts under ~1,500 dev install ids; the hard opt-out keeps them at zero events (server/src/telemetry/gate.rs).
            ("GHOSTEX_TELEMETRY_DISABLED", "1".into()),
        ]
        .into_iter()
        .chain(self.screen_environment())
        .chain(self.isolated_home_environment())
        .collect()
    }

    /*
    CDXC:Build 2026-11-19 WHY:
    Pairing tests (issue #674, server links) on a test server wrote what pairing writes into the real HOME: an approved phone's SSH key line into the user's ~/.ssh/authorized_keys, and tailcat's shared client key under ~/Library/Application Support/tailcat, which the user's own Easy Connect connections dial with. `--isolated-home` gives the server (and the CLI pointed at it) a HOME of its own inside its GHOSTEX_HOME, and names the tailcat helper the real HOME has, which the new HOME can't find.
    */
    /*
    CDXC:Build 2026-11-27 DECISION:
    User: "test copies and test servers never touch the user's real agent logins or home files." A server started without `--isolated-home` ran its model-picker check (and every agent session) as `claude` on the user's real login, which left 584 `/tmp/gxts-<uid>-<name>/cache/model-picker-scratch` project entries in the real ~/.claude.json. The own HOME is now the default and `--real-home` the warned opt-out; `--isolated-home` is still accepted and does nothing more.
    */
    /*
    CDXC:Build 2026-11-29 WHY:
    The own HOME was not enough on Linux. The caller's XDG_CONFIG_HOME, XDG_DATA_HOME, XDG_STATE_HOME and XDG_CACHE_HOME still named the real folders, so a test server's account list read the user's saved Claude and Codex logins (cswap's and xswap's `$XDG_DATA_HOME` registries) and their usage. Its DBUS_SESSION_BUS_ADDRESS reached the real session bus, so an agent it started (agy) signed in with the user's Google login from the desktop keyring (Secret Service). The four XDG folders now sit inside the own HOME, and the bus address is a socket path that cannot exist: unsetting it is not enough, because libdbus, GDBus and sd-bus then dial `$XDG_RUNTIME_DIR/bus`, the real bus, and `disabled:` is parsed differently by each library. Every client fails at once with "No such file or directory". XDG_RUNTIME_DIR stays real: gxserver's paths under GHOSTEX_HOME do not use it, and gxserver reads the default `$XDG_RUNTIME_DIR/zmx` folder to keep its server id away from the real server's live daemons; what else lives there (the bus, gnome-keyring's sockets) is reached only through the bus address or the keyring variables dropped here. gpg-agent is not covered: with the own HOME and no GNUPGHOME, `gpgconf --list-dirs agent-socket` still names the real `/run/user/<uid>/gnupg/S.gpg-agent`, because GnuPG puts the agent of its default home (`$HOME/.gnupg`, whatever HOME is) in that one folder, and `systemctl --user` / `systemd-run --user` reach the real user manager through XDG_RUNTIME_DIR the same way.
    */
    /// `HOME`, the XDG folders inside it, a session bus address that reaches no bus, and
    /// `GHOSTEX_TAILCAT_BIN`, for a server with its own HOME (every server unless started with
    /// `--real-home`, which keeps the caller's values).
    fn isolated_home_environment(&self) -> Vec<(&'static str, String)> {
        let Ok(tailcat) = fs::read_to_string(self.folder.join(ISOLATED_HOME_MARKER)) else {
            return Vec::new();
        };
        let user_home = self.home().join("user-home");
        let inside = |relative: &str| user_home.join(relative).display().to_string();
        let mut environment = vec![
            ("HOME", user_home.display().to_string()),
            ("XDG_CONFIG_HOME", inside(".config")),
            ("XDG_DATA_HOME", inside(".local/share")),
            ("XDG_STATE_HOME", inside(".local/state")),
            ("XDG_CACHE_HOME", inside(".cache")),
            ("DBUS_SESSION_BUS_ADDRESS", NO_SESSION_BUS.into()),
        ];
        if !tailcat.trim().is_empty() {
            environment.push(("GHOSTEX_TAILCAT_BIN", tailcat.trim().to_string()));
        }
        environment
    }

    fn touch_last_used(&self) {
        let _ = fs::File::create(self.folder.join(LAST_USED_FILE));
    }

    fn set_keep(&self, keep: bool) {
        let path = self.folder.join(KEEP_FILE);
        let _ = if keep {
            fs::write(path, "")
        } else {
            fs::remove_file(path)
        };
    }

    /// When the server was last used: the newest of `last-used` and its record (written by `start`).
    fn last_used(&self) -> Option<std::time::SystemTime> {
        [LAST_USED_FILE, RECORD_FILE]
            .iter()
            .filter_map(|file| fs::metadata(self.folder.join(file)).ok()?.modified().ok())
            .max()
    }

    fn has_isolated_home(&self) -> bool {
        self.folder.join(ISOLATED_HOME_MARKER).is_file()
    }

    /// A command with this server's environment and none of the caller's inherited Ghostex, zmx or
    /// agent variables (`INHERITED_PREFIXES`).
    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        for (key, _) in std::env::vars_os() {
            if is_inherited_variable(&key.to_string_lossy()) {
                command.env_remove(&key);
            }
        }
        for key in screen::SCREEN_VARIABLES {
            command.env_remove(key);
        }
        if self.has_isolated_home() {
            for (key, _) in std::env::vars_os() {
                if is_login_store_variable(&key.to_string_lossy()) {
                    command.env_remove(&key);
                }
            }
        }
        for (key, value) in machine_editor_variables() {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        command.envs(self.environment());
        let mut path = std::env::var("PATH").unwrap_or_default();
        if self.has_isolated_home() {
            path = without_agent_account_dispatchers(&path);
        }
        command.env(
            "PATH",
            format!(
                "{}:{}:{path}",
                self.bin().display(),
                self.openers().display()
            ),
        );
        command
    }

    fn ghostex(&self) -> Command {
        self.command(self.bin().join("ghostex"))
    }

    fn write_env_file(&self) -> Res {
        let mut lines = vec![
            "# Source this to point the ghostex CLI and `ghostex web` at this test server.".to_string(),
            "# It first drops the GHOSTEX_*/ZMX_* variables an agent's shell carries for the real server, and".to_string(),
            "# the agent's own CLAUDE_*/CLAUDECODE/CODEX_* ones (its account folders).".to_string(),
            "# VISUAL/EDITOR naming the real server's prompt-editor wrapper go back to the machine's editor (machine_editor_variables).".to_string(),
            "for gxts_name in VISUAL EDITOR; do eval \"gxts_value=\\${$gxts_name:-}; gxts_machine=\\${GHOSTEX_PROMPT_EDITOR_MACHINE_$gxts_name:-}\"; case \"$gxts_value\" in */prompt-editor) if [ -n \"$gxts_machine\" ]; then export \"$gxts_name=$gxts_machine\"; else unset \"$gxts_name\"; fi ;; esac; done; unset gxts_name gxts_value gxts_machine".to_string(),
            format!(
                "for gxts_name in $(env | awk -F= '/^({})/ {{print $1}}'); do unset \"$gxts_name\"; done; unset gxts_name",
                INHERITED_PREFIXES
                    .iter()
                    .map(|prefix| if prefix.ends_with('_') { prefix.to_string() } else { format!("{prefix}=") })
                    .collect::<Vec<_>>()
                    .join("|")
            ),
        ];
        lines.push("# Nothing opens on your screen (test_server/screen.rs). Your own display? `start --display :150`.".to_string());
        lines.push(format!("unset {}", screen::SCREEN_VARIABLES.join(" ")));
        if self.has_isolated_home() {
            lines.push("# Its own HOME: no variable that leads to your real keyring, GnuPG, pass store, agent config folders or API keys.".to_string());
            lines.push(format!("unset {}", LOGIN_STORE_VARIABLES.join(" ")));
            lines.push(
                // A loop, not `unset $(…)`: zsh prints "unset: not enough arguments" when nothing matches.
                "for gxts_name in $(env | awk -F= '$1 ~ /_API_KEY$/ || $1 ~ /^OP_SESSION_/ {print $1}'); do unset \"$gxts_name\"; done; unset gxts_name"
                    .to_string(),
            );
            lines.push(format!(
                "# Drop every PATH folder ending in {AGENT_ACCOUNT_DISPATCHER_SUFFIX} (is_login_store_path_entry)."
            ));
            lines.push(format!(
                "gxts_path=; gxts_rest=\"$PATH:\"; while [ -n \"$gxts_rest\" ]; do gxts_dir=${{gxts_rest%%:*}}; gxts_rest=${{gxts_rest#*:}}; case \"$gxts_dir\" in *{AGENT_ACCOUNT_DISPATCHER_SUFFIX}|*{AGENT_ACCOUNT_DISPATCHER_SUFFIX}/) ;; *) gxts_path=${{gxts_path:+$gxts_path:}}$gxts_dir ;; esac; done; PATH=$gxts_path; unset gxts_path gxts_rest gxts_dir"
            ));
        }
        for (key, value) in self.environment() {
            lines.push(format!("export {key}={}", shell_quote(&value)));
        }
        lines.push(format!(
            "export PATH={}:{}:\"$PATH\"",
            shell_quote(&self.bin().display().to_string()),
            shell_quote(&self.openers().display().to_string())
        ));
        lines.push(format!(
            "touch {} 2>/dev/null || :",
            shell_quote(&self.folder.join(LAST_USED_FILE).display().to_string())
        ));
        fs::write(self.folder.join("env.sh"), lines.join("\n") + "\n")?;
        Ok(())
    }
}

fn shell_quote(value: &str) -> String {
    if value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-:=@+,".contains(c))
    {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn single_name(args: &[String]) -> Res<&str> {
    match args {
        [name] => {
            validate_name(name)?;
            Ok(name.as_str())
        }
        _ => bail!("Name one test server.\n\n{USAGE}"),
    }
}

fn validate_name(name: &str) -> Res {
    if name.is_empty()
        || name.starts_with('.')
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    {
        bail!("A test server name uses letters, digits, '.', '_' and '-' only (got `{name}`).");
    }
    // The zmx socket path (/tmp/gxts-<uid>-<name>/zmx/<session>) must fit macOS's 104-byte socket address.
    if name.len() > MAX_NAME_LENGTH {
        bail!("A test server name has at most {MAX_NAME_LENGTH} characters (got `{name}`).");
    }
    Ok(())
}

/// One test-server command at a time changes the folder, so two threads starting at once never pick the same port.
fn lock() -> Res<fs::File> {
    let root = servers_root();
    fs::create_dir_all(&root)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(".lock"))?;
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            bail!("could not lock {}", root.join(".lock").display());
        }
    }
    Ok(file)
}

fn start(args: &[String]) -> Res<i32> {
    let mut name = None;
    let mut port = None;
    let mut projects = Vec::new();
    let mut build = true;
    let mut dry_run = false;
    let mut binaries: Option<PathBuf> = None;
    // Online unless asked: a throwaway server should not depend on the shell reaching the agents' API hosts (the plan's default was the real check; online is deliberate, since the real check is what failed).
    let mut network: Option<String> = None;
    let mut isolated_home = true;
    let mut keep = false;
    let mut display: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let value = |index: usize| -> Res<&String> {
            args.get(index + 1)
                .ok_or_else(|| format!("{} needs a value.", args[index]).into())
        };
        match args[index].as_str() {
            "--name" => {
                name = Some(value(index)?.clone());
                index += 1;
            }
            "--port" => {
                port = Some(
                    value(index)?
                        .parse::<u16>()
                        .map_err(|_| "--port takes a number")?,
                );
                index += 1;
            }
            "--projects" | "--project" => {
                while let Some(path) = args.get(index + 1).filter(|a| !a.starts_with("--")) {
                    projects.push(path.clone());
                    index += 1;
                }
            }
            "--network" => {
                let state = value(index)?.clone();
                check_network_state(&state)?;
                network = Some(state);
                index += 1;
            }
            "--display" => {
                let own = value(index)?.clone();
                screen::check_display(&own)?;
                display = Some(own);
                index += 1;
            }
            "--no-build" => build = false,
            "--dry-run" => dry_run = true,
            // The default since 2026-11-27; still accepted so older commands keep working.
            "--isolated-home" => isolated_home = true,
            "--real-home" => isolated_home = false,
            "--keep" => keep = true,
            // Another build's gxserver and ghostex (an older release's, for a compatibility check): staged instead of
            // server/target/debug, with the same isolation.
            "--binaries" => {
                binaries = Some(std::path::absolute(value(index)?)?);
                build = false;
                index += 1;
            }
            other => bail!("unknown argument {other}.\n\n{USAGE}"),
        }
        index += 1;
    }
    if let Some(name) = &name {
        validate_name(name)?;
    }
    // Kept as typed (made absolute), not canonicalized: macOS may return a differently cased path, which gxserver treats as another project.
    let projects = projects
        .iter()
        .map(|path| {
            let absolute = std::path::absolute(path)?;
            if !absolute.is_dir() {
                bail!("project {path} is not a folder.");
            }
            Ok(absolute)
        })
        .collect::<Res<Vec<PathBuf>>>()?;

    if !dry_run {
        reap_idle(name.as_deref())?;
    }
    let built = if build { build_binaries() } else { Ok(()) };
    let lock = lock()?;
    let linked = binaries.is_some();
    let debug = binaries.unwrap_or_else(|| root().join("server/target/debug"));
    if let Err(error) = built {
        if !debug.join("gxserver").is_file() || !debug.join("ghostex").is_file() {
            return Err(error);
        }
        eprintln!(
            "{error}\nReusing the debug binaries already in {}.",
            debug.display()
        );
    }

    // Only a missing record means "start fresh": an invalid one is refused, never overwritten.
    let existing = match name.as_deref() {
        Some(name) if servers_root().join(name).join(RECORD_FILE).exists() => {
            Some(Server::load(name)?)
        }
        _ => None,
    };
    if let Some(existing) = &existing {
        if existing.health().is_some() {
            println!(
                "Test server {} already runs on port {}.",
                existing.name, existing.port
            );
            if !existing.record_has_own_zmx_dir() {
                eprintln!("Warning: it was started before test servers had their own zmx folder and server id check. Run `cargo xtask test-server stop {0}` and start it again.", existing.name);
            }
            if let Some(state) = &network {
                require_network_flag(existing)?;
                set_network(existing, state)?;
                println!("Its online check now sees: {state}.");
                warn_if_other_build(existing);
            }
            if !existing.openers().is_dir() {
                eprintln!("Warning: it was started before test servers kept off your screen, so it and its env.sh can still open windows there. Run `cargo xtask test-server stop {}` and start it again.", existing.name);
            }
            if display.is_some() && display != existing.display() {
                bail!("A running test server keeps the display it started with. Run `cargo xtask test-server stop {}` and start it with --display again.", existing.name);
            }
            existing.set_keep(keep);
            existing.touch_last_used();
            add_projects(existing, &projects)?;
            print_env(existing);
            return Ok(0);
        }
        if port.is_none() {
            port = Some(existing.port);
        }
    }
    let port = match port {
        Some(port) => {
            if !port_is_free(port) {
                bail!("Port {port} is in use.");
            }
            port
        }
        None => pick_port()?,
    };
    let name = name.unwrap_or_else(|| format!("t{port}"));
    // A server that exists keeps the home its record names, so one made before the move to /tmp keeps working where it is.
    let server = match existing {
        Some(mut existing) => {
            existing.port = port;
            existing
        }
        None => Server::new(&name, port),
    };
    // A dry run of a new name leaves nothing behind: the folders it makes to run `env` and `zmx list`
    // through the server's own environment are removed again, whatever happened in between.
    let leave_nothing = dry_run && !server.folder.exists() && !server.home().exists();
    let prepared = prepare_and_check(
        &server,
        &debug,
        linked,
        isolated_home,
        network.as_deref(),
        display.as_deref(),
        dry_run,
    );
    if leave_nothing {
        let _ = fs::remove_dir_all(&server.folder);
        let _ = fs::remove_dir_all(server.home());
    }
    if dry_run || prepared.is_err() {
        return prepared.map(|_| 0);
    }
    launch(&server)?;
    server.set_keep(keep);
    server.touch_last_used();
    drop(lock);
    add_projects(&server, &projects)?;
    println!(
        "Test server {} runs on port {} (pid {}, log {}), server id {}, zmx folder {}.",
        server.name,
        server.port,
        server.pid().unwrap_or(0),
        server.log_file().display(),
        server.server_id().unwrap_or_else(|| "?".into()),
        server.zmx_dir().display()
    );
    print_env(&server);
    Ok(0)
}

/// Makes the server's folders, binaries, own HOME, network state, id and record, then for a dry run
/// prints what it would see instead of launching it.
fn prepare_and_check(
    server: &Server,
    debug: &Path,
    linked: bool,
    isolated_home: bool,
    network: Option<&str>,
    display: Option<&str>,
    dry_run: bool,
) -> Res {
    prepare_folder(server, debug, linked)?;
    server.prepare_screen(display)?;
    if isolated_home {
        let user_home = server.home().join("user-home");
        fs::create_dir_all(&user_home)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&user_home, fs::Permissions::from_mode(0o700))?;
        }
        let tailcat = std::env::var("GHOSTEX_TAILCAT_BIN")
            .ok()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                Some(home_dir().join(".local/share/ghostex/tailcat/bin/tailcat"))
                    .filter(|path| path.is_file())
            })
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        fs::write(server.folder.join(ISOLATED_HOME_MARKER), tailcat)?;
    } else {
        // A restart with --real-home drops the own HOME a previous start gave it.
        let _ = fs::remove_file(server.folder.join(ISOLATED_HOME_MARKER));
        eprintln!(
            "Warning: --real-home runs test server {} with your real HOME ({}). Its agents (and its model-picker check) run on your own Claude, Codex and other logins and write into ~/.claude, ~/.claude.json, ~/.codex and the like, and pairing writes into your ~/.ssh/authorized_keys and tailcat key. Leave it out unless a test truly needs your logins.",
            server.name,
            home_dir().display()
        );
    }
    set_network(server, network.unwrap_or("online"))?;
    ensure_isolated(server)?;
    server.write_env_file()?;
    // The session that starts it, which its coordinator's reports name it by when it is left
    // running (server/src/coordinators/smoke_sessions.rs). A start from a shell with the server's
    // own env lines has none and keeps the one recorded before.
    let opened_by = std::env::var("GHOSTEX_GLOBAL_SESSION_REF")
        .ok()
        .filter(|session| !session.trim().is_empty())
        .or_else(|| {
            let record = fs::read_to_string(server.folder.join(RECORD_FILE)).ok()?;
            let record: serde_json::Value = serde_json::from_str(&record).ok()?;
            record["openedBy"].as_str().map(str::to_string)
        });
    fs::write(
        server.folder.join(RECORD_FILE),
        serde_json::to_string_pretty(&serde_json::json!({
            "name": server.name,
            "port": server.port,
            "home": server.home().display().to_string(),
            "zmxDir": server.zmx_dir().display().to_string(),
            "createdBy": "cargo xtask test-server",
            "openedBy": opened_by,
        }))? + "\n",
    )?;
    if dry_run {
        print_isolation(server)?;
    }
    Ok(())
}

/// The home of a test server made now: /tmp/gxts-<uid>-<name>.
fn tmp_home(name: &str) -> PathBuf {
    #[cfg(unix)]
    let uid = unsafe { libc::getuid() }.to_string();
    #[cfg(not(unix))]
    let uid = std::env::var("USERNAME").unwrap_or_default();
    PathBuf::from(format!("/tmp/gxts-{uid}-{name}"))
}

/// Makes `home` (0700) and refuses it unless it is a real directory of this user that nobody else can open: /tmp is shared by every account, so a folder another account made first, or a link to one, is not this server's.
#[cfg(unix)]
fn create_private_home(home: &Path) -> Res {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)?;
    if !is_private_directory(home)? {
        bail!(
            "Refusing to start: {} is not a private folder of this user (a link, another owner or open permissions). Remove it and start again.",
            home.display()
        );
    }
    Ok(())
}

#[cfg(unix)]
fn is_private_directory(path: &Path) -> Res<bool> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path)?;
    Ok(meta.is_dir() && meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0)
}

/// Reads `relative` inside `home` through one directory handle: the home is opened without following a link, checked (owner and permissions) on that handle, and the file is then opened relative to it, so a link put at the home path after a check cannot redirect the read (CDXC:Build 2026-11-09 WHY: another account can create `/tmp/gxts-<uid>-<name>` as a link to a running server's home while this server's record survives a restart, and the token read through it would be sent to whoever listens on this server's port).
#[cfg(unix)]
fn read_private_token(home: &Path, relative: &str) -> Option<String> {
    use std::ffi::CString;
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::FromRawFd;
    let home = CString::new(home.as_os_str().as_bytes()).ok()?;
    let relative = CString::new(relative).ok()?;
    let directory = unsafe {
        libc::open(
            home.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if directory < 0 {
        return None;
    }
    // Closed on every path out of this function, by the File that owns it.
    let directory = unsafe { fs::File::from_raw_fd(directory) };
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    use std::os::unix::io::AsRawFd;
    if unsafe { libc::fstat(directory.as_raw_fd(), &mut stat) } != 0
        || stat.st_uid != unsafe { libc::getuid() }
        || u32::from(stat.st_mode) & 0o077 != 0
    {
        return None;
    }
    let file = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            relative.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC,
        )
    };
    if file < 0 {
        return None;
    }
    let mut text = String::new();
    unsafe { fs::File::from_raw_fd(file) }
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// Deletes a home outside the server's folder, only when it is still the private directory this command made.
#[cfg(unix)]
fn remove_private_home(home: &Path) -> Res {
    if fs::symlink_metadata(home).is_err() {
        return Ok(());
    }
    if !is_private_directory(home)? {
        bail!(
            "Not deleting {}: it is not a private folder of this user (a link, another owner or open permissions).",
            home.display()
        );
    }
    remove_dead_cef_singleton_socket_dir(home);
    fs::remove_dir_all(home)?;
    Ok(())
}

/// Before deleting a test server's `GHOSTEX_HOME`, follow `<home>/cache/cef/SingletonSocket` and
/// safely remove its dead `/tmp/org.chromium.Chromium.*` target directory so abnormal test-copy
/// exits do not leave orphaned Chromium socket folders in `/tmp`.
#[cfg(unix)]
fn remove_dead_cef_singleton_socket_dir(home: &Path) {
    use std::os::unix::fs::MetadataExt as _;

    let cef_cache = home.join("cache/cef");
    let Ok(target) = fs::read_link(cef_cache.join("SingletonSocket")) else {
        return;
    };
    if !target.is_absolute() {
        return;
    }
    let Some(socket_dir) = target.parent() else {
        return;
    };
    let Ok(temp_canon) = fs::canonicalize(std::env::temp_dir()) else {
        return;
    };
    let Some(socket_dir_parent) = socket_dir.parent() else {
        return;
    };
    let Ok(parent_canon) = fs::canonicalize(socket_dir_parent) else {
        return;
    };
    if parent_canon != temp_canon {
        return;
    }
    let Some(name) = socket_dir.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    if !name.starts_with("org.chromium.") {
        return;
    }
    let Ok(dir_meta) = fs::symlink_metadata(socket_dir) else {
        return;
    };
    // SAFETY: `getuid` has no preconditions.
    let current_uid = unsafe { libc::getuid() };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() || dir_meta.uid() != current_uid {
        return;
    }

    let lock_pid_alive = fs::read_link(cef_cache.join("SingletonLock"))
        .ok()
        .and_then(|link| {
            link.to_str()
                .and_then(|text| text.rsplit_once('-'))
                .and_then(|(_, pid)| pid.parse::<u32>().ok())
        })
        .is_some_and(|pid| pid > 0 && pid <= i32::MAX as u32 && pid_alive(pid));
    if lock_pid_alive {
        let recently_modified = dir_meta
            .modified()
            .ok()
            .and_then(|mtime| std::time::SystemTime::now().duration_since(mtime).ok())
            .is_none_or(|age| age < Duration::from_secs(10));
        if recently_modified {
            return;
        }
    }

    #[cfg(target_os = "linux")]
    if unix_socket_listed_in_proc(&target, socket_dir) {
        return;
    }

    match std::os::unix::net::UnixStream::connect(&target) {
        Ok(_) => return,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) => {}
        Err(_) => return,
    }

    let _ = fs::remove_dir_all(socket_dir);
}

#[cfg(not(unix))]
fn remove_dead_cef_singleton_socket_dir(_home: &Path) {}

#[cfg(target_os = "linux")]
fn unix_socket_listed_in_proc(target: &Path, socket_dir: &Path) -> bool {
    let Ok(contents) = fs::read_to_string("/proc/net/unix") else {
        return false;
    };
    let target_str = target.to_string_lossy();
    let canonical_target = fs::canonicalize(socket_dir)
        .ok()
        .and_then(|dir| target.file_name().map(|name| dir.join(name)));
    let canonical_str = canonical_target.as_ref().map(|path| path.to_string_lossy());
    contents.lines().skip(1).any(|line| {
        let mut rest = line.trim_start();
        for _ in 0..7 {
            let Some(ws) = rest.find(char::is_whitespace) else {
                return false;
            };
            rest = rest[ws..].trim_start();
        }
        let path = rest.trim_end();
        !path.is_empty()
            && (path == target_str.as_ref()
                || canonical_str.as_deref().is_some_and(|canon| path == canon))
    })
}

/// CDXC:Build 2026-11-06 DECISION:
/// User: test servers shared the real zmx socket folder, and one that drew the real server's id (S90; ids are `S` + digit + letter-or-digit, 360 in all) ended every real session as "unowned" each time it started (05:58, 06:09 and 06:17 on 2026-11-06). Each test server therefore gets its own ZMX_DIR and a server id no other gxserver here uses, and this refuses to launch one whose zmx folder is a default (shared) one or whose id is taken. gxserver also no longer ends unowned daemons from a shared folder (`zmx_socket_directory_is_shared`, server/src/zmx/screen_capture.rs).
fn ensure_isolated(server: &Server) -> Res {
    let zmx_dir = server.zmx_dir();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&zmx_dir)?;
        // A socket folder outside the home (the intermediate layout a few servers were made with) is in /tmp too, so it gets the same check as the home.
        if !zmx_dir.starts_with(server.home()) && !is_private_directory(&zmx_dir)? {
            bail!(
                "Refusing to start: {} is not a private folder of this user (a link, another owner or open permissions). Remove it and start again.",
                zmx_dir.display()
            );
        }
    }
    let canonical = fs::canonicalize(&zmx_dir)?;
    for shared in default_zmx_dirs() {
        if fs::canonicalize(&shared).is_ok_and(|shared| shared == canonical) {
            bail!(
                "Refusing to start: the zmx folder {} is the default one the real gxserver uses.",
                canonical.display()
            );
        }
    }
    // The longest session name gxserver makes is about 16 bytes (S90-P1234-G1234).
    if canonical.as_os_str().len() + 1 + 20 > 103 {
        bail!(
            "Refusing to start: {} is too long for zmx socket paths; pick a shorter --name.",
            canonical.display()
        );
    }

    let taken = taken_server_ids(server);
    match server.server_id() {
        Some(id) if taken.contains(&id) => bail!(
            "Refusing to start: this test server's id {id} is already used by another gxserver on this computer (the real one, another test server, or live zmx sessions), and it would treat their sessions as its own. Run `cargo xtask test-server remove {}` and start a new one.",
            server.name
        ),
        Some(_) => Ok(()),
        None => {
            let id = free_server_id(&taken)?;
            if let Some(folder) = server.identity_file().parent() {
                fs::create_dir_all(folder)?;
            }
            fs::write(
                server.identity_file(),
                serde_json::to_string_pretty(&serde_json::json!({
                    "createdAt": "1970-01-01T00:00:00.000Z",
                    "serverId": id,
                }))? + "\n",
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(server.identity_file(), fs::Permissions::from_mode(0o600))?;
            }
            Ok(())
        }
    }
}

/// The socket folders zmx uses without ZMX_DIR (.dependencies/zmx/src/cfg.zig `socketDir`), where the real gxserver's daemons live.
fn default_zmx_dirs() -> Vec<PathBuf> {
    let uid = unsafe { libc::getuid() };
    let temporary = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let mut folders = vec![
        PathBuf::from(format!("{}/zmx-{uid}", temporary.trim_end_matches('/'))),
        PathBuf::from(format!("/tmp/zmx-{uid}")),
    ];
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        folders.push(PathBuf::from(runtime).join("zmx"));
    }
    folders
}

fn read_server_id(identity_file: &Path) -> Option<String> {
    let text = fs::read_to_string(identity_file).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value["serverId"].as_str().map(str::to_string)
}

/// Ids in use: the real gxserver's, every other test server's, and every id with a live socket in a default zmx folder.
fn taken_server_ids(server: &Server) -> std::collections::HashSet<String> {
    let mut taken = std::collections::HashSet::new();
    taken.extend(read_server_id(
        &xdg_state_root().join("ghostex/gxserver/identity.json"),
    ));
    for entry in fs::read_dir(servers_root()).into_iter().flatten().flatten() {
        let other = entry.file_name().to_string_lossy().into_owned();
        if other != server.name {
            // Both layouts' identity files, whether or not the record loads: an invalid record can still belong to a running server, and its id must stay taken (an id is not secret, so reading it through a link is harmless).
            taken.extend(read_server_id(
                &entry.path().join("home/state/gxserver/identity.json"),
            ));
            taken.extend(read_server_id(
                &tmp_home(&other).join("state/gxserver/identity.json"),
            ));
        }
    }
    for folder in default_zmx_dirs() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if let Some((id, _)) = entry.file_name().to_string_lossy().split_once('-') {
                taken.insert(id.to_string());
            }
        }
    }
    taken
}

/// A server id (`S` + digit + lowercase letter or digit, as server/src/ids.rs makes) that is not taken, starting at a time-seeded place.
fn free_server_id(taken: &std::collections::HashSet<String>) -> Res<String> {
    let seconds: Vec<char> = "abcdefghijklmnopqrstuvwxyz0123456789".chars().collect();
    let all: Vec<String> = (0..10)
        .flat_map(|digit| seconds.iter().map(move |c| format!("S{digit}{c}")))
        .collect();
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos() as usize ^ std::process::id() as usize)
        .unwrap_or(0);
    (0..all.len())
        .map(|offset| &all[(seed + offset) % all.len()])
        .find(|id| !taken.contains(*id))
        .cloned()
        .ok_or_else(|| "Every gxserver id is taken.".into())
}

/// What `command` and `env.sh` drop from the caller's environment. A name ending in `_` is a
/// prefix; any other is one exact name (`CLAUDECODE`, set by Claude Code beside its CLAUDE_CODE_*).
const INHERITED_PREFIXES: [&str; 5] = ["GHOSTEX_", "ZMX_", "CLAUDE_", "CLAUDECODE", "CODEX_"];

/// What `command` and `env.sh` drop for a server with its own HOME: `LOGIN_STORE_VARIABLES`, every
/// `*_API_KEY` (ANTHROPIC_, OPENAI_, GEMINI_, GOOGLE_, OPENROUTER_, XAI_, CURSOR_ and the rest an
/// agent reads), and the 1Password CLI's signed-in `OP_SESSION_*`; from PATH they drop the agent
/// account dispatcher folders (`is_login_store_path_entry`).
fn is_login_store_variable(key: &str) -> bool {
    LOGIN_STORE_VARIABLES.contains(&key)
        || key.ends_with("_API_KEY")
        || key.starts_with("OP_SESSION_")
}

/// The PATH folders `command` and `env.sh` drop for a server with its own HOME: Omarchy's agent
/// account dispatchers (`~/.local/share/omarchy/agent-accounts/bin`), which run `claude`, `codex`
/// and the rest on the user's real logins.
const AGENT_ACCOUNT_DISPATCHER_SUFFIX: &str = "/agent-accounts/bin";

/// WHY: `omarchy-agent-account-exec` strips only `$HOME`'s dispatcher folder before it looks the agent up again, so with the own HOME it finds the real home's dispatcher and execs itself forever (one process at ~50% CPU per account check, about one a minute).
fn is_login_store_path_entry(entry: &str) -> bool {
    entry
        .trim_end_matches('/')
        .ends_with(AGENT_ACCOUNT_DISPATCHER_SUFFIX)
}

fn without_agent_account_dispatchers(path: &str) -> String {
    path.split(':')
        .filter(|entry| !is_login_store_path_entry(entry))
        .collect::<Vec<_>>()
        .join(":")
}

fn is_inherited_variable(key: &str) -> bool {
    // Collab's development switches (the component to install, a local relay, the unpinned guest
    // page) are meant for the test server (server/share-relay/README.md).
    if key.starts_with("GHOSTEX_COLLAB_") {
        return false;
    }
    // The same for Storage's disk scanner (GHOSTEX_STORAGE_DEV_BINARY, server/src/storage_extension/install.rs).
    if key.starts_with("GHOSTEX_STORAGE_") {
        return false;
    }
    // Where the answers of a page's copy online wait: a server/answer-box of its own.
    if key == "GHOSTEX_ANSWER_BOX_URL" {
        return false;
    }
    // GHOSTEX_TRAY=on shows the tray icon for a test server, which has none by default, and
    // GHOSTEX_TRAY_HELPER points it at a helper build (server/src/tray/supervisor.rs).
    if key == "GHOSTEX_TRAY" || key == "GHOSTEX_TRAY_HELPER" {
        return false;
    }
    // Where a test server reads the community themes catalog from: a local folder served over
    // HTTP, so the Themes page can be tried before a theme is published (server/src/theme/community_fetch.rs).
    if key == "GHOSTEX_COMMUNITY_THEMES_CATALOG_URL" {
        return false;
    }
    // The same for the extensions store: a locally built catalog (Ghostex-extensions'
    // `tooling/build-catalog.mjs`), so an extension's Store card and install can be tried before it is
    // merged (server/src/extensions/catalog.rs).
    if key == "GHOSTEX_EXTENSIONS_CATALOG_URL" {
        return false;
    }
    // Test-only active-presence window for phone-quiet-at-pc checks (server/src/client_presence.rs).
    if key == "GHOSTEX_PUSH_TEST_ACTIVE_WINDOW_MS" {
        return false;
    }
    // The memory guard's test pressure level and thresholds, read only by a debug gxserver
    // (server/src/memory_guard/pressure.rs and usage.rs).
    if key.starts_with("GHOSTEX_MEMORY_GUARD_TEST_") {
        return false;
    }
    // The slow computer warning's test free disk, read only by a debug gxserver
    // (server/src/computer_load.rs).
    if key.starts_with("GHOSTEX_COMPUTER_LOAD_TEST_") {
        return false;
    }
    INHERITED_PREFIXES.iter().any(|prefix| {
        if prefix.ends_with('_') {
            key.starts_with(prefix)
        } else {
            key == *prefix
        }
    })
}

/// `start --dry-run`: what the server would see, without launching it.
fn print_isolation(server: &Server) -> Res {
    // What a command the server runs actually gets: the caller's dropped names, and any that survive.
    let dropped = std::env::vars_os()
        .map(|(key, _)| key.to_string_lossy().to_string())
        .filter(|key| is_inherited_variable(key))
        .count();
    let seen = output(&mut server.command("env"))?;
    let leaked = String::from_utf8_lossy(&seen.stdout)
        .lines()
        .filter_map(|line| line.split_once('=').map(|(key, _)| key.to_string()))
        .filter(|key| is_inherited_variable(key))
        .filter(|key| !server.environment().iter().any(|(set, _)| set == key))
        .collect::<Vec<_>>();
    let inherited = format!(
        "  inherited variables dropped: {dropped} ({}); left in the server's environment: [{}]",
        INHERITED_PREFIXES.join(", "),
        leaked.join(", ")
    );
    let real = read_server_id(&xdg_state_root().join("ghostex/gxserver/identity.json"));
    let listed = output(
        server
            .command(server.bin().join("zmx"))
            .args(["list", "--short"]),
    )?;
    println!(
        "Not started (--dry-run).\n  server id: {} (the real gxserver's: {})\n  zmx folder: {}\n  default zmx folders it does not use: {}\n  sessions its zmx sees: [{}]",
        server.server_id().unwrap_or_else(|| "?".into()),
        real.unwrap_or_else(|| "?".into()),
        server.zmx_dir().display(),
        default_zmx_dirs()
            .iter()
            .map(|d| d.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
        String::from_utf8_lossy(&listed.stdout).split_whitespace().collect::<Vec<_>>().join(", ")
    );
    println!("{inherited}");
    if server.has_isolated_home() {
        // Names only: the values are keys and tokens.
        let login_dropped = std::env::vars_os()
            .map(|(key, _)| key.to_string_lossy().to_string())
            .filter(|key| is_login_store_variable(key))
            .collect::<Vec<_>>();
        let login_leaked = String::from_utf8_lossy(&seen.stdout)
            .lines()
            .filter_map(|line| line.split_once('=').map(|(key, _)| key.to_string()))
            .filter(|key| is_login_store_variable(key))
            .collect::<Vec<_>>();
        println!(
            "  login, keyring and agent config variables, API keys and tokens dropped: {} [{}]; left in the server's environment: [{}]",
            login_dropped.len(),
            login_dropped.join(", "),
            login_leaked.join(", ")
        );
        let caller_path = std::env::var("PATH").unwrap_or_default();
        let path_dropped = caller_path
            .split(':')
            .filter(|entry| is_login_store_path_entry(entry))
            .collect::<Vec<_>>();
        let path_seen = String::from_utf8_lossy(&seen.stdout)
            .lines()
            .find_map(|line| line.strip_prefix("PATH=").map(str::to_string))
            .unwrap_or_default();
        let path_leaked = path_seen
            .split(':')
            .filter(|entry| is_login_store_path_entry(entry))
            .map(str::to_string)
            .collect::<Vec<_>>();
        println!(
            "  agent account dispatcher folders dropped from PATH: {} [{}]; left on the server's PATH: [{}]",
            path_dropped.len(),
            path_dropped.join(", "),
            path_leaked.join(", ")
        );
    }
    let seen_text = String::from_utf8_lossy(&seen.stdout);
    let seen_value = |name: &str| {
        seen_text
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")).map(str::to_string))
            .unwrap_or_else(|| "(unset)".into())
    };
    println!(
        "  login folders and bus it sees: {}",
        [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "DBUS_SESSION_BUS_ADDRESS"
        ]
        .map(|name| format!("{name}={}", seen_value(name)))
        .join(", ")
    );
    println!(
        "  screen it sees: {}; xdg-open is {}",
        ["DISPLAY", "WAYLAND_DISPLAY", "BROWSER"]
            .map(|name| format!("{name}={}", seen_value(name)))
            .join(", "),
        output(server.command("sh").args(["-c", "command -v xdg-open"]))
            .map(|found| String::from_utf8_lossy(&found.stdout).trim().to_string())
            .unwrap_or_default()
    );
    Ok(())
}

fn build_binaries() -> Res {
    println!("Building the debug gxserver and ghostex CLI (server/)...");
    let status = Command::new("cargo")
        .args([
            "build",
            "--bin",
            "gxserver",
            "--bin",
            "ghostex",
            "--bin",
            "ghostex-mcp",
        ])
        .current_dir(root().join("server"))
        .stdin(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("cargo build in server/ failed.");
    }
    Ok(())
}

fn port_is_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn pick_port() -> Res<u16> {
    let taken: Vec<u16> = fs::read_dir(servers_root())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Server::load(&entry.file_name().to_string_lossy()).ok())
        .map(|server| server.port)
        .collect();
    PORT_RANGE
        .clone()
        .find(|port| !taken.contains(port) && port_is_free(*port))
        .ok_or_else(|| format!("No free port in {PORT_RANGE:?}.").into())
}

/// `linked` links the binaries instead of copying them: a signed release binary taken out of its app bundle no longer
/// passes macOS's signature check (amfid kills it), so `--binaries` points at it where it lies.
fn prepare_folder(server: &Server, debug: &Path, linked: bool) -> Res {
    #[cfg(unix)]
    create_private_home(&server.home())?;
    let bin = server.bin();
    fs::create_dir_all(&bin)?;
    #[cfg(target_os = "macos")]
    {
        test_bundles::install(&bin, debug, linked, &find_zmx()?)
    }
    #[cfg(not(target_os = "macos"))]
    prepare_loose_programs(&bin, debug, linked)
}

/// What `ghostex connectors mcp` and `ghostex tools mcp` turn into (server/agent-tools).
const AGENT_TOOLS: &str = "ghostex-mcp";

/// Linux and Windows: copies (or, `linked`, links) of the programs beside a `zmx` link. On Linux
/// `ghostex` is a link to gxserver, as in a package.
#[cfg(not(target_os = "macos"))]
fn prepare_loose_programs(bin: &Path, debug: &Path, linked: bool) -> Res {
    for binary in ["gxserver", "ghostex", AGENT_TOOLS] {
        // An older build has none.
        if binary == AGENT_TOOLS && !debug.join(AGENT_TOOLS).is_file() {
            let _ = fs::remove_file(bin.join(AGENT_TOOLS));
            continue;
        }
        #[cfg(unix)]
        if linked {
            let link = bin.join(binary);
            let _ = fs::remove_file(&link);
            std::os::unix::fs::symlink(fs::canonicalize(debug.join(binary))?, &link)?;
            continue;
        }
        // A rename over the old copy: a stopped server's binary may still be mapped by a process that is exiting.
        let staged = bin.join(format!(".{binary}.new"));
        // CDXC:Cli 2026-12-20 WHY: every Linux package's `ghostex` is a link to its gxserver. As a program of its own here it hid a tool server that started gxserver instead of the CLI, which shipped in 13.8.0.
        #[cfg(unix)]
        if binary == "ghostex" {
            let _ = fs::remove_file(&staged);
            std::os::unix::fs::symlink("gxserver", &staged)?;
            fs::rename(&staged, bin.join(binary))?;
            continue;
        }
        fs::copy(debug.join(binary), &staged)?;
        fs::rename(&staged, bin.join(binary))?;
    }
    let zmx = find_zmx()?;
    let link = bin.join("zmx");
    let _ = fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&zmx, &link)?;
    Ok(())
}

/// macOS: a test server's gxserver and zmx run as their own app bundles, "Ghostex Server (Test)"
/// and "Ghostex Sessions (Test)", with `bin/` links to them as in a release package.
///
/// CDXC:HelperNames 2026-11-21 WHY: a test server ran a loose source zmx, so macOS named the
/// program "zmx" in its prompts: on 2026-11-21 the user got "zmx was prevented from modifying
/// apps" (App Management) from a test server's session and could not tell it was Ghostex. A loose
/// program is also remembered by its file and signature, so each rebuild left another stray row in
/// Privacy & Security. Running both as the main executables of bundles makes macOS name them by
/// their display names and remember them by bundle identifier and signature (the release reasoning
/// in apps/desktop/scripts/package-macos-gxserver-bundles.sh). The identifiers end in `.test`, so
/// nothing a test server is allowed or denied touches the approvals of the real Ghostex Server and
/// Ghostex Sessions. The bundles come from the release script, renamed, and are signed with the
/// identity local builds use (ad hoc when this shell cannot sign, which only costs the test
/// bundles' own approvals at each rebuild). A bundle is rebuilt only when its program changed:
/// replacing it under a running daemon would take that session's grants away (CDXC:Zmx 2026-11-14
/// in server/src/zmx/session_host.rs). zmx session jobs name the test bundle because gxserver
/// reads the identifier from the bundle (`macos_zmx_bundle_identifier`, server/src/zmx/launch.rs).
#[cfg(target_os = "macos")]
mod test_bundles {
    use super::*;

    const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

    pub(super) struct TestBundle {
        /// The folder, identifier and name the release script gives it.
        release_folder: &'static str,
        release_id: &'static str,
        release_name: &'static str,
        pub(super) folder: &'static str,
        pub(super) id: &'static str,
        name: &'static str,
        executable: &'static str,
    }

    pub(super) const SERVER: TestBundle = TestBundle {
        release_folder: "GhostexServer.app",
        release_id: "com.madda.ghostex.gxserver",
        release_name: "Ghostex Server",
        folder: "GhostexServerTest.app",
        id: "com.madda.ghostex.gxserver.test",
        name: "Ghostex Server (Test)",
        executable: "gxserver",
    };

    pub(super) const SESSIONS: TestBundle = TestBundle {
        release_folder: "GhostexSessions.app",
        release_id: "com.madda.ghostex.zmx",
        release_name: "Ghostex Sessions",
        folder: "GhostexSessionsTest.app",
        id: "com.madda.ghostex.zmx.test",
        name: "Ghostex Sessions (Test)",
        executable: "zmx",
    };

    /// Lays out `<bin>/..` (the server's gxserver folder) as a package: the two bundles, `bin/`
    /// links to their programs, and `bin/ghostex`.
    pub(super) fn install(bin: &Path, debug: &Path, linked: bool, zmx: &Path) -> Res {
        let package = bin.parent().ok_or("the bin folder has no parent")?;
        let gxserver = fs::canonicalize(debug.join("gxserver"))?;
        let zmx = fs::canonicalize(zmx)?;
        let sources = [(&SERVER, &gxserver), (&SESSIONS, &zmx)];
        let stale: Vec<&TestBundle> = sources
            .iter()
            .filter(|(bundle, source)| !is_current(package, bundle, source))
            .map(|(bundle, _)| *bundle)
            .collect();
        if !stale.is_empty() {
            build(package, &gxserver, &zmx, &stale)?;
            for (bundle, source) in sources {
                if stale.iter().any(|stale| stale.id == bundle.id) {
                    fs::write(marker(package, bundle), fingerprint(source)?)?;
                }
            }
        }
        for bundle in [&SERVER, &SESSIONS] {
            replace_with_link(
                &bin.join(bundle.executable),
                &format!("../{}/Contents/MacOS/{}", bundle.folder, bundle.executable),
            )?;
        }
        // A release's `ghostex` is a link to its gxserver (a copy of a signed bundle program
        // outside its bundle would be killed by macOS); the debug build's is its own program.
        let ghostex = fs::canonicalize(debug.join("ghostex"))?;
        if ghostex == gxserver {
            replace_with_link(&bin.join("ghostex"), "gxserver")?;
        } else {
            let staged = bin.join(".ghostex.new");
            fs::copy(&ghostex, &staged)?;
            fs::rename(&staged, bin.join("ghostex"))?;
        }
        // A program of its own, not a bundle's, so a copy keeps its signature. An older build has none.
        let agent_tools = bin.join(super::AGENT_TOOLS);
        let _ = fs::remove_file(&agent_tools);
        if debug.join(super::AGENT_TOOLS).is_file() {
            fs::copy(debug.join(super::AGENT_TOOLS), &agent_tools)?;
        }
        // An older release's gxserver reported the build identity of the package it ran from;
        // its copy runs from this one now, so the identity comes along.
        let identity = package.join("build-identity.json");
        let source_identity =
            source_package(&gxserver).map(|root| root.join("build-identity.json"));
        match source_identity.filter(|path| linked && path.is_file()) {
            Some(path) => {
                fs::copy(path, &identity)?;
            }
            None => {
                let _ = fs::remove_file(&identity);
            }
        }
        // Session jobs name the Sessions bundle with AssociatedBundleIdentifiers, which macOS
        // resolves through Launch Services (`register_app_bundles` in server/src/setup.rs).
        for bundle in [&SERVER, &SESSIONS] {
            let _ = output(
                Command::new(LSREGISTER)
                    .arg("-f")
                    .arg(package.join(bundle.folder)),
            );
        }
        Ok(())
    }

    /// Drops the bundles from Launch Services before a server's folder is deleted.
    pub(super) fn unregister(folder: &Path) {
        for bundle in [&SERVER, &SESSIONS] {
            let path = folder.join("gxserver").join(bundle.folder);
            if path.is_dir() {
                let _ = output(Command::new(LSREGISTER).arg("-u").arg(path));
            }
        }
    }

    /// The package a program came from: the folder holding its bundle, or its `bin/`'s parent.
    fn source_package(program: &Path) -> Option<PathBuf> {
        let folder = program.parent()?;
        if folder.ends_with("Contents/MacOS") {
            return folder.parent()?.parent()?.parent().map(Path::to_path_buf);
        }
        folder.parent().map(Path::to_path_buf)
    }

    fn marker(package: &Path, bundle: &TestBundle) -> PathBuf {
        package.join(format!(".{}.source", bundle.folder))
    }

    /// The source program's path, size and change time: a rebuild changes them.
    fn fingerprint(source: &Path) -> Res<String> {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::metadata(source)?;
        Ok(format!(
            "{}\n{}\n{}.{}\n",
            source.display(),
            metadata.len(),
            metadata.mtime(),
            metadata.mtime_nsec()
        ))
    }

    fn is_current(package: &Path, bundle: &TestBundle, source: &Path) -> bool {
        let program = package
            .join(bundle.folder)
            .join("Contents/MacOS")
            .join(bundle.executable);
        program.is_file()
            && fingerprint(source)
                .is_ok_and(|now| fs::read_to_string(marker(package, bundle)).ok() == Some(now))
    }

    /// Makes the release bundles in a staging folder, renames and signs the stale ones, and moves
    /// each over its old copy.
    fn build(package: &Path, gxserver: &Path, zmx: &Path, stale: &[&TestBundle]) -> Res {
        let stage = package.join(".bundles.new");
        let _ = fs::remove_dir_all(&stage);
        fs::create_dir_all(&stage)?;
        let script = root().join("apps/desktop/scripts/package-macos-gxserver-bundles.sh");
        let made = output(
            Command::new(&script)
                .arg(&stage)
                .arg(gxserver)
                .arg(zmx)
                .arg("0.0.0-test"),
        )?;
        if !made.status.success() {
            bail!(
                "{} failed:\n{}",
                script.display(),
                String::from_utf8_lossy(&made.stderr).trim()
            );
        }
        let identity = signing_identity();
        for bundle in stale {
            let staged = stage.join(bundle.release_folder);
            rename_bundle(&staged, bundle)?;
            sign(&staged, &identity)?;
            let target = package.join(bundle.folder);
            let old = package.join(format!(".{}.old", bundle.folder));
            let _ = fs::remove_dir_all(&old);
            if target.exists() {
                fs::rename(&target, &old)?;
            }
            fs::rename(&staged, &target)?;
            let _ = fs::remove_dir_all(&old);
        }
        let _ = fs::remove_dir_all(&stage);
        Ok(())
    }

    /// Gives a release bundle the test identifier and name (its usage strings name it too).
    fn rename_bundle(bundle_path: &Path, bundle: &TestBundle) -> Res {
        let plist = bundle_path.join("Contents/Info.plist");
        let text = fs::read_to_string(&plist)?;
        let release_id = format!("<string>{}</string>", bundle.release_id);
        if !text.contains(&release_id) {
            bail!(
                "{} does not name {}; package-macos-gxserver-bundles.sh changed, so update TestBundle in tooling/xtask/src/test_server.rs.",
                plist.display(),
                bundle.release_id
            );
        }
        let text = text
            .replace(&release_id, &format!("<string>{}</string>", bundle.id))
            .replace(bundle.release_name, bundle.name);
        fs::write(&plist, text)?;
        let lint = output(Command::new("/usr/bin/plutil").arg("-lint").arg(&plist))?;
        if !lint.status.success() {
            bail!("{} is not a valid plist after renaming.", plist.display());
        }
        Ok(())
    }

    fn signing_identity() -> String {
        match crate::codesign::resolve_identity(Path::new("/Applications/Ghostex.app")) {
            Ok(identity) => identity,
            Err(error) => {
                eprintln!(
                    "{error}\nSigning the test server's bundles ad hoc: macOS will ask for their permissions again after each rebuild of its gxserver or zmx. The real Ghostex's approvals are not affected."
                );
                "-".into()
            }
        }
    }

    /// As releases sign the bundles: hardened runtime, no entitlements (codesign-gpui-app.sh).
    fn sign(bundle: &Path, identity: &str) -> Res {
        let _ = output(Command::new("/usr/bin/xattr").arg("-cr").arg(bundle));
        let mut codesign = Command::new("/usr/bin/codesign");
        codesign.arg("--force");
        if identity != "-" {
            codesign.args(["--options", "runtime"]);
            let timestamp = crate::codesign::timestamp_flag();
            if !timestamp.is_empty() {
                codesign.arg(timestamp);
            }
        }
        codesign.args(["--sign", identity]).arg(bundle);
        let signed = output(&mut codesign)?;
        if !signed.status.success() {
            bail!(
                "codesign could not sign {}:\n{}",
                bundle.display(),
                String::from_utf8_lossy(&signed.stderr).trim()
            );
        }
        Ok(())
    }

    /// Replaces a file or link with a link (renamed over it, so the name is never missing).
    fn replace_with_link(path: &Path, target: &str) -> Res {
        let staged = path.with_file_name(format!(
            ".{}.link",
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("program")
        ));
        let _ = fs::remove_file(&staged);
        std::os::unix::fs::symlink(target, &staged)?;
        fs::rename(&staged, path)?;
        Ok(())
    }
}

/// The repository's built zmx first: a test server's daemons then never run from the installed app, whose gxserver treats daemons from its own Resources that it does not track as orphans. The installed app's zmx when the repository has none built.
fn find_zmx() -> Res<PathBuf> {
    let candidates = [
        root().join(".dependencies/zmx/zig-out/bin/zmx"),
        PathBuf::from("/Applications/Ghostex.app/Contents/Resources/Web/gxserver/bin/zmx"),
    ];
    for candidate in &candidates {
        if candidate.is_file()
            && stdout_if_ok(Command::new(candidate).arg("version"))
                .is_some_and(|out| out.contains("wire_generation"))
        {
            if is_debug_zmx(candidate) {
                bail!(
                    "{} is a Debug build: each of its session daemons holds about 86 MB (Zig's debug allocator) instead of about 3 MB. Rebuild it with `zig build -Doptimize=ReleaseSafe` in .dependencies/zmx (as prepare-macos-runtime.sh does), then start the test server again.",
                    candidate.display()
                );
            }
            return Ok(candidate.clone());
        }
    }
    bail!(
        "No working zmx found. Build it with `zig build -Doptimize=ReleaseSafe` in .dependencies/zmx (as prepare-macos-runtime.sh does) or install Ghostex. Looked at:\n  {}",
        candidates
            .iter()
            .map(|c| c.display().to_string())
            .collect::<Vec<_>>()
            .join("\n  ")
    )
}

/// Whether a zmx was built in Debug mode: only a Debug build links Zig's `DebugAllocator` (zmx picks it on `builtin.mode == .debug`), so its symbol name is in the binary.
///
/// CDXC:Zmx 2026-11-12 WHY: a plain `zig build` makes a Debug zmx, and a test server's 64 daemons from one held 2.46 GB (86 MB each against about 3 MB from the ReleaseSafe build the app ships). A daemon keeps running the binary that spawned it, so a later release rebuild of zig-out does not shrink them.
fn is_debug_zmx(path: &Path) -> bool {
    const MARKER: &[u8] = b"heap.debug_allocator.DebugAllocator(";
    fs::read(path).is_ok_and(|bytes| bytes.windows(MARKER.len()).any(|window| window == MARKER))
}

/// CDXC:OfflineHold 2026-11-13 WHY: a test server started from a sandboxed or proxied shell could not connect straight to the agents' API hosts, so it read as offline and held every report; pointing HTTPS_PROXY at its own port was the workaround. gxserver's hidden `--network-status-file` makes its online check read this file instead while it says `online` or `offline` (server/src/network_status/probe.rs), so a test server is online by default and an outage can be tested by switching it, never by cutting the computer's network.
fn network_file(server: &Server) -> PathBuf {
    server.folder.join("network-status")
}

fn check_network_state(state: &str) -> Res {
    if !matches!(state, "online" | "offline" | "probe") {
        bail!("The network state is online, offline or probe (got {state}).");
    }
    Ok(())
}

/// `probe` removes the file, so the server runs the real check.
fn set_network(server: &Server, state: &str) -> Res {
    check_network_state(state)?;
    let file = network_file(server);
    if state == "probe" {
        if file.exists() {
            fs::remove_file(&file)?;
        }
    } else {
        // Written aside and renamed in, so the server never reads a half-written file (which would fall through to the real check for a tick).
        let staged = file.with_extension("new");
        fs::write(&staged, format!("{state}\n"))?;
        fs::rename(&staged, &file)?;
    }
    Ok(())
}

/// A server that runs was started before `--network-status-file` existed when its command line lacks it; it would keep the real check whatever the file says, so the change is refused with the restart that fixes it.
fn require_network_flag(server: &Server) -> Res {
    let Some(pid) = server.pid().filter(|_| server.health().is_some()) else {
        return Ok(());
    };
    let command_line =
        stdout_if_ok(Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]))
            .unwrap_or_default();
    if !command_line.contains("--network-status-file") {
        bail!(
            "Test server {0} was started without the network switch (before it existed). Restart it: cargo xtask test-server stop {0}, then start --name {0} again.",
            server.name
        );
    }
    Ok(())
}

/// A server started with `--binaries` runs another build's gxserver; one older than the network seam ignores the file, so the switch is only claimed for this checkout's build.
fn warn_if_other_build(server: &Server) {
    if fs::symlink_metadata(server.bin().join("gxserver"))
        .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        println!("Note: this server runs the gxserver given with --binaries. A gxserver from 11.6.0 or earlier ignores the network file and keeps the real check.");
    }
}

fn launch(server: &Server) -> Res {
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(server.log_file())?;
    // It execs gxserver, so the pid stays this child's.
    let mut command = server.command(root().join("tooling/agent-run.sh"));
    command
        .arg(server.bin().join("gxserver"))
        .arg("--foreground")
        .arg("--network-status-file")
        .arg(network_file(server))
        .current_dir(&server.folder)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Start gxserver in its own session (and process group) with no controlling terminal so
        // the caller's Ctrl+C or shell exit does not take it down and Linux job control cannot
        // SIGTTIN/SIGTTOU-stop it when `test-server start` runs inside a PTY.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = command.spawn()?;
    let pid = child.id();
    fs::write(server.pid_file(), format!("{pid}\n"))?;
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        if server.health().is_some() {
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            bail!(
                "gxserver exited before it answered. Last log lines ({}):\n{}",
                server.log_file().display(),
                log_tail(&server.log_file())
            );
        }
        sleep_ms(250);
    }
    bail!(
        "gxserver (pid {pid}) did not answer on {} within 90 seconds. Last log lines:\n{}",
        server.base_url(),
        log_tail(&server.log_file())
    )
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn log_tail(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(20)..].join("\n")
}

fn add_projects(server: &Server, projects: &[PathBuf]) -> Res {
    for project in projects {
        let result = output(
            server
                .ghostex()
                .arg("add-project")
                .arg(project)
                .arg("--json"),
        )?;
        if !result.status.success() {
            bail!(
                "ghostex add-project {} failed:\n{}{}",
                project.display(),
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
        }
        let project_id = serde_json::from_slice::<serde_json::Value>(&result.stdout)
            .ok()
            .and_then(|value| value["project"]["projectId"].as_str().map(str::to_string))
            .unwrap_or_else(|| "?".into());
        println!(
            "Added project {} (--project-id {project_id}).",
            project.display()
        );
    }
    Ok(())
}

/// The help and the env lines, after `start` (all on stdout).
fn print_env(server: &Server) {
    print!("{}", env_help(server));
    println!(
        "\nThe env lines ({}):\n{}",
        server.folder.join("env.sh").display(),
        fs::read_to_string(server.folder.join("env.sh"))
            .unwrap_or_default()
            .trim_end()
    );
}

/// The contents of `env.sh`, refused when the file is missing or empty: an `eval` of nothing would
/// leave the shell on the real gxserver without a word.
fn env_lines(server: &Server) -> Res<String> {
    let env_file = server.folder.join("env.sh");
    let lines = fs::read_to_string(&env_file).unwrap_or_default();
    if !lines
        .lines()
        .any(|line| line.starts_with("export GHOSTEX_HOME="))
    {
        bail!(
            "{} is missing or has no GHOSTEX_HOME line. Run `cargo xtask test-server start --name {}` to write it again.",
            env_file.display(),
            server.name
        );
    }
    Ok(lines)
}

fn env_help(server: &Server) -> String {
    let env_file = shell_quote(&server.folder.join("env.sh").display().to_string());
    format!(
        "\nUse it from any shell (each agent Bash call is a new shell, so prefix every call):\n  source {env_file}\n  ghostex sessions\n  ghostex create-agent claude --project-id <id>\n  ghostex web --dist-dir \"$PWD/apps/gpui-web/www/dist\" --no-open --port <free port>\nOr: eval \"$(cargo xtask test-server env {name})\". Never source <(...): macOS /bin/bash 3.2 reads it as empty, and the shell stays on the real gxserver.\n\nWhen done: cargo xtask test-server stop {name}   (or remove {name} to delete its folder too); it also ends a `ghostex web` you started from this env.\nNothing opens on the user's screen: what was asked to open is in {opened}.\nStop anything else you started by its pid, never with pkill/killall by pattern: macOS pkill reads every word after the first pattern as one more pattern.\n",
        name = server.name,
        opened = server.folder.join("opened.log").display()
    )
}

/// Closes the server's sessions, stops it, and clears any launchd job or LaunchAgent left under its label prefix, then any zmx daemon still serving one of its sessions.
fn stop(server: &Server) -> Res {
    let zmx_names = session_zmx_names(server);
    if server.health().is_some() {
        let closed = output(server.ghostex().args(["kill", "all", "--json"]))?;
        let results = serde_json::from_slice::<serde_json::Value>(&closed.stdout)
            .ok()
            .and_then(|value| value["sessions"].as_array().cloned())
            .unwrap_or_default();
        let failed_rows: Vec<String> = results
            .iter()
            .filter(|r| r["ok"] != true)
            .map(|r| {
                let id = r["sessionId"]
                    .as_str()
                    .or_else(|| r["globalRef"].as_str())
                    .unwrap_or("?");
                let title = r["title"].as_str().unwrap_or("");
                if title.is_empty() {
                    id.to_string()
                } else {
                    format!("{id} (\"{title}\")")
                }
            })
            .collect();
        let failed = failed_rows.len();
        if closed.status.success() {
            println!(
                "Closed {} session(s){}.",
                results.len() - failed,
                if failed > 0 {
                    format!(", {failed} failed")
                } else {
                    String::new()
                }
            );
            if !failed_rows.is_empty() {
                eprintln!(
                    "Sessions left open on {}: {}",
                    server.name,
                    failed_rows.join(", ")
                );
            }
        } else {
            eprintln!(
                "ghostex kill all failed (stop-all still kills the daemons): {}{}",
                String::from_utf8_lossy(&closed.stdout).trim(),
                String::from_utf8_lossy(&closed.stderr).trim()
            );
        }
        // A closed session's daemon ends on its own; give it a moment before the control plane goes.
        wait_for_zmx_exit(&zmx_names, Duration::from_secs(5));
        let stopped = output(
            server
                .command(server.bin().join("gxserver"))
                .arg("stop-all"),
        )?;
        println!("{}", String::from_utf8_lossy(&stopped.stdout).trim());
    }
    if let Some(pid) = server.pid() {
        let deadline = Instant::now() + Duration::from_secs(15);
        while pid_alive(pid) && is_this_gxserver(server, pid) && Instant::now() < deadline {
            sleep_ms(200);
        }
        if pid_alive(pid) && is_this_gxserver(server, pid) {
            eprintln!("gxserver pid {pid} did not stop; killing it.");
            kill_pid(pid as i32, true);
        }
        let _ = fs::remove_file(server.pid_file());
    }
    let cleared = clear_launchd(server)?;
    // Only names carrying this server's own id, so nothing of another gxserver is ever signalled.
    let own_prefix = server.server_id().map(|id| format!("{id}-"));
    let own_names: Vec<String> = zmx_names
        .into_iter()
        .filter(|name| {
            own_prefix
                .as_deref()
                .is_some_and(|prefix| name.starts_with(prefix))
        })
        .collect();
    let mut killed = kill_leftover_daemons(&own_names);
    let signalled: Vec<i32> = killed.iter().map(|(pid, _)| *pid).collect();
    killed.extend(kill_own_programs(server, &signalled));
    let killed: Vec<String> = killed.into_iter().map(|(_, what)| what).collect();
    println!(
        "Test server {} stopped{}{}.",
        server.name,
        if cleared.is_empty() {
            String::new()
        } else {
            format!("; removed launchd jobs/agents: {}", cleared.join(", "))
        },
        if killed.is_empty() {
            String::new()
        } else {
            format!(
                "; killed its processes that outlived it: {}",
                killed.join(", ")
            )
        }
    );
    Ok(())
}

/// A recorded pid is only signalled while it is still this server's gxserver, never a process that reused the number.
fn is_this_gxserver(server: &Server, pid: u32) -> bool {
    stdout_if_ok(Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]))
        .is_some_and(|line| line.contains(&server.bin().join("gxserver").display().to_string()))
}

/// The zmx session names of this server's sessions, read before it stops so a daemon that outlives it can be found.
fn session_zmx_names(server: &Server) -> Vec<String> {
    if server.health().is_none() {
        return Vec::new();
    }
    let Some(text) = stdout_if_ok(server.ghostex().args(["sessions", "--json", "--full"])) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    collect_zmx_names(&serde_json::from_str(&text).unwrap_or_default(), &mut names);
    names.sort();
    names.dedup();
    names
}

fn collect_zmx_names(value: &serde_json::Value, names: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if matches!(key.as_str(), "zmxName" | "zmxSessionName" | "sessionName") {
                    if let Some(name) = child
                        .as_str()
                        .filter(|n| n.starts_with('S') && n.contains("-P"))
                    {
                        names.push(name.to_string());
                    }
                }
                collect_zmx_names(child, names);
            }
        }
        serde_json::Value::Array(items) => {
            items.iter().for_each(|item| collect_zmx_names(item, names))
        }
        _ => {}
    }
}

#[cfg(target_os = "macos")]
fn clear_launchd(server: &Server) -> Res<Vec<String>> {
    let prefix = server.label_prefix();
    let uid = unsafe { libc::getuid() };
    let mut cleared = Vec::new();
    let listed = stdout_if_ok(Command::new("/bin/launchctl").arg("list")).unwrap_or_default();
    for label in listed
        .lines()
        .filter_map(|line| line.split('\t').nth(2))
        .filter(|label| label.starts_with(&prefix))
    {
        let _ =
            output(Command::new("/bin/launchctl").args(["bootout", &format!("gui/{uid}/{label}")]));
        cleared.push(label.to_string());
    }
    let agents = home_dir().join("Library/LaunchAgents");
    for entry in fs::read_dir(&agents).into_iter().flatten().flatten() {
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if file_name.starts_with(&prefix) && file_name.ends_with(".plist") {
            fs::remove_file(entry.path())?;
            cleared.push(entry.path().display().to_string());
        }
    }
    Ok(cleared)
}

#[cfg(not(target_os = "macos"))]
fn clear_launchd(_server: &Server) -> Res<Vec<String>> {
    Ok(Vec::new())
}

/// The zmx processes (pid, `<subcommand> <session>`) serving one of these sessions. They are matched by their `zmx <subcommand> … <session name>` command line; session names carry the server's own id, so the user's sessions never match.
fn zmx_processes(zmx_names: &[String]) -> Vec<(i32, String)> {
    if zmx_names.is_empty() {
        return Vec::new();
    }
    let processes =
        stdout_if_ok(Command::new("ps").args(["-axwwo", "pid=,command="])).unwrap_or_default();
    let mut found = Vec::new();
    for line in processes.lines() {
        let Some((pid, command)) = line.trim().split_once(' ') else {
            continue;
        };
        let words: Vec<&str> = command.split_whitespace().collect();
        let is_zmx = words
            .first()
            .is_some_and(|program| program.ends_with("/zmx") || *program == "zmx");
        if let (true, Ok(pid)) = (is_zmx, pid.parse::<i32>()) {
            if let Some(name) = zmx_names.iter().find(|name| words.contains(&name.as_str())) {
                found.push((pid, format!("{} {name}", words.get(1).unwrap_or(&"?"))));
            }
        }
    }
    found
}

/// Waits up to `timeout` for every zmx process of these sessions to exit.
fn wait_for_zmx_exit(zmx_names: &[String], timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while !zmx_processes(zmx_names).is_empty() && Instant::now() < deadline {
        sleep_ms(200);
    }
}

fn kill_leftover_daemons(zmx_names: &[String]) -> Vec<(i32, String)> {
    zmx_processes(zmx_names)
        .into_iter()
        .map(|(pid, what)| {
            kill_pid(pid, false);
            (pid, format!("zmx {what} (pid {pid})"))
        })
        .collect()
}

/// Ends whatever still runs one of this server's own programs (a `ghostex web` started after sourcing its env.sh, a
/// `zmx attach` client), so a thread never has to stop them by a name pattern.
///
/// CDXC:Build 2026-11-25 WHY: a thread cleaned up its detached `ghostex web` servers with
/// `pkill -f "web --dist-dir" -P 1`. macOS pkill reads every word after the first pattern as another pattern, so it
/// sent SIGTERM to every process of the user whose command line held "1" or "-P": the zmx daemon of every running
/// session on the user's real gxserver (17 agents' terminals ended at 05:14:52 and were restarted), the tailcat
/// helpers, app shims and system extensions. A process is matched here by the real path of its executable, which
/// lies inside this server's own `gxserver/` folder, never by its command line, so nothing of the user's or of
/// another server is ever signalled. The one exception is the browser of a `--display` server: its executable
/// must be a Chromium one and its profile the folder inside this server's own.
fn kill_own_programs(server: &Server, signalled: &[i32]) -> Vec<(i32, String)> {
    let Ok(package) = fs::canonicalize(server.folder.join("gxserver")) else {
        return Vec::new();
    };
    let me = std::process::id() as i32;
    let browser = server.browser_argument();
    let processes =
        stdout_if_ok(Command::new("ps").args(["-axwwo", "pid=,command="])).unwrap_or_default();
    let ended: Vec<(i32, String)> = processes
        .lines()
        .filter_map(|line| {
            let (pid, command) = line.trim().split_once(' ')?;
            let pid = pid
                .parse::<i32>()
                .ok()
                .filter(|pid| *pid != me && !signalled.contains(pid))?;
            executable_path(pid).filter(|path| {
                path.starts_with(&package)
                    || (command.contains(&browser)
                        && path
                            .file_name()
                            .is_some_and(|name| name.to_string_lossy().starts_with("chrom")))
            })?;
            kill_pid(pid, false);
            let command: String = command.trim().chars().take(80).collect();
            Some((pid, format!("{command} (pid {pid})")))
        })
        .collect();
    // `remove` deletes the folders next, and a browser still writes into its profile as it closes.
    let deadline = Instant::now() + Duration::from_secs(5);
    while ended.iter().any(|(pid, _)| pid_alive(*pid as u32)) && Instant::now() < deadline {
        sleep_ms(100);
    }
    ended
}

#[cfg(target_os = "macos")]
fn executable_path(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length =
        unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (length > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&buffer[..length as usize])))
}

#[cfg(target_os = "linux")]
fn executable_path(pid: i32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn executable_path(_pid: i32) -> Option<PathBuf> {
    None
}

fn list() -> Res<i32> {
    let mut servers: Vec<Server> = fs::read_dir(servers_root())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            match Server::load(&name) {
                Ok(server) => Some(server),
                Err(error) => {
                    if entry.path().join(RECORD_FILE).exists() {
                        println!("{name:<20} invalid: {error}");
                    }
                    None
                }
            }
        })
        .collect();
    servers.sort_by(|a, b| a.name.cmp(&b.name));
    if servers.is_empty() {
        println!("No test servers ({}).", servers_root().display());
        return Ok(0);
    }
    for server in servers {
        let state = match server.health() {
            Some(health) => format!(
                "running, pid {}",
                health["pid"].as_u64().map_or("?".into(), |p| p.to_string())
            ),
            // A server that answers 401 or stays silent still runs; only a refused connection is stopped.
            None => match server.token().map(|token| {
                crate::gxserver::probe(&server.base_url(), &token, Duration::from_secs(2))
            }) {
                Some(probe) if probe.answered() => format!("running, but {}", probe.describe()),
                Some(crate::gxserver::Probe::NoAnswer(
                    crate::http::NoAnswer::TimedOut | crate::http::NoAnswer::Failed,
                )) => "holds its port but does not answer".to_string(),
                _ => "stopped".to_string(),
            },
        };
        println!(
            "{:<20} port {}  {:<22} {}",
            server.name,
            server.port,
            state,
            server.folder.display()
        );
    }
    Ok(0)
}

/// VISUAL and EDITOR as a test server's sessions should inherit them. A shell inside one of the
/// user's Ghostex sessions has both pointing at the real server's prompt-editor wrapper (the machine's
/// own editor is kept in `GHOSTEX_PROMPT_EDITOR_MACHINE_*`, which `INHERITED_PREFIXES` drops), so a
/// test session took the real wrapper as the machine editor and chained into the real profile.
fn machine_editor_variables() -> Vec<(&'static str, Option<String>)> {
    [
        ("VISUAL", "GHOSTEX_PROMPT_EDITOR_MACHINE_VISUAL"),
        ("EDITOR", "GHOSTEX_PROMPT_EDITOR_MACHINE_EDITOR"),
    ]
    .into_iter()
    .filter(|(key, _)| std::env::var(key).is_ok_and(|value| value.ends_with("/prompt-editor")))
    .map(|(key, machine)| (key, std::env::var(machine).ok().filter(|v| !v.is_empty())))
    .collect()
}

fn idle_limit() -> Duration {
    let hours = std::env::var("GHOSTEX_TEST_SERVER_IDLE_HOURS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_IDLE_HOURS);
    Duration::from_secs(hours * 3600)
}

/*
CDXC:Build 2026-12-08 DECISION:
User approved "auto-stop idle test servers" (speed plan Q914): four forgotten test servers ran next to 23 live sessions and several builds (load average 22.3 on 32 cores). Every `start` and `list` stops a running server nobody used for `idle_limit` (3 hours; activity is `source env.sh`, `env`, `start`, `network`), keeping its folders so `start --name` brings it back; `--keep` exempts one for long debugging runs. Only stopped, never removed.
*/
fn reap_idle(except: Option<&str>) -> Res {
    let limit = idle_limit();
    if limit.is_zero() {
        return Ok(());
    }
    let Ok(entries) = fs::read_dir(servers_root()) else {
        return Ok(());
    };
    let now = std::time::SystemTime::now();
    let idle: Vec<Server> = entries
        .flatten()
        .filter_map(|entry| Server::load(&entry.file_name().to_string_lossy()).ok())
        .filter(|server| Some(server.name.as_str()) != except)
        .filter(|server| !server.folder.join(KEEP_FILE).exists())
        // An env.sh written before the reaper never stamps its use, so its server is left alone.
        .filter(|server| {
            fs::read_to_string(server.folder.join("env.sh"))
                .is_ok_and(|env| env.contains(LAST_USED_FILE))
        })
        .filter(|server| {
            server
                .last_used()
                .and_then(|used| now.duration_since(used).ok())
                .is_some_and(|age| age > limit)
        })
        .filter(|server| server.pid().is_some_and(pid_alive) || server.health().is_some())
        .collect();
    if idle.is_empty() {
        return Ok(());
    }
    let _lock = lock()?;
    for server in idle {
        println!(
            "Stopping test server {}: unused for over {} hours (`start --name {0}` brings it back, `--keep` exempts it).",
            server.name,
            limit.as_secs() / 3600
        );
        if let Err(error) = stop(&server) {
            eprintln!("Could not stop test server {}: {error}", server.name);
        }
    }
    Ok(())
}
