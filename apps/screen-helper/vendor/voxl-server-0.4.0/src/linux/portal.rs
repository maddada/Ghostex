//! Wayland xdg-desktop-portal backend (GNOME, KDE Plasma, COSMIC):
//! - Session: `org.freedesktop.portal.RemoteDesktop` (v2) + `org.freedesktop.portal.ScreenCast`
//! - Restore token: `persist_mode = 2` saved atomically to `--portal-token-file` (0600) so the
//!   OS consent prompt only shows once per computer.
//! - Video: PipeWire stream via dynamically loaded `libpipewire-0.3.so.0` (`pipewire_ffi.rs`).
//! - Input: D-Bus `NotifyPointerMotionAbsolute` / `NotifyPointerButton` / `NotifyPointerAxis` /
//!   `NotifyKeyboardKeysym`. Never `ConnectToEIS`: the portal refuses `Notify*` after it.

use super::pipewire_ffi::*;
use super::{compute_stream_size, DisplayInfo, SHARED_DISPLAY_GEOM};
use crate::convert::{convert_band, scale_bgrx_rows, I420};
use crate::hub::wake_pipe;
use crate::linux::desktop::ClipboardHandle;
use crate::linux::input::InputEvent;
use nix::unistd::{read, write};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CString};
use std::os::fd::{AsFd, BorrowedFd, IntoRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedFd as ZOwnedFd, OwnedObjectPath, OwnedValue, Value};

pub static DAMAGE_EVENTS: AtomicU64 = AtomicU64::new(0);

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const RD_IFACE: &str = "org.freedesktop.portal.RemoteDesktop";
const SC_IFACE: &str = "org.freedesktop.portal.ScreenCast";
const REQ_IFACE: &str = "org.freedesktop.portal.Request";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";

/// Active portal session shared between capture and input threads.
pub struct PortalSession {
    /// The connection that opened the session. The portal closes the session when it goes away and
    /// takes input for the session from no other connection.
    conn: Connection,
    pub session_handle: OwnedObjectPath,
    pub streams: Vec<PortalStream>,
    /// Opened with the session for the first capture; see [`PortalSession::pipewire`].
    first_pipewire: Mutex<Option<OwnedFd>>,
    /// Ghostex: the desktop shares its clipboard with the session (GNOME).
    clipboard: bool,
}

#[derive(Clone, Debug)]
pub struct PortalStream {
    pub node_id: u32,
    pub width: u32,
    pub height: u32,
}

impl PortalSession {
    /// A PipeWire connection for one capture: a used one cannot carry a second. The first capture
    /// starts on the server's runtime, where a zbus call panics, so its connection is ready made;
    /// later ones (another display, a new size) start on the plain `capture` thread.
    fn pipewire(&self) -> Result<OwnedFd, String> {
        if let Some(fd) = self.first_pipewire.lock().take() {
            return Ok(fd);
        }
        open_pipewire(&self.conn, &self.session_handle)
    }
}

fn open_pipewire(conn: &Connection, session_handle: &OwnedObjectPath) -> Result<OwnedFd, String> {
    let sc_proxy = Proxy::new(conn, PORTAL_BUS, PORTAL_PATH, SC_IFACE)
        .map_err(|e| format!("ScreenCast proxy: {e}"))?;
    let empty: HashMap<&str, Value<'_>> = HashMap::new();
    let fd: ZOwnedFd = sc_proxy
        .call("OpenPipeWireRemote", &(session_handle, empty))
        .map_err(|e| format!("ScreenCast.OpenPipeWireRemote: {e}"))?;
    Ok(fd.into())
}

/// Ends the helper when the desktop ends the session (its own Stop sharing button): the viewer
/// would otherwise keep looking at the last frame.
fn watch_closed(conn: Connection, session_handle: OwnedObjectPath) -> Result<(), String> {
    let session = Proxy::new_owned(conn, PORTAL_BUS, session_handle, SESSION_IFACE)
        .map_err(|e| format!("portal session proxy: {e}"))?;
    let mut closed = session
        .receive_signal("Closed")
        .map_err(|e| format!("portal Closed signal: {e}"))?;
    std::thread::Builder::new()
        .name("portal-closed".into())
        .spawn(move || {
            if closed.next().is_some() {
                log::error!("the desktop stopped sharing the screen");
                crate::leave(1);
            }
        })
        .map_err(|e| format!("spawn portal-closed: {e}"))?;
    Ok(())
}

/// Ghostex: the clipboard of the open session, where the desktop shares one.
pub fn spawn_clipboard(
    hub: Arc<crate::hub::Hub>,
    mode: crate::linux::desktop::ClipboardMode,
) -> Option<ClipboardHandle> {
    let session = active_session().ok().filter(|s| s.clipboard)?;
    // zbus's blocking calls run a Tokio runtime of their own, which panics inside `serve`'s.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                super::portal_clipboard::spawn(&session.conn, &session.session_handle, hub, mode)
            })
            .join()
    })
    .unwrap_or_else(|_| Err("its thread ended".into()))
    .map_err(|e| log::warn!("portal clipboard: {e}"))
    .ok()
}

static ACTIVE_SESSION: Mutex<Option<Arc<PortalSession>>> = Mutex::new(None);

fn load_restore_token(path: Option<&Path>) -> Option<String> {
    let p = path?;
    let text = std::fs::read_to_string(p).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn save_restore_token(path: Option<&Path>, token: &str) {
    let Some(p) = path else {
        return;
    };
    if token.trim().is_empty() {
        return;
    }
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, token.trim()).is_ok() {
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        let _ = std::fs::rename(&tmp, p);
    }
}

fn clear_restore_token(path: Option<&Path>) {
    if let Some(p) = path {
        let _ = std::fs::remove_file(p);
    }
}

fn portal_request_call(
    conn: &Connection,
    iface: &str,
    method: &str,
    args: impl serde::Serialize + zbus::zvariant::DynamicType,
    token: &str,
) -> Result<(u32, HashMap<String, OwnedValue>), String> {
    let unique = conn
        .unique_name()
        .ok_or("D-Bus connection has no unique name")?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let req_path = format!("/org/freedesktop/portal/desktop/request/{unique}/{token}");
    let req_proxy = Proxy::new(conn, PORTAL_BUS, req_path.as_str(), REQ_IFACE)
        .map_err(|e| format!("portal request proxy: {e}"))?;
    let mut responses = req_proxy
        .receive_signal("Response")
        .map_err(|e| format!("portal Response signal: {e}"))?;

    let portal = Proxy::new(conn, PORTAL_BUS, PORTAL_PATH, iface)
        .map_err(|e| format!("portal proxy {iface}: {e}"))?;
    let _handle: OwnedObjectPath = portal
        .call(method, &args)
        .map_err(|e| format!("portal {iface}.{method}: {e}"))?;

    let msg = responses
        .next()
        .ok_or_else(|| format!("portal {iface}.{method}: no response"))?;
    let (code, results): (u32, HashMap<String, OwnedValue>) = msg
        .body()
        .deserialize()
        .map_err(|e| format!("portal {iface}.{method} response decode: {e}"))?;
    Ok((code, results))
}

fn next_token(prefix: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ghostex_{prefix}_{}_{n}", std::process::id())
}

/// Opens the portal session capture and input share. Call it once, before either starts.
///
/// CDXC:RemoteScreen 2026-12-22 WHY: zbus's blocking calls run a Tokio runtime of their own, and
/// starting one on a thread of the server's runtime panics, which aborted the helper on every GNOME
/// and KDE start (#2068). They all stay on plain threads: this one, which the server awaits because
/// the desktop's dialog can wait on a person, and `portal-input`.
pub async fn connect(token_file: Option<PathBuf>) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("portal-session".into())
        .spawn(move || {
            let _ = tx.send(open_session(token_file.as_deref()));
        })
        .map_err(|e| format!("spawn portal-session: {e}"))?;
    let session = rx
        .await
        .map_err(|_| "the portal session thread ended early".to_string())??;
    *ACTIVE_SESSION.lock() = Some(Arc::new(session));
    Ok(())
}

fn active_session() -> Result<Arc<PortalSession>, String> {
    ACTIVE_SESSION
        .lock()
        .clone()
        .ok_or_else(|| "no portal session is open".to_string())
}

/// Opens a RemoteDesktop + ScreenCast portal session, reusing and updating `restore_token` in
/// `token_file` (`persist_mode = 2`). Blocks until the desktop's dialog is answered.
fn open_session(token_file: Option<&Path>) -> Result<PortalSession, String> {
    let conn = Connection::session().map_err(|e| format!("D-Bus session connect: {e}"))?;
    let saved_token = load_restore_token(token_file);

    // 1. CreateSession
    let req_tok = next_token("create");
    let sess_tok = next_token("session");
    let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
    opts.insert("handle_token", Value::from(req_tok.as_str()));
    opts.insert("session_handle_token", Value::from(sess_tok.as_str()));
    let (code, res) = portal_request_call(&conn, RD_IFACE, "CreateSession", (opts,), &req_tok)?;
    if code != 0 {
        return Err(format!(
            "RemoteDesktop.CreateSession cancelled or failed (code {code})"
        ));
    }
    let session_str: String = res
        .get("session_handle")
        .and_then(|v| String::try_from(v.clone()).ok())
        .ok_or("RemoteDesktop.CreateSession returned no session_handle")?;
    let session_handle = OwnedObjectPath::try_from(session_str)
        .map_err(|e| format!("invalid portal session handle: {e}"))?;

    // 2. SelectDevices (keyboard = 1 | pointer = 2, persist_mode = 2)
    let req_tok = next_token("devices");
    let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
    opts.insert("handle_token", Value::from(req_tok.as_str()));
    opts.insert("types", Value::from(3u32));
    opts.insert("persist_mode", Value::from(2u32));
    if let Some(rt) = &saved_token {
        opts.insert("restore_token", Value::from(rt.as_str()));
    }
    let (code, _) = portal_request_call(
        &conn,
        RD_IFACE,
        "SelectDevices",
        (&session_handle, opts),
        &req_tok,
    )?;
    if code != 0 {
        return Err(format!("RemoteDesktop.SelectDevices failed (code {code})"));
    }

    // 3. ScreenCast.SelectSources on the same session (monitor = 1, multiple = true, cursor = 2).
    // The restore token went to SelectDevices: the portal refuses one here for a remote desktop.
    let req_tok = next_token("sources");
    let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
    opts.insert("handle_token", Value::from(req_tok.as_str()));
    opts.insert("types", Value::from(1u32));
    opts.insert("multiple", Value::from(true));
    opts.insert("cursor_mode", Value::from(2u32));
    let (code, _) = portal_request_call(
        &conn,
        SC_IFACE,
        "SelectSources",
        (&session_handle, opts),
        &req_tok,
    )?;
    if code != 0 {
        return Err(format!("ScreenCast.SelectSources failed (code {code})"));
    }

    // Ghostex: the clipboard, which has to be asked for before the session starts. Not where the
    // desktop offers it directly (clipboard.rs): KDE's portal clipboard can crash its clipboard
    // manager (KDE bug 515465).
    let clipboard_asked =
        !super::clipboard::offered() && super::portal_clipboard::request(&conn, &session_handle);

    // 4. RemoteDesktop.Start (shows native OS consent sheet once; silent when restore_token valid)
    let req_tok = next_token("start");
    let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
    opts.insert("handle_token", Value::from(req_tok.as_str()));
    // gxserver reads this line and the one after the answer (server/src/remote_screen/diagnose.rs).
    log::info!("asking the desktop to share the screen");
    let (code, res) = portal_request_call(
        &conn,
        RD_IFACE,
        "Start",
        (&session_handle, "", opts),
        &req_tok,
    )?;
    if code != 0 {
        if saved_token.is_some() {
            clear_restore_token(token_file);
        }
        return Err(format!(
            "Desktop sharing permission was denied or cancelled (portal code {code})"
        ));
    }
    log::info!("the desktop allowed screen sharing");

    let clipboard = clipboard_asked
        && res
            .get("clipboard_enabled")
            .and_then(|v| bool::try_from(v.clone()).ok())
            == Some(true);

    // Parse streams: Vec<(u32, HashMap<String, OwnedValue>)>
    let mut streams = Vec::new();
    if let Some(val) = res.get("streams") {
        if let Ok(raw_streams) = Vec::<(u32, HashMap<String, OwnedValue>)>::try_from(val.clone()) {
            for (node_id, props) in raw_streams {
                let (w, h) = props
                    .get("size")
                    .and_then(|v| <(i32, i32)>::try_from(v.clone()).ok())
                    .map(|(w, h)| (w.max(0) as u32, h.max(0) as u32))
                    .unwrap_or((1920, 1080));
                streams.push(PortalStream {
                    node_id,
                    width: w,
                    height: h,
                });
            }
        }
    }
    if streams.is_empty() {
        return Err("ScreenCast portal returned no monitor streams".into());
    }

    // Saved only now: an answer that shares no monitor would otherwise be repeated on every start.
    if let Some(new_token) = res
        .get("restore_token")
        .and_then(|v| String::try_from(v.clone()).ok())
    {
        save_restore_token(token_file, &new_token);
    }

    // 5. OpenPipeWireRemote
    let first_pipewire = open_pipewire(&conn, &session_handle)?;
    watch_closed(conn.clone(), session_handle.clone())?;

    Ok(PortalSession {
        conn,
        session_handle,
        streams,
        first_pipewire: Mutex::new(Some(first_pipewire)),
        clipboard,
    })
}

pub fn list_displays() -> Vec<DisplayInfo> {
    let Some(sess) = ACTIVE_SESSION.lock().clone() else {
        return Vec::new();
    };
    sess.streams
        .iter()
        .enumerate()
        .map(|(i, s)| DisplayInfo {
            id: s.node_id,
            name: format!("Monitor {}", i + 1),
            width: s.width,
            height: s.height,
        })
        .collect()
}

// ============================================================================
// PipeWire Capture
// ============================================================================

struct PwShared {
    buf: Vec<u8>,
    phys_w: u32,
    phys_h: u32,
    format: u32,
    dirty: bool,
    rebuild: bool,
}

struct PwCallbackCtx {
    pw: Arc<PipeWireLib>,
    stream: *mut pw_stream,
    main_loop: *mut pw_main_loop,
    shared: Arc<Mutex<PwShared>>,
    wake_w: OwnedFd,
    init_tx: Mutex<Option<mpsc::SyncSender<Result<(u32, u32), String>>>>,
    stop: Arc<AtomicBool>,
}

unsafe extern "C" fn on_param_changed(data: *mut c_void, id: u32, param: *const spa_pod) {
    if id != SPA_PARAM_FORMAT || param.is_null() {
        return;
    }
    let ctx = &*(data as *const PwCallbackCtx);
    if let Some((fmt, w, h)) = parse_video_format_pod(param) {
        let mut sh = ctx.shared.lock();
        if sh.phys_w != 0 && (sh.phys_w != w || sh.phys_h != h) {
            sh.rebuild = true;
            let _ = write(&ctx.wake_w, &[1u8]);
        }
        sh.format = fmt;
        sh.phys_w = w;
        sh.phys_h = h;
        sh.buf.resize((w as usize) * (h as usize) * 4, 0);
    }
}

unsafe extern "C" fn on_state_changed(
    data: *mut c_void,
    _old: c_int,
    state: c_int,
    error: *const c_char,
) {
    let ctx = &*(data as *const PwCallbackCtx);
    // PW_STREAM_STATE_ERROR = -1
    if state < 0 {
        let msg = format!("PipeWire stream error: {}", c_str_opt(error));
        log::error!("{msg}");
        if let Some(tx) = ctx.init_tx.lock().take() {
            let _ = tx.send(Err(msg));
        }
        (ctx.pw.pw_main_loop_quit)(ctx.main_loop);
    }
}

unsafe extern "C" fn on_process(data: *mut c_void) {
    let ctx = &*(data as *const PwCallbackCtx);
    if ctx.stop.load(Ordering::Relaxed) {
        (ctx.pw.pw_main_loop_quit)(ctx.main_loop);
        return;
    }
    let b = (ctx.pw.pw_stream_dequeue_buffer)(ctx.stream);
    if b.is_null() {
        return;
    }
    let spa_buf = (*b).buffer;
    if !spa_buf.is_null() && (*spa_buf).n_datas > 0 && !(*spa_buf).datas.is_null() {
        let d = &*(*spa_buf).datas;
        let chunk = if d.chunk.is_null() {
            None
        } else {
            Some(&*d.chunk)
        };
        let mut mapped_ptr: *mut u8 = ptr::null_mut();
        let mut mapped_len: usize = 0;
        let src_ptr: *const u8 = if !d.data.is_null() {
            let off = chunk.map(|c| c.offset as usize).unwrap_or(0);
            (d.data as *const u8).add(off)
        } else if matches!(d.type_, SPA_DATA_MEMFD | SPA_DATA_DMABUF) && d.fd >= 0 && d.maxsize > 0
        {
            let m = libc::mmap(
                ptr::null_mut(),
                d.maxsize as usize,
                libc::PROT_READ,
                libc::MAP_SHARED,
                d.fd as c_int,
                d.mapoffset as libc::off_t,
            );
            if m != libc::MAP_FAILED {
                mapped_ptr = m as *mut u8;
                mapped_len = d.maxsize as usize;
                let off = chunk.map(|c| c.offset as usize).unwrap_or(0);
                mapped_ptr.add(off)
            } else {
                ptr::null()
            }
        } else {
            ptr::null()
        };

        if !src_ptr.is_null() {
            let mut sh = ctx.shared.lock();
            let (w, h, fmt) = (sh.phys_w as usize, sh.phys_h as usize, sh.format);
            if w > 0 && h > 0 && sh.buf.len() == w * h * 4 {
                let dstride = w * 4;
                let sstride = chunk
                    .map(|c| c.stride.max(0) as usize)
                    .filter(|&s| s >= dstride)
                    .unwrap_or(dstride);
                let swap_rb = matches!(fmt, SPA_VIDEO_FORMAT_RGBX | SPA_VIDEO_FORMAT_RGBA);
                for y in 0..h {
                    let srow = std::slice::from_raw_parts(src_ptr.add(y * sstride), dstride);
                    let drow = &mut sh.buf[y * dstride..(y + 1) * dstride];
                    if !swap_rb {
                        drow.copy_from_slice(srow);
                    } else {
                        for (sp, dp) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                            dp[0] = sp[2];
                            dp[1] = sp[1];
                            dp[2] = sp[0];
                            dp[3] = 255;
                        }
                    }
                }
                sh.dirty = true;
                if let Some(tx) = ctx.init_tx.lock().take() {
                    let _ = tx.send(Ok((w as u32, h as u32)));
                }
                let _ = write(&ctx.wake_w, &[1u8]);
            }
        }
        if !mapped_ptr.is_null() {
            libc::munmap(mapped_ptr as *mut c_void, mapped_len);
        }
    }
    (ctx.pw.pw_stream_queue_buffer)(ctx.stream, b);
}

pub struct PortalCapturer {
    pub width: u32,
    pub height: u32,
    phys_w: u32,
    phys_h: u32,
    shared: Arc<Mutex<PwShared>>,
    wake_r: OwnedFd,
    frame: Vec<u8>,
    scaled: Option<Vec<u8>>,
    pub damaged: bool,
    pub damaged_at: Option<Instant>,
    acc: Option<(u32, u32)>,
    mb_dirty: Vec<u8>,
    pub mb_cols: usize,
    pub changes: Vec<(u32, u32, u32, u32)>,
    stop: Arc<AtomicBool>,
    running_loop: Arc<Mutex<Option<RunningLoop>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// The capture thread's PipeWire loop while it runs, so `Drop` can end it from another thread
/// (`pw_main_loop_quit` may be called from any). A still screen brings no frame to end it on.
struct RunningLoop {
    pw: Arc<PipeWireLib>,
    main_loop: *mut pw_main_loop,
}

// SAFETY: the pointer is only used under the mutex, which the capture thread empties before it
// destroys the loop.
unsafe impl Send for RunningLoop {}

impl PortalCapturer {
    pub fn new(selected_node: Option<u32>, max_pixels: Option<u64>) -> Result<Self, String> {
        let session = active_session()?;
        let stream_info = selected_node
            .and_then(|id| session.streams.iter().find(|s| s.node_id == id))
            .unwrap_or(&session.streams[0])
            .clone();
        let pw = Arc::new(PipeWireLib::load()?);
        let pw_fd = session.pipewire()?;
        let (wake_r, wake_w) = wake_pipe().map_err(|e| format!("wake pipe: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(PwShared {
            buf: Vec::new(),
            phys_w: 0,
            phys_h: 0,
            format: SPA_VIDEO_FORMAT_BGRX,
            dirty: false,
            rebuild: false,
        }));
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(u32, u32), String>>(1);

        let shared_t = shared.clone();
        let stop_t = stop.clone();
        let running_loop = Arc::new(Mutex::new(None));
        let running_loop_t = running_loop.clone();
        let node_id = stream_info.node_id;

        let thread = std::thread::Builder::new()
            .name("pw-capture".into())
            .spawn(move || unsafe {
                let mut argc: c_int = 0;
                (pw.pw_init)(&mut argc, std::ptr::null_mut());
                let main_loop = (pw.pw_main_loop_new)(std::ptr::null());
                if main_loop.is_null() {
                    let _ = init_tx.send(Err("pw_main_loop_new returned null".into()));
                    return;
                }
                let loop_ptr = (pw.pw_main_loop_get_loop)(main_loop);
                let context = (pw.pw_context_new)(loop_ptr, std::ptr::null_mut(), 0);
                if context.is_null() {
                    (pw.pw_main_loop_destroy)(main_loop);
                    let _ = init_tx.send(Err("pw_context_new returned null".into()));
                    return;
                }
                let raw_fd = pw_fd.into_raw_fd();
                let core = (pw.pw_context_connect_fd)(context, raw_fd, std::ptr::null_mut(), 0);
                if core.is_null() {
                    libc::close(raw_fd);
                    (pw.pw_context_destroy)(context);
                    (pw.pw_main_loop_destroy)(main_loop);
                    let _ = init_tx.send(Err("pw_context_connect_fd failed".into()));
                    return;
                }
                let props = (pw.pw_properties_new)(
                    c"media.type".as_ptr(),
                    c"Video".as_ptr(),
                    c"media.category".as_ptr(),
                    c"Capture".as_ptr(),
                    c"media.role".as_ptr(),
                    c"Screen".as_ptr(),
                    null_c_ptr(),
                );
                let name = CString::new("ghostex-screen").unwrap();
                let stream = (pw.pw_stream_new)(core, name.as_ptr(), props);
                if stream.is_null() {
                    (pw.pw_core_disconnect)(core);
                    (pw.pw_context_destroy)(context);
                    (pw.pw_main_loop_destroy)(main_loop);
                    let _ = init_tx.send(Err("pw_stream_new failed".into()));
                    return;
                }

                let mut ctx = Box::new(PwCallbackCtx {
                    pw: pw.clone(),
                    stream,
                    main_loop,
                    shared: shared_t,
                    wake_w,
                    init_tx: Mutex::new(Some(init_tx)),
                    stop: stop_t,
                });
                let mut hook = spa_hook::default();
                let events = pw_stream_events {
                    param_changed: Some(on_param_changed),
                    state_changed: Some(on_state_changed),
                    process: Some(on_process),
                    ..Default::default()
                };
                (pw.pw_stream_add_listener)(
                    stream,
                    &mut hook,
                    &events,
                    ctx.as_mut() as *mut PwCallbackCtx as *mut c_void,
                );

                let pod_words = build_raw_video_format_pod();
                let mut params: [*const spa_pod; 1] = [pod_words.as_ptr() as *const spa_pod];
                let res = (pw.pw_stream_connect)(
                    stream,
                    PW_DIRECTION_INPUT,
                    node_id,
                    PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS,
                    params.as_mut_ptr(),
                    1,
                );
                if res < 0 {
                    if let Some(tx) = ctx.init_tx.lock().take() {
                        let _ = tx.send(Err(format!("pw_stream_connect failed ({res})")));
                    }
                } else {
                    *running_loop_t.lock() = Some(RunningLoop {
                        pw: pw.clone(),
                        main_loop,
                    });
                    (pw.pw_main_loop_run)(main_loop);
                    running_loop_t.lock().take();
                }

                (pw.pw_stream_destroy)(stream);
                (pw.pw_core_disconnect)(core);
                (pw.pw_context_destroy)(context);
                (pw.pw_main_loop_destroy)(main_loop);
            })
            .map_err(|e| format!("spawn pw-capture: {e}"))?;

        let (phys_w, phys_h) = init_rx
            .recv_timeout(Duration::from_secs(15))
            .map_err(|_| "PipeWire stream did not deliver a first frame in time".to_string())??;
        let (width, height) = compute_stream_size(phys_w, phys_h, max_pixels);
        *SHARED_DISPLAY_GEOM.lock() = Some(super::ActiveGeometry {
            output_id: node_id,
            phys_w,
            phys_h,
            stream_w: width,
            stream_h: height,
        });

        let frame = vec![0u8; (phys_w as usize) * (phys_h as usize) * 4];
        let scaled = if (width, height) != (phys_w, phys_h) {
            Some(vec![0u8; (width as usize) * (height as usize) * 4])
        } else {
            None
        };
        let mb_cols = (width as usize).div_ceil(16);
        let mb_rows = (height as usize).div_ceil(16);

        let mut cap = Self {
            width,
            height,
            phys_w,
            phys_h,
            shared,
            wake_r,
            frame,
            scaled,
            damaged: true,
            damaged_at: Some(Instant::now()),
            acc: Some((0, height)),
            mb_dirty: vec![1; mb_cols * mb_rows],
            mb_cols,
            changes: vec![(0, 0, width, height)],
            stop,
            running_loop,
            thread: Some(thread),
        };
        cap.pump()?;
        Ok(cap)
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.wake_r.as_fd()
    }

    pub fn pump(&mut self) -> Result<(), String> {
        let mut drain = [0u8; 64];
        while matches!(read(&self.wake_r, &mut drain), Ok(n) if n > 0) {}

        let mut sh = self.shared.lock();
        if !sh.dirty {
            return Ok(());
        }
        sh.dirty = false;
        if sh.buf.len() == self.frame.len() {
            self.frame.copy_from_slice(&sh.buf);
        }
        drop(sh);

        DAMAGE_EVENTS.fetch_add(1, Ordering::Relaxed);
        self.mb_dirty.fill(1);
        self.changes.push((0, 0, self.width, self.height));
        self.acc = Some((0, self.height));
        self.damaged = true;
        self.damaged_at.get_or_insert_with(Instant::now);
        Ok(())
    }

    pub fn take_damage(&mut self) -> Result<Option<crate::linux::capture::Band>, String> {
        self.damaged = false;
        self.damaged_at = None;
        let Some((y0, y1)) = self.acc.take() else {
            return Ok(None);
        };
        Ok(Some(crate::linux::capture::Band {
            y0: y0 & !1,
            y1: ((y1 + 1) & !1).min(self.height),
        }))
    }

    pub fn take_mb_map(&mut self) -> Vec<u8> {
        let n = self.mb_dirty.len();
        std::mem::replace(&mut self.mb_dirty, vec![0; n])
    }

    pub fn full(&self) -> crate::linux::capture::Band {
        crate::linux::capture::Band {
            y0: 0,
            y1: self.height,
        }
    }

    pub fn grab(&mut self, band: crate::linux::capture::Band) -> Result<(), String> {
        if let Some(scaled) = &mut self.scaled {
            scale_bgrx_rows(
                &self.frame,
                self.phys_w as usize * 4,
                self.phys_w as usize,
                self.phys_h as usize,
                scaled,
                self.width as usize,
                self.height as usize,
                band.y0 as usize,
                band.y1 as usize,
            );
        }
        Ok(())
    }

    pub fn convert(&self, dst: &mut I420, y0: usize, y1: usize, threads: usize) {
        convert_band(self.pixels(), self.width as usize * 4, dst, y0, y1, threads);
    }

    pub fn snapshot(&mut self) -> Result<Vec<u8>, String> {
        self.pump()?;
        self.grab(self.full())?;
        Ok(self.pixels().to_vec())
    }

    pub fn bgrx(&self) -> Option<(&[u8], usize)> {
        Some((self.pixels(), self.width as usize * 4))
    }

    pub fn needs_rebuild(&self) -> bool {
        self.shared.lock().rebuild
    }

    pub fn geometry_changed(&self) -> bool {
        self.shared.lock().rebuild
    }

    fn pixels(&self) -> &[u8] {
        self.scaled.as_deref().unwrap_or(&self.frame)
    }
}

impl Drop for PortalCapturer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(running) = &*self.running_loop.lock() {
            // SAFETY: the loop outlives its entry here (see `RunningLoop`).
            unsafe { (running.pw.pw_main_loop_quit)(running.main_loop) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ============================================================================
// Portal Input (D-Bus `RemoteDesktop.Notify*`)
// ============================================================================

pub fn spawn_input(
    clipboard: Option<ClipboardHandle>,
    px_per_notch: f64,
) -> Result<mpsc::Sender<InputEvent>, String> {
    let session = active_session()?;
    let (tx, rx) = mpsc::channel::<InputEvent>();

    std::thread::Builder::new()
        .name("portal-input".into())
        .spawn(move || {
            let rd = match Proxy::new(&session.conn, PORTAL_BUS, PORTAL_PATH, RD_IFACE) {
                Ok(rd) => rd,
                Err(e) => {
                    log::error!("input init failed: RemoteDesktop proxy: {e}");
                    return;
                }
            };
            let sess_handle = &session.session_handle;
            let empty: HashMap<&str, Value<'_>> = HashMap::new();
            let press_button = |code: i32, down: bool| {
                let _: Result<(), _> = rd.call(
                    "NotifyPointerButton",
                    &(sess_handle, &empty, code, u32::from(down)),
                );
            };
            let press_key = |keysym: u32, down: bool| {
                let _: Result<(), _> = rd.call(
                    "NotifyKeyboardKeysym",
                    &(sess_handle, &empty, keysym as i32, u32::from(down)),
                );
            };
            // The portal keeps what was pressed down until it is told otherwise.
            let mut held_keys: HashSet<u32> = HashSet::new();
            let mut held_buttons: HashSet<i32> = HashSet::new();

            while let Ok(ev) = rx.recv() {
                if matches!(
                    ev,
                    InputEvent::ReleaseAll | InputEvent::DisplayBarrier(_) | InputEvent::Shutdown
                ) {
                    for code in held_buttons.drain() {
                        press_button(code, false);
                    }
                    for keysym in held_keys.drain() {
                        press_key(keysym, false);
                    }
                }
                let geom = *SHARED_DISPLAY_GEOM.lock();
                let stream_id = geom
                    .map(|g| g.output_id)
                    .unwrap_or_else(|| session.streams[0].node_id);
                match ev {
                    InputEvent::Move { x, y } => {
                        let (sx, sy) = if let Some(g) = geom {
                            (
                                (x as f64) * (g.phys_w as f64) / (g.stream_w.max(1) as f64),
                                (y as f64) * (g.phys_h as f64) / (g.stream_h.max(1) as f64),
                            )
                        } else {
                            (x as f64, y as f64)
                        };
                        let _: Result<(), _> = rd.call(
                            "NotifyPointerMotionAbsolute",
                            &(sess_handle, &empty, stream_id, sx, sy),
                        );
                    }
                    InputEvent::Button { button, down } => {
                        let code: i32 = match button {
                            1 => 0x110,
                            2 => 0x112,
                            3 => 0x111,
                            8 => 0x113,
                            9 => 0x114,
                            _ => continue,
                        };
                        press_button(code, down);
                        if down {
                            held_buttons.insert(code);
                        } else {
                            held_buttons.remove(&code);
                        }
                    }
                    InputEvent::Scroll { dx, dy } => {
                        if dy != 0 {
                            let _: Result<(), _> = rd.call(
                                "NotifyPointerAxisDiscrete",
                                &(sess_handle, &empty, 0u32, dy),
                            );
                        }
                        if dx != 0 {
                            let _: Result<(), _> = rd.call(
                                "NotifyPointerAxisDiscrete",
                                &(sess_handle, &empty, 1u32, dx),
                            );
                        }
                    }
                    InputEvent::ScrollPx { dx, dy } => {
                        let scale = 15.0 / px_per_notch.max(1.0);
                        let _: Result<(), _> = rd.call(
                            "NotifyPointerAxis",
                            &(sess_handle, &empty, dx * scale, dy * scale),
                        );
                    }
                    InputEvent::Key { keysym, down } => {
                        // macOS Fn / Globe (`XF86XK_Fn` = `_EVDEVK(0x1d0)`) is ignored on Linux.
                        if keysym != 0x1008_11d0 {
                            press_key(keysym, down);
                            if down {
                                held_keys.insert(keysym);
                            } else {
                                held_keys.remove(&keysym);
                            }
                        }
                    }
                    InputEvent::Clipboard(content) => {
                        if let Some(clip) = &clipboard {
                            clip.set_blocking(content);
                        }
                    }
                    InputEvent::ReleaseAll => {}
                    InputEvent::DisplayBarrier(done) => {
                        let _ = done.send(());
                    }
                    InputEvent::Shutdown => break,
                }
            }
        })
        .map_err(|e| format!("spawn portal-input: {e}"))?;

    Ok(tx)
}
