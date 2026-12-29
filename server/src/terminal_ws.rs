#[cfg(not(windows))]
use std::env;
use std::{
    collections::HashMap,
    io::{Read, Write},
};

use axum::{
    extract::ws::{Message, WebSocket},
    http::Uri,
};
use futures_util::{SinkExt, StreamExt};
use portable_pty::{
    native_pty_system, Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtySize,
};
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, oneshot};

use crate::{
    agents::read_agent_settings,
    auth::{authenticate_socket, DeviceApiTokens, DeviceSocket},
    constants::GXSERVER_PROTOCOL_VERSION,
    domain::DomainRepository,
    paths::GxserverPaths,
    storage::open_gxserver_database,
    zmx::{dispatch_zmx_lifecycle_endpoint, ZmxEndpointError, ZmxServerContext},
};

const DEFAULT_COLS: u16 = 120;
const DEFAULT_ROWS: u16 = 30;

#[derive(Clone)]
pub(crate) struct TerminalWsState {
    pub auth_token: String,
    pub device_api_tokens: DeviceApiTokens,
    /// The desktop's owner sessions, which open a terminal like the token file does.
    pub owner_sessions: crate::security::SessionTokens,
    pub base_url: String,
    pub paths: GxserverPaths,
    pub server_id: String,
    /// Typing into a terminal here counts as using its session (`ClientPresence::note_session_used`).
    pub client_presence: std::sync::Arc<crate::client_presence::ClientPresence>,
}

struct AttachMetadata {
    attach_command: String,
    cwd: String,
    zmx_name: String,
    /// What a `clearLine` control types: the session shell's own line clear (`session_line_clear_input`).
    line_clear: String,
}

struct SpawnedTerminal {
    child: Box<dyn Child + Send + Sync>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
}

pub(crate) async fn handle_terminal_socket(
    mut socket: WebSocket,
    uri: Uri,
    state: TerminalWsState,
) {
    let query = terminal_query(&uri);
    let Some(device_socket) = query.get("authToken").and_then(|token| {
        authenticate_socket(
            token,
            &state.auth_token,
            &state.device_api_tokens,
            &state.owner_sessions,
        )
        .ok()
    }) else {
        send_error_and_close(
            &mut socket,
            "unauthorized",
            "gxserver auth token is required for this endpoint.",
        )
        .await;
        return;
    };
    let protocol_version = query.get("protocolVersion");
    if protocol_version.and_then(|value| value.parse::<u64>().ok())
        != Some(GXSERVER_PROTOCOL_VERSION)
    {
        let actual = protocol_version.map(String::as_str).unwrap_or("undefined");
        send_error_and_close(
            &mut socket,
            "protocolMismatch",
            &format!(
                "gxserver protocol mismatch. Expected protocol {GXSERVER_PROTOCOL_VERSION}, got {actual}. Update Ghostex and gxserver so their protocol versions match."
            ),
        )
        .await;
        return;
    }
    let (Some(project_id), Some(session_id)) = (
        query.get("projectId").cloned(),
        query.get("sessionId").cloned(),
    ) else {
        send_error_and_close(
            &mut socket,
            "notFound",
            "The requested gxserver terminal session does not exist.",
        )
        .await;
        return;
    };
    let client_presence = state.client_presence.clone();
    let (used_project_id, used_session_id) = (project_id.clone(), session_id.clone());
    let note_use = move || client_presence.note_session_used(&used_project_id, &used_session_id);
    let cols = query_dimension(&query, "cols", DEFAULT_COLS);
    let rows = query_dimension(&query, "rows", DEFAULT_ROWS);
    let metadata_state = state.clone();
    let metadata = tokio::select! {
        biased;
        _ = DeviceSocket::revoked(device_socket.as_ref()) => return,
        result = tokio::task::spawn_blocking(move || {
            resolve_attach_metadata(&metadata_state, project_id, session_id)
        }) => result,
    };
    let metadata = match metadata {
        Ok(Ok(metadata)) => metadata,
        Ok(Err((code, message))) => {
            send_error_and_close(&mut socket, code, &message).await;
            return;
        }
        Err(error) => {
            send_error_and_close(
                &mut socket,
                "providerNotRunning",
                &format!("Unable to resolve terminal attach metadata: {error}"),
            )
            .await;
            return;
        }
    };
    let zmx_name = metadata.zmx_name.clone();
    let line_clear = metadata.line_clear.clone();
    let mut spawn = tokio::task::spawn_blocking(move || spawn_terminal(metadata, cols, rows));
    let spawned = tokio::select! {
        biased;
        _ = DeviceSocket::revoked(device_socket.as_ref()) => {
            drop(socket);
            // If the blocking spawn already started, it may still create a PTY.
            spawn.abort();
            if let Ok(Ok(spawned)) = spawn.await {
                cleanup_terminal(spawned.killer, spawned.child, None, None).await;
            }
            return;
        }
        result = &mut spawn => result,
    };
    let spawned = match spawned {
        Ok(Ok(spawned)) => spawned,
        Ok(Err(message)) => {
            send_error_and_close(&mut socket, "providerNotRunning", &message).await;
            return;
        }
        Err(error) => {
            send_error_and_close(
                &mut socket,
                "providerNotRunning",
                &format!("Unable to spawn terminal attach process: {error}"),
            )
            .await;
            return;
        }
    };
    run_terminal_socket(
        socket,
        spawned,
        zmx_name,
        line_clear,
        cols,
        rows,
        device_socket,
        note_use,
    )
    .await;
}

fn resolve_attach_metadata(
    state: &TerminalWsState,
    project_id: String,
    session_id: String,
) -> Result<AttachMetadata, (&'static str, String)> {
    let db = open_gxserver_database(&state.paths).map_err(|error| {
        (
            "providerNotRunning",
            format!("Unable to open gxserver state: {error}"),
        )
    })?;
    let repository = DomainRepository::new(&db, &state.server_id);
    let _ = crate::new_chat_openers::note(
        &db,
        &repository,
        &project_id,
        &session_id,
        crate::new_chat_openers::TERMINAL,
    );
    let agent_settings = read_agent_settings(&db).map_err(|error| {
        (
            "providerNotRunning",
            format!("Unable to read gxserver agent settings: {error}"),
        )
    })?;
    let line_clear = repository
        .get_session(&project_id, &session_id)
        .ok()
        .flatten()
        .map(|session| crate::zmx::session_line_clear_input(&session))
        .unwrap_or_else(|| "\u{15}".to_string());
    let mut params = Map::new();
    params.insert("projectId".to_string(), Value::String(project_id));
    params.insert("sessionId".to_string(), Value::String(session_id));
    let context = ZmxServerContext {
        auth_token_file: state.paths.auth_token_file.to_string_lossy().to_string(),
        base_url: state.base_url.clone(),
    };
    let output = dispatch_zmx_lifecycle_endpoint(
        &repository,
        "/api/attachSessionMetadata",
        &params,
        &context,
        &agent_settings,
    )
    .map_err(|error| match error {
        ZmxEndpointError::Domain(error) if error.code == "notFound" => ("notFound", error.message),
        ZmxEndpointError::Domain(error) => ("providerNotRunning", error.message),
        ZmxEndpointError::DependencyUnavailable(message) => ("providerNotRunning", message),
    })?;
    let attach = output.result.get("attach").ok_or_else(|| {
        (
            "providerNotRunning",
            "Attach metadata is missing.".to_string(),
        )
    })?;
    if attach
        .get("providerState")
        .and_then(|value| value.get("lifecycleState"))
        .and_then(Value::as_str)
        != Some("exists")
    {
        return Err((
            "providerNotRunning",
            "The requested session provider is not running. Wake it before attaching.".to_string(),
        ));
    }
    Ok(AttachMetadata {
        attach_command: required_attach_text(attach, "attachCommand")?,
        cwd: required_attach_text(attach, "cwd")?,
        zmx_name: required_attach_text(attach, "zmxName")?,
        line_clear,
    })
}

fn required_attach_text(
    attach: &Value,
    key: &'static str,
) -> Result<String, (&'static str, String)> {
    attach
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            (
                "providerNotRunning",
                format!("Terminal attach metadata is missing {key}."),
            )
        })
}

fn spawn_terminal(
    metadata: AttachMetadata,
    cols: u16,
    rows: u16,
) -> Result<SpawnedTerminal, String> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("Unable to open terminal PTY: {error}"))?;
    #[cfg(not(windows))]
    let shell = env::var("SHELL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        // macOS keeps /bin/zsh; Linux gets an installed shell instead of assuming zsh exists.
        .unwrap_or_else(|| crate::platform::shell::command_shell().executable);
    #[cfg(not(windows))]
    let mut command = {
        let mut command = CommandBuilder::new(shell);
        command.args(["-lc", metadata.attach_command.as_str()]);
        command
    };
    #[cfg(windows)]
    let mut command = {
        let shell = crate::platform::shell::command_shell();
        let mut command = CommandBuilder::new(&shell.executable);
        command.args(shell.interactive_script_args(&metadata.attach_command));
        command
    };
    command.cwd(metadata.cwd);
    command.env("TERM", "xterm-256color");
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("Unable to open terminal PTY reader: {error}"))?;
    // CDXC:Terminal 2026-12-12 WHY: portable-pty 0.9's UnixMasterWriter sends
    // newline and EOF on drop. Disconnecting a viewer could submit the user's
    // unfinished command and exit the persistent shell before zmx detached.
    // A plain duplicate closes silently on every return path.
    #[cfg(unix)]
    let writer: Box<dyn Write + Send> = {
        use std::{fs::File, os::fd::BorrowedFd};

        let fd = pair
            .master
            .as_raw_fd()
            .ok_or("Missing terminal PTY descriptor")?;
        // SAFETY: the native master owns this descriptor and stays alive
        // throughout the borrow. Only the owned duplicate goes to the writer.
        let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
        let owned = borrowed
            .try_clone_to_owned()
            .map_err(|error| format!("Unable to open terminal PTY writer: {error}"))?;
        Box::new(File::from(owned))
    };
    #[cfg(not(unix))]
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| format!("Unable to open terminal PTY writer: {error}"))?;
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("Unable to spawn terminal attach process: {error}"))?;
    drop(pair.slave);
    let killer = child.clone_killer();
    Ok(SpawnedTerminal {
        child,
        killer,
        master: pair.master,
        reader,
        writer,
    })
}

async fn run_terminal_socket(
    socket: WebSocket,
    spawned: SpawnedTerminal,
    zmx_name: String,
    line_clear: String,
    cols: u16,
    rows: u16,
    device_socket: Option<DeviceSocket>,
    note_use: impl Fn(),
) {
    let SpawnedTerminal {
        child,
        mut killer,
        master,
        reader,
        writer,
    } = spawned;
    let (mut socket_sender, mut socket_receiver) = socket.split();
    let ready = tokio::select! {
        biased;
        _ = DeviceSocket::revoked(device_socket.as_ref()) => false,
        sent = send_json(
            &mut socket_sender,
            json!({"type": "ready", "zmxName": zmx_name, "cols": cols, "rows": rows, "lineClear": true}),
        ) => sent.is_ok(),
    };
    if !ready {
        drop(socket_sender);
        drop(socket_receiver);
        cleanup_terminal(killer, child, None, None).await;
        return;
    }
    let (output_tx, mut output_rx) = mpsc::channel::<Vec<u8>>(64);
    let Ok(reader_task) = spawn_terminal_thread("gx-pty-read", move || read_pty(reader, output_tx))
    else {
        drop(socket_sender);
        drop(socket_receiver);
        cleanup_terminal(killer, child, None, None).await;
        return;
    };
    let (input_tx, input_rx) = mpsc::channel::<Vec<u8>>(64);
    let Ok(writer_task) =
        spawn_terminal_thread("gx-pty-write", move || write_pty(writer, input_rx))
    else {
        drop(input_tx);
        drop(socket_sender);
        drop(socket_receiver);
        cleanup_terminal(killer, child, Some(reader_task), None).await;
        return;
    };
    let (exit_tx, mut exit_rx) = mpsc::channel(1);
    let Ok(child_task) = spawn_terminal_thread("gx-pty-wait", move || {
        let mut child = child;
        let status = child.wait();
        let _ = exit_tx.blocking_send(status);
        child
    }) else {
        drop(input_tx);
        drop(socket_sender);
        drop(socket_receiver);
        let _ = tokio::task::spawn_blocking(move || killer.kill()).await;
        cleanup_terminal_after_reap(None, reader_task, writer_task).await;
        return;
    };
    let mut child_exited = false;
    let child_exited_flag = &mut child_exited;
    let exchange = async move {
        let mut visibility_state = None;
        loop {
            tokio::select! {
                message = socket_receiver.next() => {
                    match message {
                        Some(Ok(Message::Binary(bytes))) => {
                            note_use();
                            if input_tx.send(bytes.to_vec()).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Text(text))) => {
                            if let Some(bytes) = handle_control_message(&master, text.as_str(), &mut visibility_state, &line_clear) {
                                if input_tx.send(bytes).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Some(Ok(Message::Ping(bytes))) => {
                            if socket_sender.send(Message::Pong(bytes)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    }
                }
                output = output_rx.recv() => {
                    match output {
                        Some(bytes) => {
                            if socket_sender.send(Message::Binary(bytes.into())).await.is_err() {
                                break;
                            }
                        }
                        None => break,
                    }
                }
                status = exit_rx.recv() => {
                    *child_exited_flag = true;
                    let code = status
                        .and_then(Result::ok)
                        .as_ref()
                        .and_then(exit_code);
                    let _ = send_json(&mut socket_sender, json!({"type": "exit", "code": code})).await;
                    let _ = socket_sender.send(Message::Close(None)).await;
                    break;
                }
            }
        }
    };
    tokio::select! {
        biased;
        _ = DeviceSocket::revoked(device_socket.as_ref()) => {},
        _ = exchange => {},
    }
    if !child_exited {
        let _ = tokio::task::spawn_blocking(move || killer.kill()).await;
    }
    let child = child_task.await.ok();
    cleanup_terminal_after_reap(child, reader_task, writer_task).await;
}

fn read_pty(mut reader: Box<dyn Read + Send>, output_tx: mpsc::Sender<Vec<u8>>) {
    let mut buffer = vec![0; 16 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if output_tx.blocking_send(buffer[..read].to_vec()).is_err() {
                    break;
                }
            }
        }
    }
}

fn write_pty(mut writer: Box<dyn Write + Send>, mut input_rx: mpsc::Receiver<Vec<u8>>) {
    while let Some(bytes) = input_rx.blocking_recv() {
        if writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .is_err()
        {
            break;
        }
    }
}

/*
CDXC:Zmx 2026-09-03:
Web clients keep a session's xterm mounted (socket open) while it is parked
behind another tab or under the chat view, so a plain detach never happens
and the hidden client would keep clamping the shared zmx grid to its own
size. `{"type":"visibility","state":"visible"|"chat"|"parked","cols":..,"rows":..}` resizes this
pty exactly like `resize` and then feeds the zmx attach client the in-band
`ZMX_HIDDEN` / `ZMX_CHAT` / `ZMX_VISIBLE` sequence at that same grid, which zmx consumes
(never forwarding it to the shell) to hand the grid to whichever client is
actually displaying, or rest wide only with a chat claim.
Older cached bundles may omit state and supply hidden instead (true means parked). The sequence goes through the
pty writer channel so it is ordered with the client's own input bytes.
Once a client claims visibility, subsequent resize messages also carry its last
state as an OSC. zmx ignores that client's SIGWINCH sizes, since the local
200-column pin can race ahead of the parked claim. This also keeps resizing
working for cached bundles that send plain resize controls.
Returns the bytes to write, if any; the socket loop owns the channel.

CDXC:Terminal 2026-12-03 WHY: `{"type":"clearLine"}` types the session shell's own line clear (`session_line_clear_input`), which the browser build sends for a Mac keyboard's Cmd+Backspace once `ready` says `lineClear`. Its Ctrl+U was a literal `^U` in a native Windows computer's PowerShell, and only gxserver knows which shell runs in the session; an older gxserver never says `lineClear`, so the page keeps sending Ctrl+U to it.
*/
fn handle_control_message(
    master: &Box<dyn MasterPty + Send>,
    text: &str,
    visibility_state: &mut Option<&'static str>,
    line_clear: &str,
) -> Option<Vec<u8>> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let state = match value.get("type").and_then(Value::as_str)? {
        "clearLine" => return Some(line_clear.as_bytes().to_vec()),
        "resize" => *visibility_state,
        "visibility" => Some(match value.get("state") {
            Some(state) => match state.as_str()? {
                "visible" => "ZMX_VISIBLE",
                "chat" => "ZMX_CHAT",
                "parked" => "ZMX_HIDDEN",
                _ => return None,
            },
            None => {
                if value.get("hidden").and_then(Value::as_bool)? {
                    "ZMX_HIDDEN"
                } else {
                    "ZMX_VISIBLE"
                }
            }
        }),
        _ => return None,
    };
    let cols = json_dimension(&value, "cols")?;
    let rows = json_dimension(&value, "rows")?;
    *visibility_state = state;
    let _ = master.resize(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    });
    state.map(|state| zmx_visibility_sequence(state, rows, cols))
}

fn zmx_visibility_sequence(key: &str, rows: u16, cols: u16) -> Vec<u8> {
    format!("\x1b]1337;{key}={rows},{cols}\x07").into_bytes()
}

fn json_dimension(value: &Value, key: &str) -> Option<u16> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok())
        .filter(|value| *value > 0)
}

fn exit_code(status: &ExitStatus) -> Option<u32> {
    status.signal().is_none().then(|| status.exit_code())
}

/// Runs one long-lived PTY blocking loop (`read_pty`, `write_pty`, `child.wait`) on a dedicated OS
/// thread rather than Tokio's `spawn_blocking` pool so open terminal sockets can never exhaust the
/// server's blocking pool or starve typed input and domain RPC work.
fn spawn_terminal_thread<T: Send + 'static>(
    name: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<oneshot::Receiver<T>> {
    let (done_tx, done_rx) = oneshot::channel();
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            let value = work();
            let _ = done_tx.send(value);
        })?;
    Ok(done_rx)
}

#[crate::one_copy]
async fn cleanup_terminal(
    mut killer: Box<dyn ChildKiller + Send + Sync>,
    mut child: Box<dyn Child + Send + Sync>,
    reader_task: Option<oneshot::Receiver<()>>,
    writer_task: Option<oneshot::Receiver<()>>,
) {
    let _ = tokio::task::spawn_blocking(move || {
        let _ = killer.kill();
        let _ = child.wait();
    })
    .await;
    if let Some(task) = reader_task {
        let _ = task.await;
    }
    if let Some(task) = writer_task {
        let _ = task.await;
    }
}

async fn cleanup_terminal_after_reap(
    _child: Option<Box<dyn Child + Send + Sync>>,
    reader_task: oneshot::Receiver<()>,
    writer_task: oneshot::Receiver<()>,
) {
    let _ = reader_task.await;
    let _ = writer_task.await;
}

async fn send_error_and_close(socket: &mut WebSocket, code: &'static str, message: &str) {
    let _ = socket
        .send(Message::Text(
            json!({"type": "error", "code": code, "message": message})
                .to_string()
                .into(),
        ))
        .await;
    let _ = socket.send(Message::Close(None)).await;
}

async fn send_json(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    value: Value,
) -> Result<(), axum::Error> {
    sender.send(Message::Text(value.to_string().into())).await
}

fn terminal_query(uri: &Uri) -> HashMap<String, String> {
    uri.query()
        .map(|query| {
            url::form_urlencoded::parse(query.as_bytes())
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect()
        })
        .unwrap_or_default()
}

fn query_dimension(query: &HashMap<String, String>, key: &str, default: u16) -> u16 {
    query
        .get(key)
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}
