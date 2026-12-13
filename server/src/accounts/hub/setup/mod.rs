//! `POST /api/cliproxyHubSetup`: sets up a CLIProxyAPI hub on this computer for `ghostex accounts
//! hub setup` (ghostex_cli/accounts_hub_setup.rs), run here or from a connected computer with
//! `--computer`. It turns the CLIProxyAPI extension on, takes over a hub this computer already runs
//! as a background service (or installs CLIProxyAPI and adds Ghostex's own service), gives it new
//! keys, waits until it answers, connects this computer to it, and answers the address and keys so
//! the computer that asked can connect too. Nothing it logs or keeps outside the hub list holds a
//! key.
//!
//! CDXC:AgentProviders 2026-12-13 DECISION in ../mod.rs (the user may have Ghostex set up a hub).
//! WHY: who may is the same as for the built-in extension switches (machine_extensions.rs
//! `may_switch_with`): the user's own terminal or SSH on this computer, or a connected computer's
//! relay vouching that the user there sent it, when the owner's app connected that computer. An
//! agent session, a Ghostex terminal pane and a phone are refused, with a security-log entry.

pub(crate) mod config;
mod install;
mod service;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::domain::DomainStateError;
use crate::managed_tools::jobs::Log;
use crate::paths::GxserverPaths;
use crate::security::Principal;
use crate::server::AppState;
use config::{Listen, DEFAULT_PORT};
use ghostex_settings_catalog::built_in_extensions::CLI_PROXY_API;

pub(crate) const ENDPOINT: &str = "/api/cliproxyHubSetup";

const REFUSAL: &str = "Only you can set up a CLIProxyAPI hub: run ghostex accounts hub setup from a terminal outside Ghostex or over SSH, or from a computer connected to this one with --computer. Agent sessions and Ghostex terminal panes can't.";

static RUNNING: AtomicBool = AtomicBool::new(false);

/// What the running (or last) setup has done so far, for `action: "progress"`: Settings >
/// Accounts shows it while the setup call is still open. Never holds a key.
static PROGRESS: Mutex<String> = Mutex::new(String::new());

/// Adds `text` as the setup's managed-tools log writes it: whole lines, or download chunks that
/// redraw their line with `\r`.
fn progress_text(text: &str) {
    if let Ok(mut progress) = PROGRESS.lock() {
        progress.push_str(text);
    }
}

fn progress(line: &str) {
    progress_text(&format!("{line}\n"));
}

/// The progress so far as lines, each as its last redraw left it.
fn progress_lines() -> Vec<String> {
    let text = PROGRESS.lock().map(|text| text.clone()).unwrap_or_default();
    text.split('\n')
        .filter_map(|line| line.rsplit('\r').find(|part| !part.trim().is_empty()))
        .map(|line| line.trim().to_string())
        .collect()
}

/// Clears [`RUNNING`] when the setup ends, however it ends.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

fn audit(outcome: crate::audit::Outcome) {
    crate::audit::record(
        crate::audit::Action::new(
            "accounts.hubSetup",
            format!(
                "Set up a CLIProxyAPI hub on {}",
                crate::connected_computers::this_computer_name()
            ),
        )
        .target("CLIProxyAPI"),
        crate::audit::Actor::current(),
        outcome,
        None,
    );
}

/// What the caller asked for.
struct Options {
    label: Option<String>,
    listen: Option<String>,
    port: Option<u16>,
    connect_here: bool,
}

impl Options {
    fn read(params: &Map<String, Value>) -> Result<Self, DomainStateError> {
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let port = match params.get("port").and_then(Value::as_u64) {
            None => None,
            Some(port @ 1..=65535) => Some(port as u16),
            Some(_) => {
                return Err(DomainStateError::bad_request(
                    "Give a port from 1 to 65535.",
                ))
            }
        };
        Ok(Self {
            label: text("label").filter(|label| label.len() < 120),
            listen: text("listen"),
            port,
            connect_here: params.get("connectHere").and_then(Value::as_bool) != Some(false),
        })
    }
}

pub(crate) async fn dispatch(
    state: &AppState,
    caller: &Principal,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    if !crate::machine_extensions::may_switch_with(caller, params) {
        audit(crate::audit::Outcome::Refused(REFUSAL.to_string()));
        return Err(DomainStateError {
            code: "forbidden",
            message: REFUSAL.to_string(),
        });
    }
    if params.get("action").and_then(Value::as_str) == Some("progress") {
        return Ok(json!({
            "running": RUNNING.load(Ordering::SeqCst),
            "lines": progress_lines(),
        }));
    }
    let options = Options::read(params)?;
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err(DomainStateError::bad_request(
            "A hub setup is already running on this computer. Wait for it to finish.",
        ));
    }
    let running = Running;
    if let Ok(mut text) = PROGRESS.lock() {
        text.clear();
    }
    progress("Turning on the CLIProxyAPI extension…");
    let from_another_computer = matches!(caller, Principal::Peer { .. });
    if let Err(error) = crate::machine_extensions::apply(state, CLI_PROXY_API, true).await {
        audit(crate::audit::Outcome::Failed(error.message.clone()));
        return Err(error);
    }
    let paths = state.paths.clone();
    let answer = tokio::task::spawn_blocking(move || {
        let _running = running;
        set_up(&paths, &options, from_another_computer)
    })
    .await
    .map_err(|error| DomainStateError::bad_request(error.to_string()))
    .and_then(|answer| answer.map_err(DomainStateError::bad_request));
    match &answer {
        Ok(_) => audit(crate::audit::Outcome::Done),
        Err(error) => audit(crate::audit::Outcome::Failed(error.message.clone())),
    }
    answer
}

/// 32 random bytes, base64url without padding: safe in YAML quotes and HTTP headers.
fn random_key() -> String {
    use base64::Engine;
    use rand::Rng;
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn tailscale_ipv4() -> Option<String> {
    crate::remote_access::tailscale::read_tailscale_status()
        .ip
        .filter(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok())
}

/// Where a new hub listens, or where `--listen` moves one.
fn wanted_host(listen: Option<&str>) -> Result<String, String> {
    match listen.unwrap_or("tailscale") {
        "tailscale" => Ok(tailscale_ipv4().unwrap_or_else(|| "127.0.0.1".into())),
        "local" => Ok("127.0.0.1".into()),
        ip if ip.parse::<std::net::IpAddr>().is_ok() => Ok(ip.to_string()),
        other => Err(format!(
            "--listen takes tailscale, local or an IP address, not {other}."
        )),
    }
}

/// The address other computers use for a hub listening on `listen`.
fn address_of(listen: &Listen) -> String {
    let host = match listen.host.as_str() {
        "" | "0.0.0.0" | "::" => tailscale_ipv4().unwrap_or_else(|| "127.0.0.1".into()),
        host => host.to_string(),
    };
    format!("http://{host}:{}", listen.port)
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, text)
        .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// A copy of the config beside it, kept before Ghostex changes it.
fn back_up(config: &Path) -> Result<PathBuf, String> {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let backup = config.with_file_name(format!(
        "{}.ghostex-backup-{stamp}",
        config
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "config.yaml".into())
    ));
    std::fs::copy(config, &backup)
        .map_err(|error| format!("Could not back up {}: {error}", config.display()))?;
    Ok(backup)
}

fn port_free(listen: &Listen) -> bool {
    let host = if listen.host.is_empty() {
        "0.0.0.0"
    } else {
        &listen.host
    };
    std::net::TcpListener::bind((host, listen.port)).is_ok()
}

/// Waits until the hub answers its client API with `client_key`.
fn wait_until_up(address: &str, client_key: &str) -> Result<(), String> {
    let started = Instant::now();
    loop {
        match super::client::check_client_key(address, client_key) {
            Ok(()) => return Ok(()),
            Err(error) if started.elapsed() >= Duration::from_secs(45) => {
                return Err(format!(
                    "The hub didn't answer at {address} after it started: {error}"
                ))
            }
            Err(_) => std::thread::sleep(Duration::from_millis(750)),
        }
    }
}

fn set_up(
    paths: &GxserverPaths,
    options: &Options,
    from_another_computer: bool,
) -> Result<Value, String> {
    let log = Log::new(|text| progress_text(&text));
    let client_key = random_key();
    let management_key = random_key();
    let moved = match (&options.listen, options.port) {
        (None, None) => None,
        (listen, port) => Some((listen.clone(), port)),
    };
    let existing = service::find_existing();
    let (binary, version, config_path, adopted, backup, listen, note) = match existing {
        Some(existing) => {
            log.line(&format!(
                "Found a hub already running as {}; taking it over.",
                existing.name
            ));
            let text = std::fs::read_to_string(&existing.config).map_err(|error| {
                format!(
                    "Found the hub service {}, but could not read its config {}: {error}",
                    existing.name,
                    existing.config.display()
                )
            })?;
            let current = config::listen_of(&text);
            let listen = match &moved {
                None => None,
                Some((listen, port)) => Some(Listen {
                    host: match listen {
                        Some(listen) => wanted_host(Some(listen))?,
                        None => current.host.clone(),
                    },
                    port: port.unwrap_or(current.port),
                }),
            };
            let changed = config::adopt(&text, &client_key, &management_key, listen.as_ref())?;
            let backup = back_up(&existing.config)?;
            write_private(&existing.config, &changed)?;
            log.line("Saved a copy of its config and gave it new keys. Restarting it…");
            service::restart(&existing.name)?;
            let version = install::version_of(&existing.binary).unwrap_or_default();
            (
                existing.binary,
                version,
                existing.config,
                true,
                Some(backup),
                listen.unwrap_or(current),
                None,
            )
        }
        None => {
            let folder = home_dir().join(".cli-proxy-api");
            let config_path = folder.join("config.yaml");
            if config_path.exists() {
                return Err(format!(
                    "{} exists but no background service runs it. Start it as a service, or move it aside and run setup again.",
                    config_path.display()
                ));
            }
            let listen = Listen {
                host: wanted_host(options.listen.as_deref())?,
                port: options.port.unwrap_or(DEFAULT_PORT),
            };
            if !port_free(&listen) {
                return Err(format!(
                    "Something on this computer already listens on {}:{}. Stop it, or pick another port with --port.",
                    listen.host, listen.port
                ));
            }
            log.line("No hub runs here yet; getting the newest CLIProxyAPI…");
            let (binary, version) = install::ensure(&log)?;
            write_private(
                &config_path,
                &config::fresh(&listen, &client_key, &management_key, &folder),
            )?;
            log.line("Wrote its config. Starting it as a background service…");
            let note = service::install_and_start(&binary, &config_path)?;
            (binary, version, config_path, false, None, listen, note)
        }
    };
    let address = address_of(&listen);
    log.line(&format!("Waiting for the hub to answer at {address}…"));
    wait_until_up(&address, &client_key)?;
    log.line("The hub answers.");
    let accounts = super::client::auth_files(&address, &management_key)
        .map(|files| files.len())
        .unwrap_or(0);
    let label = options
        .label
        .clone()
        .unwrap_or_else(crate::connected_computers::this_computer_name);
    let connected_here =
        options.connect_here && connect(paths, &address, &label, &client_key, &management_key)?;
    let reachable = !config::is_loopback(&listen.host);
    let mut notes: Vec<String> = note.into_iter().collect();
    if from_another_computer && !reachable {
        notes.push(
            "The hub listens on 127.0.0.1, so only this computer can reach it. Run setup again with --listen tailscale to reach it from your other computers.".into(),
        );
    }
    if connected_here {
        log.line(&format!(
            "Added it to the hub list on {}.",
            crate::connected_computers::this_computer_name()
        ));
    }
    let log_lines = progress_lines();
    Ok(json!({
        "computer": crate::connected_computers::this_computer_name(),
        "label": label,
        "address": address,
        "clientKey": client_key,
        "managementKey": management_key,
        "version": version,
        "binary": binary.display().to_string(),
        "config": config_path.display().to_string(),
        "backup": backup.map(|path| path.display().to_string()),
        "adopted": adopted,
        "accounts": accounts,
        "connectedHere": connected_here,
        "reachableFromOtherComputers": reachable,
        "notes": notes,
        "log": log_lines,
    }))
}

/// Adds the hub to this computer's hub list, or gives the one already there its new keys.
fn connect(
    paths: &GxserverPaths,
    address: &str,
    label: &str,
    client_key: &str,
    management_key: &str,
) -> Result<bool, String> {
    let saved = {
        let _lock = super::store::lock();
        super::store::read(paths)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|hub| hub.url == address)
    };
    let mut params = Map::new();
    match saved {
        Some(hub) => {
            params.insert("operation".into(), json!("hubUpdate"));
            params.insert("hubId".into(), json!(hub.id));
        }
        None => {
            params.insert("operation".into(), json!("hubAdd"));
            params.insert("url".into(), json!(address));
            params.insert("label".into(), json!(label));
        }
    }
    params.insert("clientKey".into(), json!(client_key));
    params.insert("managementKey".into(), json!(management_key));
    super::handle(paths, &params).map_err(|error| error.message)?;
    Ok(true)
}
