# Ghostex changes to voxl-server 0.4.0

This is the published voxl-server 0.4.0 crate (MIT, https://github.com/tembo/voxl), with the changes below
for Ghostex's remote screen helper. They are meant to go upstream; drop this copy once a release has them.

## Windows: GDI screen-capture fallback

- `src/win/gdi_capture.rs` + `src/tile_diff.rs` + `src/win/capture.rs`: DXGI Desktop Duplication
  remains the default capture backend on Windows; when `DuplicateOutput` fails at startup (VMs,
  headless virtual monitors, Basic Display Adapter, or Remote Desktop transitions) or stays
  unavailable after ~2 s of access-loss retries mid-session, capture falls back automatically to a
  persistent Win32 GDI `BitBlt` top-down 32-bit BGRA DIB section.
- `src/tile_diff.rs` compares 64x64 BGRA tiles against the previous frame, copying only changed
  tiles and emitting zero damage while the screen is still.

## Windows: `--max-capture-pixels`

macOS already streams a smaller copy of a display above a pixel budget (`--max-capture-pixels`).
Windows always streamed the display's own size, so a phone viewing a 4K PC got a 3840x2160 H.264
stream (level 5.2), which many phones decode slowly or refuse. The same option now works on Windows
(default 0: the display's own size, so nothing changes unless it is given):

- `src/win/mod.rs`: reads the option; `stream_size()` picks the streamed size (same shape, even);
  `Geometry` carries the streamed size beside the display's.
- `src/win/capture.rs`: capture stays at the display's size; each changed band is scaled into a
  smaller BGRA copy with libyuv `ARGBScaleClip` (box filter), which conversion, snapshots and the
  latency marker then read. Changed areas are mapped to streamed pixels (grown by one for the filter).
- `src/win/input.rs`: pointer positions arrive in streamed pixels and are scaled back to the display.
- `src/help.rs`: the option in the Windows help.
- `src/linux/` + `build.rs` + `src/convert.rs` + `src/{lib,hub,server,video}.rs`: Linux Wayland host support (`wayland_wlroots` for Hyprland/Sway/wlroots via `zwlr_screencopy_manager_v1`, `zwlr_virtual_pointer_manager_v1`, `zwp_virtual_keyboard_manager_v1`, `zwlr_data_control_manager_v1`; `wayland_portal` for GNOME/KDE via `RemoteDesktop` + `ScreenCast` + PipeWire + persisted `restore_token`; runtime fallback to X11), pure-Rust BT.601 fallback when `libyuv` is not installed, Linux `--max-capture-pixels` downscaling, multi-monitor display switching, and HTTP `/displays` + `POST /input` endpoints for gated agent access.

- `build.rs`: clears `OPUS_NO_PKG_CONFIG` before probing Opus. The Ghostex repository's `.cargo/config.toml` sets it for another crate (audiopus_sys), and cargo passes it to this build script too, where it made the pkg-config lookup of Opus abort.

- `src/linux/portal.rs`, `src/linux/pipewire_ffi.rs`, `src/linux/mod.rs`, `src/lib.rs`: the GNOME and KDE portal path never got to a picture (Ghostex #2068). What was wrong and is fixed:
  - zbus's blocking calls run a Tokio runtime of their own and panicked inside `serve`. `linux::connect()` now opens the session on a plain thread, which `serve` awaits before capture and input start.
  - The D-Bus connection that opened the session was dropped, which closes the session; it is kept, and input goes through it (the portal refuses any other).
  - `SelectSources` no longer gets `persist_mode` and `restore_token` (refused for a remote desktop session; `SelectDevices` takes them), and `ConnectToEIS` is not called (the portal refuses `Notify*` after it).
  - The negotiated video format keeps its values inside a Choice, which the parser now reads.
  - Another display or a new size opens a PipeWire connection of its own, and the old capture ends without waiting for a frame.
  - The session's `Closed` signal (the desktop's Stop sharing) ends the program, and an answer that shares no monitor is not remembered.

`.cargo-ok` was removed (a registry marker); nothing else differs from the crate.

## Sound a viewer asks for, and a sound button in the page

Published voxl captures sound for every viewer whose browser decodes Opus, starts it on the first
click and has no control for it. Here nothing is captured until a viewer turns sound on:

- `web/`: the toolbar has a speaker button and a volume slider (`#snd`, `src/client/audio.ts`). Sound
  starts off; the choice is kept in the `ghostex_screen_sound` cookie. `?sound=off` hides it.
- A viewer sends `au,0|1|2` (off, Opus, PCM). PCM (message `0x05`, 16-bit stereo, 48 kHz) is for
  web views without WebCodecs audio. `/stats` says which each viewer has on.
- `src/audio_out.rs`: what the three systems' captures share (encoding, silence, who wants what);
  `src/{audio,mac/audio,win/audio}.rs` only capture.
- At most 200 ms of sound waits for one viewer (`Client::send_audio`), so a slow connection drops sound
  instead of delaying the picture and the messages behind it.
- `src/audio.rs`: Linux opens `libpulse-simple.so.0` when it needs it, so the helper starts on a
  computer without it, and captures `@DEFAULT_MONITOR@`.
- `allow_audio()` in `src/lib.rs`: the embedding program can refuse sound while viewers watch; they
  are told with `{"t":"audio","on":false}`.

## The viewing window's own bar

Ghostex's desktop window draws the controls in its top bar, so nothing covers the desktop:

- `web/src/client/host.ts`: with `?bar=1` and a message channel (`webkit.messageHandlers.voxlHost` or
  `window.ipc`) the page hides its toolbar, takes commands from `window.voxlHost(command)` (sound, view
  only, actual size, display, keys, a menu to draw, the room a bar takes over the page) and says what the
  server offers. Without both, the page is as before.
- `web/src/client/{zoom,video,pointer}.ts`: actual size, one desktop pixel per screen pixel; the mouse near
  the window's edge moves the view.

## Linux: a virtual keyboard keymap Xwayland can take

The built-in US keymap uploaded to `zwp_virtual_keyboard_v1` had no `indicator` entries and
declared `Alt` and `Super` in both `xkb_types` and `xkb_compatibility`. The compositor forwards it to
Xwayland, whose indicator table then ends up NULL; the next `XkbGetIndicatorMap` from any X11 app
(every libxkbcommon-x11 app sends one on a keymap change) crashed Xwayland and closed every X11
window. `src/linux/keysym.rs`: the keymap now has the standard Caps, Num and Scroll Lock indicators,
and declares its virtual modifiers once (only to silence xkbcomp warnings; the indicators are the fix).

## Fewer, sharper frames while the screen moves

Published voxl encodes every changed frame at the full frame rate, so scrolling a page of text at 60
frames a second on a few megabits leaves each frame too few bits and the text turns to blocks until
the paint-over settles it:

- `--motion-framerate=N` and `set_motion_framerate(N)` in `src/lib.rs` (0, the default, is no limit):
  after a frame where at least a quarter of the macroblocks changed (`BIG_MOTION_SHARE` in
  `src/video.rs`), the next frame waits for 1/N of a second, and such a frame may use the bits of the
  frames it stands for (its VBV cap times `fps / N`). Typing and small changes still go out at once.
- `--roomy-motion-framerate=N` (default: the same as `--motion-framerate`) is the limit while every
  viewer's connection has room to spare: its bitrate target has climbed past 10 Mbit/s, or 60 frames
  of the size the last big ones had fit under it, and nothing was congested for two seconds
  (`ClientLinkCtl::roomy` in `src/hub.rs`). A slow link never has room, so there Balanced sends 30,
  Smooth 60 and Sharp 15 (`motion_limit` in `src/video.rs`).
- `--preset=screen` in `src/x264_shim.c`: `ultrafast` plus CABAC, one subpixel step, small intra
  blocks and the 8x8 transform. Close to `superfast` on scrolled text in about half the time.
- `--encoder-threads` defaults to at most eight threads instead of four.
- Ghostex passes `--preset=screen` and the computer's Picture while things move as the two frame
  rates, and changes them on a running helper with a `motion-framerate N ROOMY` line on stdin
  (`apps/screen-helper/src/main.rs`).

## Linux: a 4K screen at 60 frames a second

- `src/linux/wlroots.rs`: a captured frame's buffer is handed to the video thread instead of copied
  twice, three buffers taking turns, and the capture thread holds for three quarters of a frame
  instead of a whole one, which often missed the next change.
- `src/convert.rs` `scale_bgrx_rows`: sums rows, then columns, on four threads; the same pixels in
  about a fifth of the time.

## Windows: hardware H.264 encoding via Media Foundation

- `src/win/mf_encoder.rs` + `src/annexb.rs`: low-latency hardware H.264 encoding through Windows
  Media Foundation Transforms (`MFT_ENUM_FLAG_HARDWARE`), covering NVIDIA, Intel Quick Sync, AMD
  AMF, and ARM64/Qualcomm GPUs. `mfplat.dll` is loaded dynamically at run time so Windows N /
  Server Core systems without the Media Feature Pack still start cleanly and use x264.
- `--encoder=auto` (the default) uses a hardware Media Foundation H.264 encoder when present and
  falls back to x264 automatically when none is available (such as a VM or Basic Display Adapter)
  or when the hardware encoder fails or times out mid-stream. Pure-software Media Foundation MFTs
  are skipped so x264 (`--preset=screen`) remains the software encoder.
- `src/annexb.rs` caches SPS/PPS parameter sets (seeded from `MF_MT_MPEG_SEQUENCE_HEADER` and live
  keyframes), strips Access Unit Delimiters, and guarantees every IDR starts with SPS+PPS.

## Encoding on an NVIDIA card (Linux, and Windows when asked)

- `src/nvenc/nvenc_shim.c`: H.264 through NVENC, with the calls `src/encoder.rs` makes to x264. The
  driver's `libcuda.so.1` and `libnvidia-encode.so.1` are opened at run time, so the helper needs
  neither to build nor to start. `nvEncodeAPI.h` is NVIDIA's MIT-licensed header from
  FFmpeg/nv-codec-headers n11.1.5.3 (driver 470 or newer).
- `--encoder=auto` (the default) uses the card and falls back to x264 when it can't open (no NVIDIA
  card, its memory is full, a picture wider than 4096) or stops in the middle of a stream. On a Mac it
  uses VideoToolbox the same way. `--encoder=software` always uses x264, and so does a picture split
  into stripes.
- Windows builds have the same encoder (`nvcuda.dll`, `nvEncodeAPI64.dll`), used only with
  `--encoder=hardware`: nobody has run it on a Windows computer yet.
- `leave()` in `src/lib.rs` ends the helper without the libraries' exit handlers: NVIDIA's never
  returns while the encoder is open.
- The card has no CRF, so `--crf` and the paint-over CRF are the lowest QP it may use. The average QP it
  reports tells the small passes of a slow link when the picture is sharp (`src/sharpen.rs`).

## A direct route for the picture to viewers far away

One lost packet holds up everything behind it on a WebSocket. At a 50 ms round trip, 1% lost packets
left 13 to 18 frames a second of a 60 fps stream; this route shows 54 to 61.

- `src/direct/mod.rs`: with `--direct`, a viewer at least `--direct-min-rtt` milliseconds away is
  offered a WebRTC data channel (str0m; UDP, unordered, nothing sent again by the channel itself). Only
  the picture moves to it. Input, sound, the clipboard and all control stay on the WebSocket, and so
  does the picture whenever the route can't open, goes quiet or crashes (`contain`: a panic on it
  ends only the route, while any other still ends the helper). `--direct-stun` names a STUN server;
  without one it opens only where one side can reach the other's own address.
- `src/direct/repair.rs`: each picture travels with spare packets, as many as the measured loss calls
  for, that rebuild lost ones without another round trip. What they don't cover is asked for again.
- `web/src/direct.ts` (rebuilding, in the worker) and `web/src/client/direct.ts` (the connection, on
  the page). A viewer that doesn't know the offer ignores it and keeps the WebSocket.
- `src/hub.rs` (`ClientLinkCtl`): on this route the bitrate stops growing above 5% lost packets and falls
  above 10%, as long as the stream asks for more than the link carries. Fewer are only repaired. The
  WebSocket's pings no longer make a viewer's link slow there: they wait behind lost packets.
- Acks have one form on both ways: `a,<frame>,<ms its decoder took>,<ms it waited for lost packets>`,
  the last only on this route. That wait is taken out of the delay, for it says nothing about how full
  the link is, and stays in what the link carries: a link too small for the stream loses much of a
  picture, and without the wait it would look faster than it is.
- When the picture changes its way the viewer starts over like a new one, but a narrow link keeps its
  target (`Client::new_path`). `web/src/worker.ts` asks once more over the WebSocket for a whole picture
  that does not come: here the request itself can get lost, and input would stay paused on a still
  screen.
- `/stats` says who is on it (`direct`) and what is lost (`loss_permille`).
- `../sctp-proto-0.10.9` and `../str0m-rust-crypto-0.7.0` are changed copies, each with its own
  `GHOSTEX-CHANGES.md`.

## Mac permission guide

When gxserver sets `GHOSTEX_SCREEN_GUIDED`, the Mac backend leaves the Accessibility prompt to Ghostex's floating guide. It still checks access and reports when control is unavailable.

## macOS display wake

In `src/mac/stream.rs`, retry a missing display briefly on start and restart.
Keep the chosen display ID and report an unavailable display separately from
permission denial. Check CoreGraphics sleep state on missing displays and
missing first frames in `stream.rs`, `capture.rs` and `ffi.rs`.

## Mobile touch model (iOS WKWebView and Android WebView)

Published voxl's web viewer auto-focused `#kbd` on load and on every `#surface` focus, lacked `user-select` / `-webkit-touch-callout` suppression, and tracked multi-touch exclusively through `PointerEvent`s on `#surface` (`#pad` relied on cross-element `setPointerCapture` without lift/cancel listeners). On iOS WKWebView, every tap raised the software keyboard, long press triggered text/image selection (`Copy | Translate`) instead of right click, and a dropped `pointerup` left a ghost finger in `pts` that turned subsequent single-finger navigation into a pinch zoom:

- `web/src/client/{touch,pointer,zoom}.ts`: drive touch gestures from `TouchEvent`s (`{ passive: false }`, calling `preventDefault()` on `touchstart`/`touchmove` and syncing active points directly from `TouchEvent.touches` so abandoned touches can never leak); keep `PointerEvent`s for mouse/pen (with `lostpointercapture`/window cleanup fallback for pointer-only touchscreens). Suppress WebKit `gesture*` and non-keyboard `selectstart`. Count host frame wrappers (`#gx-frame` / `surface.parentElement`) as backdrop so two-finger gestures starting beside the picture pinch smoothly, clamp zoom to the host frame container, and never emit a clamped right click from a backdrop two-finger gesture.
- `web/src/client/touch.ts` + `web/index.html`: make long press (450 ms) and two-finger tap send a right click in both direct touch and trackpad modes with clear visual ring and native haptic feedback (`ReactNativeWebView` bridge + `navigator.vibrate` fallback); support double-tap-and-drag in trackpad mode; require a deliberate spread (`PINCH_SLOP = 18` px, `gap > moved * 1.15`) to enter pinch zoom so two-finger scroll never zooms, and add a `1×` zoom reset button (`#zoom-btn`) when zoomed in.
- `web/src/client/{keyboard,toolbar,main,host}.ts` + `web/index.html`: never autofocus `#kbd` or make `#surface` focusable on touch devices; keep `#kbd` read-only until `#kb-btn` is tapped, fix the blur-before-click toggle race on `#kb-btn`, lift `#tools.touch` above `visualViewport` while the soft keyboard is open, and disable selection/callout CSS across the viewer while keeping `#kbd` editable. Sets `window.__voxlTouchV2 = true`.

## Host-gated low-latency phone microphone (macOS HAL, Linux PipeWire, Windows)

- `allow_mic(bool)` and `set_mic_sink(Option<String>)` in `src/lib.rs`, controlled by `--ghostex-mic=` and `mic on` / `mic off` / `mic-fifo` on stdin in `apps/screen-helper/src/main.rs`. Microphone access defaults to off and viewers cannot bypass the host gate; live offer updates go out as `{"t":"micOffer","on":bool}` and `/stats` includes a `mic` telemetry object.
- `src/mic.rs`: a jitter queue that follows the link (`src/jitter.rs`: 80 ms at the start, then 40 to 400 ms from how unevenly the last packets came, played slightly faster or slower to get there; nothing is cut below a 1 s cap) with 32-sample smooth fade-out on underrun or stop, and both `live` and `ptt` (push-to-talk with 10 s warm sink tail on `mi,0,ptt`) modes.
- `src/mac/mic.rs`: resolves Ghostex's hidden CoreAudio internal sink (`com.madda.ghostex.microphone.sink`) via `kAudioHardwarePropertyTranslateUIDToDevice` and drives it directly with a 256-frame (~5.3 ms) CoreAudio HAL IOProc (`AudioDeviceCreateIOProcID`), with low-latency 2x10 ms AudioQueue fallback for BlackHole/Loopback/VB-Cable/Soundflower.
- `src/win/mic.rs`: 30 ms WASAPI shared buffer with 10 ms writes and on-demand start/stop.
- `web/src/client/mic.ts` + `web/src/protocol.ts` + `web/src/client/main.ts`: PTT and live capture API, 10 ms / 20 ms Opus VoIP preference, iOS `audioSession.type = 'play-and-record'` coordination, warm PTT gating, and RMS level metering.
- `src/mic.rs` + `src/jitter.rs` + `src/mac/mic.rs`: a press with nobody reading the virtual microphone holds its first speech (`Playout::hold`, a 4 s cap while held and until caught up) until an app reads the device or 2.5 s, then plays it out slightly faster without dropping a word; the viewer hears `{"t":"micHold","on":true}` and `{"t":"micHold","on":false,"ms":…,"reader":bool}`. A viewer that lets go (`mi,0,ptt`) or stops (`mi,0`) hears `{"t":"micPlayedOut"}` once its last word has left the device ring.
- `src/server.rs`: `GET /audio-input` lists the computer's inputs and its default, `POST /audio-input` with `{"set":"<uid>"}` makes one the default (macOS), as `--ghostex-input=` prints them, so the embedding program switches the input on a press in milliseconds through the running server.
- `web/src/client/mic.ts` + `web/src/client/micDevices.ts`: a `devicechange` stops a press or reopens the panel's capture only when the audio inputs (`deviceId|groupId`) differ from those listed when the capture opened; Safari fires the event right after a successful getUserMedia without any device coming or going (w3c/mediacapture-main#688), which stopped a press made while the capture opened.
- `src/mac/mic.rs`: a reader whose responsible process is `/usr/libexec/replayd` (ScreenCaptureKit recording the microphone for an app that captures the screen) is named "an app that captures the screen", since Core Audio does not say which app it records for.
- `src/mic.rs` and `src/jitter.rs`: while nobody reads the virtual microphone, each word waits for a reader up to 2.5 s from its arrival, also after the press ends and across the next press, whose words queue behind it; older words are dropped one by one and never played. A reader in time hears everything once and in order, and `micPlayedOut` follows the last word; with nobody, the last word's limit sends it. Words held after 3 s without one (a stalled link, or gxserver switching the input again) are dropped when the page's own stop ends the press (`mi,0`); a lifted finger (`mi,0,ptt`) keeps them. A closed socket drops everything.
- `src/mic.rs` and `src/jitter.rs`: words count as heard only by a reader that stays. A reader that goes within 500 ms of opening (an app that opens the virtual microphone for a moment when the default input changes) costs nothing: what it was played and what waits go back to wait, each word with its own age, and what was still queued for the device is not played (`RtRing::discard_queued`). Once a reader has read 500 ms, what reached the device 150 ms before counts as heard, on the device's own clock (`RtRing::handed`); `micPlayedOut` waits for the last word to be heard, so a reader that follows the default input has it all before the input goes back. A reader that stays is played to at once. Whether Ghostex Microphone is read is asked by a thread of its own (`ReaderWatch`, every 5 ms while a press or waiting words need the answer, every 50 ms otherwise while the device runs, so also while Keep on is on and an app reads), since Core Audio now and then takes ~100 ms to answer; the playout thread only reads the answer and runs at the user-interactive priority class, so a loaded computer does not leave holes in the 20 ms it feeds the device ahead. The list of apps that record from the virtual microphone, sent once a second to an open Voice panel (`micListeners`), is asked on that thread too, so the playout thread never calls Core Audio. Where nobody can be asked who reads (another loopback device as the sink), the words play at once, also in the middle of a hold.
- `src/mic.rs` (`DeviceClock`), `src/jitter.rs` and `src/mac/mic.rs`: words play only to a device that takes sound. When its clock stands still for 100 ms although it is wanted (Core Audio restarting), the words wait, whatever the last answer about who reads was, each with its own 2.5 s age; they play again once the device has taken 30 ms, and the last word's limit gives the input back when Core Audio never returns. Before, they ran into the 1 s cap and were cut; after a hold that cap now returns only once the backlog is down to 0.5 s, so a device that stops just then costs nothing either. While the driver has listed its hidden sink but not yet Ghostex Microphone (the 3 s after Core Audio loads it), nobody counts as reading.
- Known and accepted: an app that stops reading and opens the virtual microphone again within 2.5 s may hear the last 3 to 6 words twice (rather than lose them); with an app that was already reading, a tap of 0.1 to 0.2 s gives the input back 0.2 to 0.3 s later, since each press has the app read 500 ms again.
- `web/src/client/mic.ts`: after every `mi,0` while the panel is still open the page sends `ma,1` again, since older servers' stop also ended the panel's arm; `web/src/client/mic.test.ts` drives the real `createMic` with stand-ins for the browser objects.
- `src/mic.rs` + `src/server.rs`: a stop (`mi,0`: Keep on off, an interruption) ends only the talking and leaves the panel's arm; a closed socket sends the new `MicMsg::Gone`, which also ends the arm. Pages close their panel with `ma,0`.
- `web/src/client/mic.ts`: a press or an opened panel that ends the last interruption tells the phone at once (`voxl-mic` with `interruptedReason: null`), before the capture opens, so a phone counts only an interruption that comes after it.

- `src/mic.rs` on Linux: the device counts as ready only while something reads the pipe (`probe_device`), a pipe nobody reads any more (PipeWire restarted) makes the next press look again, and the pipe is closed after 3 s without sound, so the helper no longer wakes 100 times a second between presses.
- `src/mic.rs`, `src/mac/mic.rs`, `src/win/mic.rs`: a device that keeps failing is logged now and then instead of at every try; the ring is emptied when everything is dropped, so no old speech opens the next press; the macOS fallback session ends when its device is gone or stands still, or once Ghostex Microphone is there.
- `web/src/client/mic.ts` + `web/src/client/main.ts`: when the page stops the microphone because the picture stalled, its `voxl-mic` message says why (`interruptedReason`: `disconnected`, or `background` on a hidden page) and repeats it until the picture is live, then sends `interruptedReason: null`. The phone starts Keep on again by itself on that.

## macOS single-window capture, window listing, and fresh snapshots

- `src/mac/windows.rs`: enumerates macOS windows (`SCShareableContent` + `CGWindowListCopyWindowInfo` sharing-state check), marks DRM/auth windows as `protected` and fails closed, captures fresh uncached PNGs via `SCScreenshotManager` (`--list-windows`, `--snapshot-window=<id>`, `--snapshot-display=<id>`, and `GET /snapshot`).
- `src/mac/{stream,capture,mod,input}.rs`: supports single-window ScreenCaptureKit streams (`SCContentFilter::initWithDesktopIndependentWindow`, `--window=<id>`, `--allow-display-switch=false`), confines single-window input via public Accessibility focus (`AXRaise`/`AXMain`/`AXFrontmost`) + WindowServer z-order (`kCGWindowListOptionOnScreenAboveWindow`) and Accessibility hit-testing (`AXUIElementCopyElementAtPosition`), refuses input with structured `inputRefused` / HTTP 409/403/404 states when covered, moved, minimized, closed or protected, and immediately clears pixels to black + broadcasts `sourceState` (`closed` / `protected`) without falling back to the desktop if the window closes or becomes protected.
- `src/mac/windows.rs`: the `--list-windows` answer also lists the displays, so a phone can pick one before anybody watches.
- `src/mac/windows.rs`: a sheet, panel or popover attached to the window counts as the window (`window_of_element` follows `AXTopLevelUIElement` and `AXParent`), and windows are asked before process ids, since web pages and Open panels are drawn by other processes. A click brings a minimized window back. A window that only moved takes input at once, except in the middle of a drag.
- `src/mac/{input,windows,mod}.rs`: an app that does not answer Accessibility within 0.25 s refuses the input, and for a second it is not asked again; moves and scrolls queued before a release are dropped, so a hung app no longer holds up all input.
- `src/mac/input.rs`: a refused hover, scroll or click and a blocked shortcut leave held modifiers alone. Where a refusal has to let go of them, other keys do nothing until the person lets go too, so the rest of Cmd+C never arrives as a plain "c". Cmd+M and F11 are blocked too, and shortcuts are recognised by the key's place on layouts without Latin letters. A clipboard update no longer raises the window. Under `cargo test` nothing is posted.
- `src/mac/{mod,capture}.rs` + `src/video.rs`: a failed switch goes back to the exact source before it, never to the whole display (`commit_target`). A restart of the picture after the window closed keeps showing "closed" instead of ending the helper (`Capturer::ended`). Minimizing and restoring are told to the viewers (`sourceState` `minimized` / `live`).
- `src/{server,hub,lib}.rs`: adds `GET /windows`, `POST /windows`, `GET /snapshot`, WebSocket `win,<id>`, and `hello.source` metadata while enforcing single-window scope lock on `/displays`, `/windows`, `/snapshot`, and audio.

## Mobile keyboard bridge and Turkish / IME typing

- `web/src/client/host.ts` + `web/index.html`: include `window.ReactNativeWebView` in the `?bar=1` host channel alongside `webkit.messageHandlers.voxlHost` and `window.ipc`, set `window.__voxlHostV2 = true`, advertise `capabilities: ['mobileHostV2', 'keyboardBridgeV1', 'clipboardBridgeV1', 'pointerSpeedV1']` (also exposed on `window.__voxlHostCapabilities` and `window.__voxlPointerSpeedV1`) and `keyboardOpen` on `state`, declare `color-scheme: dark` on `:root` and `#kbd`, and handle native host commands (`frame`, `trackpad`, `button`, `scrollStrip`, `fit`, `expectFreshFrame`, `pointer`, `keyboard`, `keyDown`, `keyUp`, `releaseAll`, `typeText`, `armedModifiers`, `clipboardSet`, `clipboardGet`) plus native host events (`bridgeReady`, `firstFrame`, `zoom`, `dragState`, `keyboardState`, `softKey`, `softText`, `modifierUsed`, `oneShotConsumed`, `releasedAll`, `clipboard`, `clipboardResult`) directly inside the page without external script injection or `Worker` wrapping.
- `web/src/client/{frame,video,zoom,touch,pointer,toolbar,main}.ts` + `web/src/worker.ts`: host-managed `#gx-frame` picture viewport and landscape typing `focusZoom` integrated directly into `video.layout()` and `zoom.ts`, native one-thumb `scrollStrip`, host-locked `button` drag with tap-to-release, real decoded-frame `presented` / `firstFrame` signaling across both `OffscreenCanvas` and `MediaStreamTrackGenerator` (preserving closed/protected window states and fast source-switch confirmation), trackpad `pointer { speed }` (`0.5..2.0`) applied inside `glide` before edge clamping, `pointer { follow }` honored within frame bounds, and capture-phase `contextmenu` / `selectstart` hardening over non-editable viewer elements.
- `web/src/client/{pointer,host}.ts`: `scrolling { reverseMouse, reverseTrackpad }` turns around what the page's `wheel` listener sends (not the local view while only watching, nor touch). `wheelDevice { device }` says which device the next wheel events come from; without it the first event of a scroll decides (line steps or a `wheelDelta` in whole 120s is a mouse).
- `web/src/client/{clipboard,host,main,keyboard}.ts`: cache the remote computer's latest clipboard text/image state in memory without logging, emit `clipboard` updates to `host.ts`, suppress silent `navigator.clipboard.write*` calls under `?bar=1` on phone/touch hosts so the phone clipboard is written only after the user explicitly taps Copy in the native Clipboard sheet (older phones without `?bar=1` keep existing behavior), and gate `clipboardSet` and DOM `paste` on connection state, `readOnly`/`viewOnly`, `clipboardEnabled` (`clipboardOff` + `clipRefused`), and stale-frame `inputPaused` (`inputPaused`) before updating local clipboard cache or sending `c,` / `0x11`.
- `web/src/client/{keyboard,main}.ts`: normalize typed/composed text to NFC (Turkish `şğiöüç ŞĞİÖÜÇ` and other layouts), key virtual keydowns safely when `e.code` is empty, keep a zero-width sentinel in `#kbd` on touch devices so Android Gboard Backspace fires on an empty input, diff IME compositions incrementally, route soft-keyboard keys back to the native chord controller when on-screen modifiers are armed (leaving physical Bluetooth keyboards untouched), and press/consume armed modifiers around pointer button events for `Shift+click` and `Option+drag`.
- `src/mac/{ffi,input}.rs` + `src/input.rs` + `src/linux/portal.rs` + `web/src/client/keyboard.ts`: map `XF86XK_Fn` (`0x100811d0`, standard X11 `_EVDEVK(0x1d0)`) on macOS to `kVK_Function` (`63`) with `kCGEventFlagMaskSecondaryFn` (`0x00800000`) posted as `kCGEventFlagsChanged` so immediate `fn` press/release, hold, and `fn` chords reach macOS and dictation apps cleanly while blocking system-escaping Globe shortcuts in single-window control; ignored on Windows, Linux Wayland (wlroots and portal), Linux X11, and older servers.

## Each viewer's link: what it carries, when it is weak, and what the viewer loses

- `src/hub.rs` (`ClientLinkCtl`, `Delivery`) + `src/telemetry.rs`: every viewer has its own rate controller and weak-link state, and the stream's bitrate follows the tightest one; a fast viewer never inherits a slow viewer's warning.
- What a link carries is measured the way TCP and QUIC measure delivery rate for BBR (draft-cheng-iccrg-delivery-rate-estimation): each ack gives the bytes delivered over the time they were in flight, timed at the moments the viewer had the data (each ack's arrival less the decode time it reports, which the page counts from the frame's last part). A sample counts as the link's only when the link held the stream back both during it and around it: flow control held a frame back for that viewer during the sample, and had held its frames back for at least half of the last half second when the frame went out, with traffic behind the hold: at least 350 kbit/s sent in that time (the least the controller ever sends) or a TCP initial window (14,600 bytes, RFC 6928) on the way or in the frame the hold kept back (`src/video.rs` `flow_ok` marks every viewer at its own limit, not only the first, and takes each viewer's own target for its limits). Every other sample, a still screen's included, can only raise the estimate. A sample of the link's that took half a second or more and shows 2.2 Mbit/s or less replaces the older ones: no nap lasts that long, and what the link carried before says nothing about now. A phone's Wi-Fi naps between sparse messages and wakes at a 102.4 ms beacon, or two or three, so a late answer can make flow control hold a small frame back, again and again if the radio naps before each answer; a nap ends whatever the link carries, a narrow link holds the stream back as long as it has more to send. Forgetting a viewer's frames in flight (`Client::clear_inflight`) forgets what was held back behind them too, so the keyframe that goes out on a link that has just died is not taken for its pace. The controller snaps to this measurement, never to the bytes acked per wall-clock half second, which on a still screen is the screen's own trickle.
- A delay counts against the link (cuts the target, makes the link slow) only while the stream asks it for more than it carries: the link holds it back as above, or it sent at least half its target in the last half second. Only what went out while the stream asked counts then (`Asking`): pings are judged by the quickest of the last three of those (a queue delays every ping, a napping radio only some), and the frames' queue average starts at zero with each spell of asking and takes only those frames. How far away the viewer is does not count: a fast link gets as many frames there as nearby. A viewer who moves further away during a session has its pings behind the old baseline while the stream asks for more, until that baseline is 30 s old.
- A link is narrow when the target is at 2.2 Mbit/s or less and the link has shown no more than that: as congestion cuts the target, or as soon as such a half-second sample comes in, whether or not the stream asks for more at that moment. It stops being narrow when the target climbs back to 2.5 Mbit/s through real traffic or the link shows 2.5 Mbit/s or more.
- Known limits of weak-link detection: when a link drops to about 0.5 Mbit/s or less in the middle of a session and the person only switches windows, "Slow link" may come late or go away for a while, because flow control gives a frame up after 4 s and its later ack then measures nothing. A link that drops from about 2 to 2.5 Mbit/s to far less while only windows are switched may also not be shown as slow.
- A still picture gets sharp (`src/sharpen.rs`). From 2.5 Mbit/s on by the burst of passes a frame apart, as published. Under it a change waits behind everything that is on its way, so nothing big is sent at once: a new window comes as coarse as fits into a quarter of a second at the target, and small passes follow, each two quantizer steps finer. The next goes only when the one before has arrived, or has left at the target rate. They end when the picture is sharp (quantizer 20, halfway between a change and a burst's passes: text cannot be told from the screen), when a pass brings nothing more, or at what a whole page of dense text costs (117 bytes a block, so a photo or noise does not go on for ever). A small change is no finer than the picture it lands on, or VideoToolbox would repair the whole picture with it. A keyframe starts the passes over. A sharp picture costs nothing until something changes.
- The keyframe after a stall of 4 s or a restart is sized for what is known of a tight link, not for a new viewer's 8 Mbit/s (`update_clients_link_and_rate`): at 0.5 Mbit/s that was up to 367 KB, which stalled the link again. A fast link that hangs that long also has its target cut, so its picture comes coarse and is sharp half a second later.
- VideoToolbox's low-latency rate control goes by frames, not by time: each frame gets the bits of one interval of the frame rate the encoder was told at the start, and it leaves frames out, keyframes too, while it is over. Told 60 frames a second while fewer were sent (15 in that measurement), it left out half of the changes at 1.2 Mbit/s, and a still screen could show the picture from before the last change. On a tight link the quantizer (`MinAllowedFrameQP`) therefore sizes the frame and the bitrate only leaves room for it (`SIZED_ROOM`); a pass that is left out all the same goes again. The luma error VideoToolbox reports with every frame (`CalculateMeanSquaredError`) says when a pass brought nothing. Tried and given up: raising the bitrate to the bits of the time since the last frame. It let single frames of 277 to 353 KB through in the middle of a scroll.
- Small passes fill what the changes leave of a tight link (`Client::note_pass_sent`). They are no sign that the stream asks for more than the link carries, so they neither cut nor raise the target, nor does a change that waits behind one. What the link carries is measured only with a pass that takes half a second or more after another that did: a phone radio's nap is shorter, and a link that hangs for a moment holds up only what is on its way just then.
- Known limits of small passes: while a clip plays in a corner on a slow link, the still text around it may stay soft. With x264 (no hardware encoder) at about 0.5 Mbit/s, text can stay soft after a scroll or a new window: its prediction of a frame's size has a floor (`coeff_min` in its `ratecontrol.c`), and on a coarse still picture that floor holds the quantizer where nothing is coded any more. VideoToolbox without its low-latency mode does not follow the quantizer, so there text on a slow link stays as soft as one pass leaves it.
- Telemetry carries `simplified` (the weak link costs this viewer sharpness right now, and in Balanced frames: a big change in the last 2 s while the target is under 80% of what such frames would take at their rate, or while flow control held one back; `picture_simplified`, `rate_falls_short`) and `capacityKbps`; the page passes `pictureSimplified` on in its `health` message. Each change of a viewer's judgement is logged with what the controller saw.
- `src/link_tests.rs`: a simulated link (bottleneck, phone decoder, pings, the capture loop's telemetry, the phone's microphone on the way up and, when asked, the phone's Wi-Fi power save) drives the real bookkeeping.

## Who is watching, display ids, and a session the server ended

- `src/presence.rs` + `src/server.rs` + `src/lib.rs`: `on_viewers_present(hook)` calls the embedding program when the first viewer socket opens and when the last one closes, however it closes. Only viewer sockets count, not recorders or HTTP callers. Ghostex keeps the display on while somebody watches with it (`apps/screen-helper/src/main.rs`).
- `src/mac/mod.rs` + `src/help.rs`: `--display=id:<ID>` always names a display by its id. A bare number is still an index first and an id otherwise, so a viewer's id 1 on a Mac with displays 1, 5, 6 and 302 opened display 5; Ghostex now sends ids with the prefix. A display that is gone gives the main one, as before.
- `web/src/worker.ts` + `web/src/client/{main,host}.ts` + `web/src/protocol.ts`: a socket closed with a code from 4000 to 4999 (RFC 6455's application codes; Ghostex's proxy sends 4001 when a viewer's session ended there) is not reconnected. The page shows "Screen sharing ended" and the host's `state` message carries `ended: true`.

## H.265 and Apple's encoder

- `src/mac/vt_encoder.rs`: H.264 and H.265 through Apple's VideoToolbox (low-latency rate control, no reordering, parameter sets in every keyframe). `--encoder` chooses as for NVIDIA cards.
- `src/codec_policy.rs`: H.265 is used only while a hardware encoder runs, nobody records, and every viewer that watches has said it decodes it. Otherwise it is H.264, changed on the running stream with a keyframe and not back within 1.5 s. A viewer that says nothing gets H.264, so older ones keep working.
- Viewer messages: `co,…` (what it decodes, `co,hevc,…`) and `px,<pixels>` (the largest picture its decoder keeps up with; the smallest wish of those who watch counts, and Linux on X11 ignores it).
- `src/video.rs`: a hardware encoder that fails is opened again with the same codec, and after three failures in a row (a graphics card: after the first) x264 takes over. Before, a failed Apple encoder left the picture frozen for everyone. A keyframe the encoder left out is asked for again.
- `web/src/worker.ts`: the page decodes in hardware first, then with no preference. When both fail it says "This device couldn't play the screen video" and the host gets `decoderError` (`codec`, `message`, `displayText`).

## An old picture takes no input

- `web/src/worker.ts`: input pauses while the last picture is older than 2 s although a newer one is due, a frame has waited 2 s for the decoder, or the round trip is 1.5 s or more, and starts again with a fresh picture. A click on a picture that is no longer true would hit something else. At a pause the page sends `r`, so nothing stays held on the computer; typing, clicks and new microphone presses are dropped, never sent late. Asking for a picture, codec news and stopping the microphone still go through.
- `web/src/client/{main,keyboard}.ts`: modifiers the person still holds are pressed again when input is back.
- `web/src/worker.ts`: `hb` every second is a sign of life, so an embedding server that lets go of held input when a viewer falls silent judges the viewer and not the round trip.
- `src/{hub,server,video}.rs`: a viewer that has gone silent no longer holds the picture back for the others (`Client::stalled`); its first message brings it back with a keyframe. A recording is no viewer (`Client::recorder`): its state never counts as a slow link.

## Held input when the helper ends

- `let_go_and_leave()` in `src/lib.rs`: lets go of every held key and mouse button, then ends the program. SIGTERM uses it, and so does Ghostex's helper when gxserver closes its stdin.
- `src/linux/portal.rs`: on GNOME and KDE Wayland "release all", a source change and the end now let go of held keys and buttons. Before they did nothing there.

## View only

Ghostex has no View only for people any more. The page's own command and notices for it are gone; `--read-only` stays for programs that only look, and so does `readOnly` in `hello`. The page still obeys `viewOnly` from desktop apps up to 14.1.0 and ignores access messages it no longer knows.

## A desktop whose picture format can't be read

- `src/linux/wlroots.rs`: the error for a compositor that offers only formats the capture can't read (Sway drawing with OpenGL on an NVIDIA card hands over a 24-bit picture) names the formats it offered.

## One clipboard, and the viewer's own modifier keys

- `src/linux/clipboard.rs` (new): the clipboard of Hyprland, Sway and KDE through `zwlr_data_control_manager_v1` or `ext_data_control_manager_v1`, without window focus. `src/linux/portal_clipboard.rs` (new): GNOME's, through `org.freedesktop.portal.Clipboard` on the screen's own session. A copy that is too large is not sent cut off.
- A password manager's copy stays on the desktop: `x-kde-passwordManagerHint` on Linux, the nspasteboard.org types on macOS, `ExcludeClipboardContentFromMonitorProcessing` and `CanUploadToCloudClipboard` on Windows.
- Formatted text: `cf,{"text","html"}` from a viewer, `html` in a `clip` to it, `clipHtml` in `hello`. macOS turns RTF into HTML; Windows wraps it as `HTML Format`.
- `web/src/client/host.ts`: `clipboardHost` (the app around the page has the clipboard, and whether it is shared), `clipboardPicture`, `keyMap` (what the viewer's modifiers are here) and `systemKey` (a shortcut the viewer's system would have acted on). `sendCopy` in `web/src/worker.ts` reaches the desktop while the page is covered.
- `web/src/client/keyboard.ts`: AltGr and a Mac's right Option send only the character they type. Command+Shift+Z is Z, not z.
- `src/linux/keysym.rs`, `src/linux/wlroots.rs`: characters outside the US keymap get a key of their own, added to the virtual keyboard's keymap when they first come.
