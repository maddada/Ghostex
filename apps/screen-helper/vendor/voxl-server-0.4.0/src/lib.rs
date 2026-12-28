//! voxl: low-latency desktop streaming (H.264 over WebSocket) for the browser, from an
//! X11 display on Linux or the screen of a Mac or a Windows machine.
//!
//! The `voxl` binary calls [`run`] with its command line; other programs (the Tembo CLI's
//! `tembo voxl`) embed the server the same way.

mod access;
mod annexb;
#[cfg(all(target_os = "linux", feature = "pulseaudio"))]
mod audio;
mod audio_out;
mod convert;
#[cfg(target_os = "linux")]
mod corners;
mod direct;
mod encoder;
mod files;
mod help;
mod hub;
mod jitter;
#[cfg(target_os = "linux")]
mod linux;
mod login;
#[cfg(target_os = "macos")]
mod mac;
mod mic;
mod mp4;
mod presence;
mod record;
mod server;
mod tile_diff;
mod tls;
mod video;
mod wait;
#[cfg(windows)]
mod win;
#[cfg(target_os = "linux")]
#[path = "capture.rs"]
mod x11_capture;
#[cfg(target_os = "linux")]
#[path = "desktop.rs"]
mod x11_desktop;
#[cfg(target_os = "linux")]
#[path = "input.rs"]
mod x11_input;
#[cfg(target_os = "linux")]
#[path = "screen.rs"]
mod x11_screen;

// Each OS provides capture, desktop, input and screen with the same interfaces.
#[cfg(target_os = "linux")]
use linux::{capture, desktop, input, screen};
#[cfg(target_os = "macos")]
use mac::{audio, capture, desktop, input, screen};
#[cfg(windows)]
use win::{audio, capture, desktop, input, screen};

use std::collections::HashMap;
use std::time::Instant;

/// Parses `--key=value` / `--key value` / `--flag`; unknown options are accepted so the
/// binary can take the same argument list as the Python selkies service it replaces.
fn parse_args(args: impl IntoIterator<Item = String>) -> HashMap<String, String> {
    let mut m = HashMap::new();
    let args: Vec<String> = args.into_iter().collect();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(k) = a.strip_prefix("--") {
            if let Some((k, v)) = k.split_once('=') {
                m.insert(k.replace('_', "-"), v.to_string());
            } else if i + 1 < args.len() && !args[i + 1].starts_with("--") {
                m.insert(k.replace('_', "-"), args[i + 1].clone());
                i += 1;
            } else {
                m.insert(k.replace('_', "-"), "true".into());
            }
        }
        i += 1;
    }
    m
}

/// Selkies ranges look like "60-60"; take the upper bound.
fn range_max(v: Option<&String>, default: f64) -> f64 {
    v.and_then(|s| s.rsplit('-').next()?.trim().parse().ok())
        .unwrap_or(default)
}

pub(crate) fn truthy(v: Option<&String>, default: bool) -> bool {
    v.map(|s| matches!(s.as_str(), "true" | "1" | "yes" | "on"))
        .unwrap_or(default)
}

/// What sound is captured unless `--audio-device-name` says otherwise: on Linux whatever the
/// default output plays (the two other systems read this name as their default output).
const DEFAULT_AUDIO_DEVICE: &str = if cfg!(target_os = "linux") {
    "@DEFAULT_MONITOR@"
} else {
    "output.monitor"
};

/// The running server's hub, for `allow_audio`.
static HUB: std::sync::OnceLock<std::sync::Arc<hub::Hub>> = std::sync::OnceLock::new();
/// The running server's microphone channel, for `allow_mic` and `set_mic_sink`.
static MIC_TX: std::sync::OnceLock<std::sync::mpsc::Sender<mic::MicMsg>> =
    std::sync::OnceLock::new();

/// Whether viewers may send their microphone to this computer, for a program that embeds the
/// server. It may change while they watch: off ends active microphone streaming immediately and
/// hides the microphone control; on re-probes the virtual microphone sink and offers it if ready.
/// Viewers have no way to change this gate.
pub fn allow_mic(on: bool) {
    let changed = mic::set_allowed(on);
    if let Some(tx) = MIC_TX.get() {
        if changed || on {
            let _ = tx.send(mic::MicMsg::HostGate(on));
        }
    }
}

/// Updates the preferred virtual microphone sink (device name/UID on macOS/Windows, or FIFO path
/// on Linux) while the helper is running.
pub fn set_mic_sink(sink: Option<String>) {
    if let Some(tx) = MIC_TX.get() {
        let _ = tx.send(mic::MicMsg::SetSink(sink));
    }
}

/// Probes macOS CoreAudio for the Ghostex Microphone driver and any third-party loopback
/// fallback, returning JSON (`{"driverLoaded":bool,"fallbackDevice":string|null}`).
#[cfg(target_os = "macos")]
pub fn probe_mac_mic_devices_json() -> String {
    let (driver_loaded, fallback_device) = mac::mic::probe_driver_devices();
    serde_json::json!({
        "driverLoaded": driver_loaded,
        "fallbackDevice": fallback_device,
    })
    .to_string()
}

/// The computer's default input and every input, as JSON for gxserver's default-input switch:
/// `{"default":{"uid","name","builtIn"}|null,"inputs":[{"uid","name","builtIn"}]}`.
#[cfg(target_os = "macos")]
pub fn mac_inputs_json() -> String {
    const BUILT_IN: u32 = u32::from_be_bytes(*b"bltn");
    let inputs = mac::mic::input_devices();
    let entry = |uid: &str, name: &str| {
        let built_in = inputs
            .iter()
            .any(|(u, _, transport)| u == uid && *transport == BUILT_IN);
        serde_json::json!({ "uid": uid, "name": name, "builtIn": built_in })
    };
    serde_json::json!({
        "default": mac::mic::default_input().map(|(_, uid, name)| entry(&uid, &name)),
        "inputs": inputs.iter().map(|(uid, name, _)| entry(uid, name)).collect::<Vec<_>>(),
    })
    .to_string()
}

/// Which apps record from Ghostex Microphone and which from another input, as JSON (the
/// `micListeners` a viewer gets, for diagnosis).
#[cfg(target_os = "macos")]
pub fn mac_listeners_json() -> String {
    let l = mac::mic::listeners();
    serde_json::json!({
        "apps": l.apps,
        "any": l.any,
        "defaultInput": l.default_input,
        "defaultIsVirtualMic": l.default_is_virtual_mic,
        "elsewhere": l.elsewhere.iter().map(|(app, device)| serde_json::json!({ "app": app, "device": device })).collect::<Vec<_>>(),
    })
    .to_string()
}

/// Makes the input with `uid` the computer's default, as JSON: `{"ok":true}` or
/// `{"ok":false,"error":"…"}`.
#[cfg(target_os = "macos")]
pub fn set_mac_default_input_json(uid: &str) -> String {
    match mac::mic::set_default_input(uid) {
        Ok(()) => serde_json::json!({ "ok": true }),
        Err(error) => serde_json::json!({ "ok": false, "error": error }),
    }
    .to_string()
}

/// Whether viewers may hear this computer, for a program that embeds the server. It may change
/// while they watch: off ends the capture and every viewer's sound at once, and the viewers'
/// page hides or shows its sound control. Viewers have no way to change it.
pub fn allow_audio(on: bool) {
    let Some(hub) = HUB.get() else {
        audio_out::set_allowed(on);
        return;
    };
    // Changed and told under the client lock, see `Hub::send_hello`.
    let clients = hub.clients.lock();
    if !audio_out::set_allowed(on) || hub.hello_extra.lock().get("audio") != Some(&true.into()) {
        return; // No change, or no sound to offer on this computer.
    }
    for c in clients.iter() {
        if !on {
            c.audio
                .store(audio_out::OFF, std::sync::atomic::Ordering::Relaxed);
        }
        c.send(hub::Out::Text(format!("{{\"t\":\"audio\",\"on\":{on}}}")));
    }
}

pub use presence::on_viewers_present;

/// Ghostex: ends the program at once. On Linux `std::process::exit` first runs the exit handlers of
/// the libraries in it, and NVIDIA's waits forever while the encoder is open: the helper stayed,
/// still sharing the screen, after gxserver had gone.
pub fn leave(code: i32) -> ! {
    #[cfg(target_os = "linux")]
    unsafe {
        nix::libc::_exit(code)
    }
    #[cfg(not(target_os = "linux"))]
    std::process::exit(code)
}

/// Ghostex: lets go of every key and mouse button held for a viewer, then ends the program. A key the
/// helper pressed stays down on the computer when the helper is gone.
pub fn let_go_and_leave() -> ! {
    // Not the lock's whole wait: a source switch may hold it.
    let input = HUB.get().and_then(|hub| {
        hub.input
            .try_lock_for(std::time::Duration::from_millis(200))
            .and_then(|input| input.clone())
    });
    if let Some(input) = input {
        let _ = input.send(input::InputEvent::Shutdown);
        // The input thread releases everything within a few milliseconds.
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    leave(0)
}

/// The most frames a second while big areas of the screen change (scrolling, a moved window), for
/// a program that embeds the server; 0 (or the stream's own `--framerate` or more) means no
/// limit. `roomy` is the same limit while the viewer's connection has room to spare. They may
/// change while viewers watch (`--motion-framerate` and `--roomy-motion-framerate` set them at
/// start).
pub fn set_motion_framerate(fps: u32, roomy: u32) {
    video::MOTION_FPS.store(fps, std::sync::atomic::Ordering::Relaxed);
    video::ROOMY_MOTION_FPS.store(roomy, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(target_os = "macos")]
pub(crate) fn wake_hub() {
    if let Some(hub) = HUB.get() {
        hub.wake();
    }
}

/// Informs every connected client that a captured single window ended (closed or protected), so
/// viewers immediately clear old pixels and fail closed, that it was minimized, or that it is on
/// screen again (`live`). Unless it is, held input is let go of.
#[cfg(target_os = "macos")]
pub(crate) fn notify_source_state(window_id: u32, state: &str) {
    let Some(hub) = HUB.get() else {
        return;
    };
    if state != "live" {
        if let Some(tx) = hub.input.lock().as_ref() {
            let _ = tx.send(input::InputEvent::ReleaseAll);
        }
    }
    let payload = serde_json::json!({
        "t": "sourceState",
        "scope": "window",
        "windowId": window_id,
        "state": state,
    })
    .to_string();
    hub.broadcast(|| hub::Out::Text(payload.clone()));
}

/// Informs viewers why a single-window input event was refused (covered, moved, closed,
/// protected, minimized, needsAccessibility, notFocused, outOfBounds).
#[cfg(target_os = "macos")]
pub(crate) fn notify_input_refused(window_id: u32, refusal: &mac::windows::InputRefusal) {
    let Some(hub) = HUB.get() else {
        return;
    };
    let mut obj = serde_json::json!({
        "t": "inputRefused",
        "scope": "window",
        "windowId": window_id,
        "reason": refusal.reason,
        "detail": refusal.detail,
    });
    if let Some(by) = &refusal.covered_by {
        obj["coveredBy"] = serde_json::json!(by);
    }
    let payload = obj.to_string();
    hub.broadcast(|| hub::Out::Text(payload.clone()));
}

/// Clears a previous `inputRefused` banner once confined single-window input succeeds again.
#[cfg(target_os = "macos")]
pub(crate) fn notify_input_ready(window_id: u32) {
    let Some(hub) = HUB.get() else {
        return;
    };
    let payload = serde_json::json!({
        "t": "inputReady",
        "scope": "window",
        "windowId": window_id,
    })
    .to_string();
    hub.broadcast(|| hub::Out::Text(payload.clone()));
}

/// Runs the server with these command-line flags (without the program name) until it's
/// told to stop. Takes over the calling thread, which on macOS has to be the main thread.
pub fn run(args: impl IntoIterator<Item = String>) {
    let args: Vec<String> = args.into_iter().collect();
    // --help and --version print and return instead of starting the server.
    if help::print_if_asked(&args) {
        return;
    }
    let a = parse_args(args);
    #[cfg(target_os = "macos")]
    if mac::windows::maybe_run_cli_oneshot(&a) {
        return;
    }
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init();
    // A panic on any thread ends the process, as in voxl's own release build (panic = "abort"),
    // rather than leaving the server up without that thread when the embedder unwinds.
    #[cfg(panic = "unwind")]
    {
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            hook(info);
            // Ghostex: a crash on the direct route ends only that.
            if !direct::contained() {
                std::process::abort();
            }
        }));
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    // AppKit and the keyboard layout APIs want the main thread, so on macOS it runs the
    // main dispatch queue and the server runs beside it.
    #[cfg(target_os = "macos")]
    {
        std::thread::spawn(move || rt.block_on(serve(a)));
        dispatch2::dispatch_main();
    }
    #[cfg(not(target_os = "macos"))]
    rt.block_on(serve(a));
}

async fn serve(a: HashMap<String, String>) {
    // macOS: --display picks a screen (index or display ID); DISPLAY there belongs to XQuartz.
    #[cfg(target_os = "linux")]
    let display = std::env::var("DISPLAY")
        .ok()
        .or_else(|| a.get("display").cloned());
    #[cfg(not(target_os = "linux"))]
    let display = a.get("display").cloned();
    #[cfg(target_os = "linux")]
    linux::init(&a);
    #[cfg(target_os = "macos")]
    mac::init(&a);
    #[cfg(windows)]
    win::init(&a);
    // A Mac's or a PC's own screen is only served locally unless --addr says otherwise;
    // a VM's X11 display sits behind the platform's proxy.
    let default_addr = if cfg!(not(target_os = "linux")) {
        "127.0.0.1"
    } else {
        "0.0.0.0"
    };
    let addr = a
        .get("addr")
        .cloned()
        .unwrap_or_else(|| default_addr.into());
    let port: u16 = a.get("port").and_then(|p| p.parse().ok()).unwrap_or(6901);
    let ncpu = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4) as u32;
    let vcfg = video::VideoConfig {
        display: display.clone(),
        #[cfg(target_os = "macos")]
        enable_resize: truthy(a.get("enable-resize"), false) && !truthy(a.get("read-only"), false),
        fps: range_max(a.get("framerate"), 60.0) as u32,
        preset: a
            .get("preset")
            .cloned()
            .unwrap_or_else(|| "ultrafast".into()),
        encoder: encoder::EncoderPreference::new(a.get("encoder").map(|s| s.as_str())),
        // Sliced threads: lower latency than one, and x264's slicing overhead grows with thread
        // count, so more than four only add CPU at 2560x1600. Ghostex: at 4K eight take about 14 ms
        // a frame where four take 18 with the `screen` preset, and 60 frames leave 16.7.
        threads: a
            .get("encoder-threads")
            .and_then(|v| v.parse().ok())
            .unwrap_or((ncpu / 4).clamp(1, 8)),
        convert_threads: a
            .get("convert-threads")
            .and_then(|v| v.parse().ok())
            .unwrap_or(4),
        crf: range_max(a.get("crf"), 24.0) as f32,
        // Selkies' --video-bitrate becomes the ceiling for adaptive bitrate.
        max_kbps: range_max(a.get("max-kbps").or(a.get("video-bitrate")), 30000.0) as u32,
        paintover_crf: range_max(a.get("paintover-crf"), 16.0) as f32,
        paintover_burst: range_max(a.get("paintover-burst"), 3.0) as u32,
        paintover_delay_ms: range_max(a.get("paintover-delay-ms"), 150.0) as u64,
        min_kbps: range_max(a.get("min-kbps"), 2000.0) as u32,
        stripes: range_max(a.get("stripes"), 1.0) as u32,
        // Opt-in: one thread unless a frame would miss the frame budget. x264's sliced
        // threads cost ~3x the CPU on desktop content, so this saves 20-55% CPU, but
        // small updates encode a few ms slower on one thread.
        adaptive_threads: truthy(a.get("adaptive-threads"), false),
        coalesce: std::time::Duration::from_micros(range_max(a.get("coalesce-us"), 0.0) as u64),
    };
    if let Some(fps) = a.get("motion-framerate") {
        let fps = range_max(Some(fps), 0.0);
        let roomy = range_max(a.get("roomy-motion-framerate"), fps);
        set_motion_framerate(fps as u32, roomy as u32);
    }
    let clip = a
        .get("enable-clipboard")
        .map(|s| s.as_str())
        .unwrap_or("true");
    let clip_mode = desktop::ClipboardMode {
        to_server: matches!(clip, "true" | "in"),
        // Ghostex: someone who may only watch gets nothing that was copied here.
        to_client: matches!(clip, "true" | "out") && !truthy(a.get("read-only"), false),
    };
    let audio_on = truthy(a.get("audio-enabled"), true);
    // Single-window scope-locked sessions omit desktop audio so audio from other apps cannot leak.
    #[cfg(target_os = "macos")]
    let audio_on = audio_on && !mac::window_scope_locked();
    #[cfg(all(target_os = "linux", not(feature = "pulseaudio")))]
    let audio_on = audio_on && {
        log::info!("desktop audio off: this voxl was built without PulseAudio");
        false
    };
    #[cfg(all(target_os = "linux", feature = "pulseaudio"))]
    let audio_on = audio_on
        && (audio::available() || {
            log::info!("desktop audio off: libpulse-simple.so.0 is not installed");
            false
        });

    let hub = hub::Hub::new();
    let _ = HUB.set(hub.clone());
    // --read-only: the viewer watches the desktop, it does not drive it. Only the
    // commands watching needs are accepted (see server::READ_ONLY_COMMANDS), uploads
    // are refused, and the page hides the controls that would send anything else.
    let read_only = truthy(a.get("read-only"), false);
    // --enable-resize (as in selkies): clients resize the desktop to their window. Not
    // for read-only viewers: a new size changes the desktop for everyone.
    let enable_resize = truthy(a.get("enable-resize"), false);
    if enable_resize && read_only {
        log::warn!("--enable-resize is ignored with --read-only: viewers can't resize the desktop");
    }
    let screen = (enable_resize && !read_only)
        .then(|| match screen::Screen::open(display.as_deref()) {
            Ok(s) => {
                log::info!("dynamic resolution on, up to {}x{}", s.max().0, s.max().1);
                Some(s)
            }
            Err(e) => {
                log::warn!("dynamic resolution unavailable: {e}");
                None
            }
        })
        .flatten();
    let resize_on = screen.is_some();
    // Desktop pixels per CSS pixel of the viewer's window. The default matches a
    // 144 DPI desktop (apps drawn at 1.5x), so windows look as big as in the viewer;
    // on a Mac, the capture's pixels per point.
    #[cfg(target_os = "linux")]
    let default_scale = 1.5;
    #[cfg(target_os = "macos")]
    let default_scale = mac::capture_scale();
    // On Windows, the display's scaling (150% -> 1.5).
    #[cfg(windows)]
    let default_scale = win::dpi_scale();
    let resize_scale = range_max(a.get("resize-scale"), default_scale);
    #[cfg(target_os = "linux")]
    if let Err(e) = linux::connect().await {
        log::error!("video init failed: {e}");
        std::process::exit(1);
    }
    if let Err(e) = video::spawn(vcfg, hub.clone(), screen) {
        log::error!("video init failed: {e}");
        std::process::exit(1);
    }
    let radius = range_max(a.get("round-corners"), 0.0) as u16;
    // --round-windows=title:radius,...: round specific windows (docks included) by title.
    let named: Vec<(String, u16)> = a
        .get("round-windows")
        .map(|v| {
            v.split(',')
                .filter_map(|e| {
                    e.rsplit_once(':')
                        .and_then(|(n, r)| Some((n.to_string(), r.parse().ok()?)))
                })
                .collect()
        })
        .unwrap_or_default();
    if radius > 0 || !named.is_empty() {
        #[cfg(target_os = "linux")]
        if let Err(e) = corners::spawn(display.clone(), radius, named) {
            log::warn!("rounded corners unavailable: {e}");
        }
        #[cfg(not(target_os = "linux"))]
        log::info!("--round-corners/--round-windows only apply to X11 desktops");
    }
    let clipboard = match desktop::spawn(display.clone(), hub.clone(), clip_mode) {
        Ok(h) => Some(h),
        Err(e) => {
            log::error!("cursor/clipboard init failed: {e}");
            None
        }
    };
    let px_per_notch = range_max(a.get("scroll-px-per-notch"), 180.0);
    match input::spawn(display.clone(), clipboard, px_per_notch) {
        Ok(tx) => *hub.input.lock() = Some(tx),
        Err(e) => log::error!("input init failed: {e}"),
    }
    #[cfg(any(not(target_os = "linux"), feature = "pulseaudio"))]
    if audio_on {
        let dev = a
            .get("audio-device-name")
            .cloned()
            .unwrap_or_else(|| DEFAULT_AUDIO_DEVICE.into());
        let br = range_max(a.get("audio-bitrate"), 128000.0) as i32;
        audio::spawn(dev, br, hub.clone());
    }

    // --file-transfers=upload,download (as in selkies); "none" turns both off.
    let transfers = a
        .get("file-transfers")
        .cloned()
        .unwrap_or_else(|| "upload,download".into());
    let root = a
        .get("files-root")
        .cloned()
        .or_else(|| std::env::var("HOME").ok())
        .or_else(|| std::env::var("USERPROFILE").ok())
        .unwrap_or_else(|| "/".into());
    let root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.into());
    let files = std::sync::Arc::new(files::Files {
        root,
        // Uploading writes to the desktop, so a read-only viewer does not get it.
        upload: !read_only && transfers.split(',').any(|t| t.trim() == "upload"),
        download: transfers.split(',').any(|t| t.trim() == "download"),
        default_dir: a
            .get("upload-dir")
            .cloned()
            .unwrap_or_else(|| "Downloads".into())
            .trim_matches('/')
            .to_string(),
        max_upload_bytes: (range_max(a.get("max-upload-mb"), 0.0) * 1048576.0) as u64,
    });
    log::info!("file transfer: {transfers} under {}", files.root.display());
    // --microphone-enabled (as in selkies): browser microphone -> a FIFO that PipeWire/PulseAudio
    // module-pipe-source reads on Linux, the Ghostex Microphone HAL sink (or fallback loopback
    // device) on macOS, or a virtual audio cable on Windows. Embedded hosts control permission
    // dynamically via `allow_mic` (`--ghostex-mic=` + `mic on`/`mic off` on stdin); standalone
    // `voxl --microphone-enabled=true` opens the gate by default when `allow_mic` was not called.
    let mic_enabled = truthy(a.get("microphone-enabled"), false);
    mic::set_default_allowed_if_unset(mic_enabled);
    #[cfg(target_os = "linux")]
    let mic_preferred = a
        .get("microphone-fifo")
        .cloned()
        .or_else(|| Some("/tmp/voxl-mic.fifo".into()));
    #[cfg(not(target_os = "linux"))]
    let mic_preferred = a.get("microphone-device").cloned();
    let mic = mic_enabled.then(|| {
        let tx = mic::spawn(mic_preferred, hub.clone());
        let _ = MIC_TX.set(tx.clone());
        tx
    });
    let mic_offered = mic.is_some() && mic::allowed() && mic::snapshot().device_ready;
    {
        let mut extra = hub.hello_extra.lock();
        extra.insert("os".into(), std::env::consts::OS.into());
        extra.insert("audio".into(), audio_on.into());
        extra.insert("mic".into(), mic_offered.into());
        if read_only {
            extra.insert("readOnly".into(), true.into());
        }
        extra.insert(
            "files".into(),
            serde_json::json!({"upload": files.upload, "download": files.download, "dir": files.default_dir}),
        );
        if resize_on {
            extra.insert(
                "resize".into(),
                serde_json::json!({ "scale": resize_scale }),
            );
        }
    }
    // --favicon: the tab's icon (default: voxl's own).
    let (favicon, favicon_type) = server::favicon(a.get("favicon").map(|s| s.as_str()))
        .unwrap_or_else(|e| {
            log::error!("{e}");
            std::process::exit(1);
        });
    let state = server::AppState {
        hub: hub.clone(),
        audio: audio_on,
        epoch: Instant::now(),
        files,
        mic,
        resize: enable_resize && !read_only,
        read_only,
        // --direct: a WebRTC route for the picture to viewers at least --direct-min-rtt ms away;
        // --direct-stun names the servers both sides ask for their outside address.
        direct: truthy(a.get("direct"), false).then(|| {
            std::sync::Arc::new(direct::Config {
                stun: a
                    .get("direct-stun")
                    .map(|s| s.split(',').filter(|s| !s.is_empty()).map(str::to_owned))
                    .into_iter()
                    .flatten()
                    .collect(),
                min_rtt_ms: range_max(a.get("direct-min-rtt"), 15.0) as u32,
            })
        }),
        // GET /screenshot, /record; --max-record-seconds caps a recording's length.
        recorder: record::Recorder::new(
            hub.clone(),
            std::time::Duration::from_secs_f64(range_max(a.get("max-record-seconds"), 300.0)),
        ),
        // --title: the browser tab's title.
        index: server::index_html(
            a.get("title")
                .map_or("Voxl Computer Stream", |t| t.as_str()),
        ),
        favicon,
        favicon_type,
    };
    // --allowed-hosts and --allowed-origins: the host names and other sites voxl answers
    // besides IP addresses, localhost and its own page (see access.rs).
    let access = std::sync::Arc::new(access::Access::new(
        a.get("allowed-hosts").map(|s| s.as_str()),
        a.get("allowed-origins").map(|s| s.as_str()),
    ));
    // The login (see login.rs): a password, given or made up at startup, unless
    // --enable-basic-auth=false.
    let login =
        login::Login::from_args(&a).map(|(l, generated)| (std::sync::Arc::new(l), generated));
    let mut app = server::router(state);
    if let Some((l, _)) = &login {
        app = app.layer(axum::middleware::from_fn_with_state(
            l.clone(),
            login::check,
        ));
    }
    // Added last, so it runs first: a request for the wrong host or from another site's
    // page is turned away before the login is asked for.
    let app = app.layer(axum::middleware::from_fn_with_state(access, access::check));
    // HTTPS (see tls.rs). A self-signed certificate names this machine, the bound address
    // and the --allowed-hosts names.
    let tls = {
        let mut names = vec!["localhost".to_string(), "127.0.0.1".into(), "::1".into()];
        for v in ["COMPUTERNAME", "HOSTNAME"] {
            if let Ok(h) = std::env::var(v) {
                names.push(h.to_ascii_lowercase());
            }
        }
        if !matches!(
            addr.as_str(),
            "0.0.0.0" | "::" | "127.0.0.1" | "::1" | "localhost"
        ) {
            names.push(addr.clone());
        }
        for h in a.get("allowed-hosts").map_or("", |s| s.as_str()).split(',') {
            let h = h.trim();
            if !h.is_empty() && h != "*" {
                names.push(
                    h.strip_prefix('.')
                        .map_or(h.to_string(), |d| format!("*.{d}")),
                );
            }
        }
        names.sort();
        names.dedup();
        tls::from_args(&a, names)
    };
    let scheme = if tls.is_some() { "https" } else { "http" };
    let listener = tokio::net::TcpListener::bind((addr.as_str(), port))
        .await
        .expect("bind");
    log::info!("listening on {scheme}://{addr}:{port}");
    // Where to point a browser on this machine.
    let page = match addr.as_str() {
        "0.0.0.0" | "::" => format!("{scheme}://localhost:{port}/"),
        a if a.contains(':') => format!("{scheme}://[{a}]:{port}/"),
        a => format!("{scheme}://{a}:{port}/"),
    };
    match &login {
        Some((l, true)) => log::info!(
            "open {page}?token={} to sign in (the password is {0}; choose one with --basic-auth-password or VOXL_PASSWORD)",
            l.password()
        ),
        Some((_, false)) => log::info!(
            "login on: sign in at {page} with the password, or open {page}?token=<password>"
        ),
        None => log::info!("login off (--enable-basic-auth=false): anyone who reaches {page} can use this desktop"),
    }
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            let mut term = signal(SignalKind::terminate()).unwrap();
            let mut int = signal(SignalKind::interrupt()).unwrap();
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
        }
        #[cfg(windows)]
        let _ = tokio::signal::ctrl_c().await;
        log::info!("shutting down");
        let _ = tokio::task::spawn_blocking(let_go_and_leave).await;
    });
    if let Some(config) = tls {
        return tls::serve(listener, app, config).await;
    }
    use axum::serve::ListenerExt;
    let listener = listener.tap_io(|tcp| {
        let _ = tcp.set_nodelay(true);
    });
    axum::serve(listener, app).await.unwrap();
}
