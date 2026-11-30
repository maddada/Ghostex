//! The MSP connection to `muse serve`: Meta's `muse-code-sdk` crate does the framing, the
//! `initialize` handshake (with its schema-fingerprint check), request/response matching and the
//! notification stream; this file starts the child, says who Ghostex is, and sends MSP methods.

use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use muse_code_sdk::connection::{Connection, StdioTransport};
use muse_code_sdk::handshake::Handshake;
use muse_code_sdk::msp::{ClientInfo, InitializeParams, Notification};
use serde_json::{Map, Value};
use tokio::runtime::Runtime;
use tokio::sync::broadcast;

use super::super::child_lifetime::{ChildLifetime, ChildRecordTarget};

/// How long one MSP request may take before the driver gives up on it.
pub(super) const MSP_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// `muse serve` loads its catalog and credentials before it answers `initialize`.
pub(super) const MSP_STARTUP_TIMEOUT: Duration = Duration::from_secs(45);

/// The live MSP connection, usable from the driver's blocking threads.
pub(super) struct MuseWire {
    runtime: Runtime,
    connection: Connection,
    command_seq: AtomicU64,
    pub(super) server_version: Option<String>,
    pub(super) fingerprint_warning: Option<String>,
}

/// Start `muse serve` with Ghostex's orphan cleanup attached, then run the MSP handshake.
pub(super) fn spawn_muse_serve(
    prog: &str,
    base_argv: &[String],
    envs: &[(String, String)],
    cwd: &str,
    record_target: Option<&ChildRecordTarget>,
) -> Result<(Child, ChildLifetime, Arc<MuseWire>), String> {
    let mut child = super::super::child_lifetime::end_with_host(&mut Command::new(prog))
        .env_remove(super::super::channel::ACP_CHANNEL_SECRET_ENV)
        .env("GHOSTEX_CHAT_CHANNEL_DISABLED", "1")
        .envs(envs.iter().cloned())
        .args(base_argv)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Failed to start `{prog} {}`: {err}", base_argv.join(" ")))?;
    let mut lifetime = ChildLifetime::attach(&child, record_target);
    let fail = |child: &mut Child, lifetime: &mut ChildLifetime, msg: String| {
        super::super::child_lifetime::force_kill_child(child);
        lifetime.cleanup();
        Err(msg)
    };
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return fail(
            &mut child,
            &mut lifetime,
            "Failed to open the pipes to `muse serve`.".to_string(),
        );
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            return fail(
                &mut child,
                &mut lifetime,
                format!("Could not start the Muse Code connection: {err}"),
            )
        }
    };
    let handshake = runtime.block_on(async {
        let stdin = tokio::process::ChildStdin::from_std(stdin)
            .map_err(|err| format!("Could not open the pipe to `muse serve`: {err}"))?;
        let stdout = tokio::process::ChildStdout::from_std(stdout)
            .map_err(|err| format!("Could not open the pipe from `muse serve`: {err}"))?;
        let (connection, driver) = Connection::new(StdioTransport::new(stdin, stdout));
        tokio::spawn(driver.run());
        let initialized = tokio::time::timeout(
            MSP_STARTUP_TIMEOUT,
            Handshake::new(connection).initialize(initialize_params()),
        )
        .await
        .map_err(|_| "Muse Code did not answer `initialize` in time.".to_string())?
        .map_err(|err| format!("Muse Code refused the session handshake: {err}"))?;
        let server_version = Some(initialized.initialize_result.server_info.version.clone())
            .filter(|v| !v.trim().is_empty());
        let warning = initialized
            .fingerprint_warning
            .as_ref()
            .map(|w| format!("{w:?}"));
        Ok::<_, String>((initialized.connection().clone(), server_version, warning))
    });
    let (connection, server_version, fingerprint_warning) = match handshake {
        Ok(parts) => parts,
        Err(err) => return fail(&mut child, &mut lifetime, err),
    };
    let wire = Arc::new(MuseWire {
        runtime,
        connection,
        command_seq: AtomicU64::new(0),
        server_version,
        fingerprint_warning,
    });
    Ok((child, lifetime, wire))
}

/// CDXC:AgentProviders 2026-11-29 WHY: the SDK's high-level `MuseClient` always sends its own
/// `clientInfo` ("muse_code_sdk"), and every Native host identifies as Ghostex with the app's
/// version (CDXC:AgentProviders 2026-11-26 in `acp/mod.rs`), so the driver runs the SDK's own
/// `Handshake` with Ghostex's identity on the SDK's public connection layer.
fn initialize_params() -> InitializeParams {
    let info = super::super::client_info();
    InitializeParams {
        client_info: ClientInfo {
            name: info["name"].as_str().unwrap_or("ghostex").to_string(),
            version: info["version"].as_str().unwrap_or_default().to_string(),
            title: info["title"].as_str().map(str::to_string),
        },
        capabilities: None,
    }
}

impl MuseWire {
    /// A fresh MSP command id (UUIDv7 layout: 48-bit time, version 7, variant bits).
    pub(super) fn command_id(&self) -> String {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64)
            & 0x0000_ffff_ffff_ffff;
        let seq = self.command_seq.fetch_add(1, Ordering::Relaxed);
        let random = u128::from_le_bytes(*uuid::Uuid::new_v4().as_bytes()) as u64;
        let mixed = random ^ seq.rotate_left(40) ^ u64::from(std::process::id()).rotate_left(17);
        format!(
            "{:08x}-{:04x}-7{:03x}-{:x}{:03x}-{:012x}",
            millis >> 16,
            millis & 0xffff,
            (mixed >> 52) & 0x0fff,
            0x8 | ((mixed >> 50) & 0x3),
            (mixed >> 38) & 0x0fff,
            mixed & 0x0000_ffff_ffff_ffff
        )
    }

    /// Send one MSP request and wait for its result (or its error, as plain text).
    pub(super) fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let params = match params {
            Value::Object(map) => Some(map),
            Value::Null => None,
            other => {
                let mut map = Map::new();
                map.insert("value".to_string(), other);
                Some(map)
            }
        };
        let connection = self.connection.clone();
        let method_name = method.to_string();
        self.runtime.block_on(async move {
            match tokio::time::timeout(timeout, connection.request(method_name.clone(), params))
                .await
            {
                Err(_) => Err(format!("Muse Code did not answer `{method_name}` in time.")),
                Ok(Err(err)) => Err(describe_request_error(&err)),
                Ok(Ok(result)) => Ok(Value::Object(result)),
            }
        })
    }

    /// Run `request` on the runtime without waiting (fire and report errors through `on_error`).
    pub(super) fn request_detached<F>(&self, method: &str, params: Value, on_error: F)
    where
        F: FnOnce(String) + Send + 'static,
    {
        let connection = self.connection.clone();
        let method_name = method.to_string();
        let params = params.as_object().cloned();
        self.runtime.spawn(async move {
            match tokio::time::timeout(
                MSP_REQUEST_TIMEOUT * 4,
                connection.request(method_name.clone(), params),
            )
            .await
            {
                Err(_) => on_error(format!("Muse Code did not answer `{method_name}` in time.")),
                Ok(Err(err)) => on_error(describe_request_error(&err)),
                Ok(Ok(_)) => {}
            }
        });
    }

    /// Every server notification from now on (and the routed `approval/request` /
    /// `userInput/request` payloads, which also arrive as `approval/requested` /
    /// `userInput/requested` view events).
    pub(super) fn subscribe(&self) -> broadcast::Receiver<Notification> {
        self.connection.subscribe_notifications()
    }

    /// Spawn a task on the connection's runtime.
    pub(super) fn spawn<F>(&self, future: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.runtime.spawn(future);
    }

    /// Stop the connection's transport loop (stdin EOF lets `muse serve` drain and exit).
    pub(super) fn close(&self) {
        let connection = self.connection.clone();
        self.runtime
            .block_on(async move { connection.close().await });
    }
}

fn describe_request_error(err: &muse_code_sdk::connection::ConnectionError) -> String {
    let text = err.to_string();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        "Muse Code refused the request.".to_string()
    } else {
        trimmed.to_string()
    }
}
