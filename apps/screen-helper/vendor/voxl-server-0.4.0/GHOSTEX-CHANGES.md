# Ghostex changes to voxl-server 0.4.0

This is the published voxl-server 0.4.0 crate (MIT, https://github.com/tembo/voxl), with the changes below
for Ghostex's remote screen helper. They are meant to go upstream; drop this copy once a release has them.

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
- `--roomy-motion-framerate=N` (default: the same as `--motion-framerate`) is the limit while the
  connection has room to spare: the bitrate target has climbed past 10 Mbit/s, or 60 frames of the
  size the last big ones had fit under it, and nothing was congested for two seconds
  (`RateCtl::roomy` in `src/video.rs`).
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

## Encoding on an NVIDIA card (Linux, and Windows when asked)

- `src/nvenc/nvenc_shim.c`: H.264 through NVENC, with the calls `src/encoder.rs` makes to x264. The
  driver's `libcuda.so.1` and `libnvidia-encode.so.1` are opened at run time, so the helper needs
  neither to build nor to start. `nvEncodeAPI.h` is NVIDIA's MIT-licensed header from
  FFmpeg/nv-codec-headers n11.1.5.3 (driver 470 or newer).
- `--encoder=auto` (the default) uses the card and falls back to x264 when it can't open (no NVIDIA
  card, its memory is full, a picture wider than 4096) or stops in the middle of a stream.
  `--encoder=software` always uses x264, and so does a picture split into stripes.
- Windows builds have the same encoder (`nvcuda.dll`, `nvEncodeAPI64.dll`), used only with
  `--encoder=hardware`: nobody has run it on a Windows computer yet.
- `leave()` in `src/lib.rs` ends the helper without the libraries' exit handlers: NVIDIA's never
  returns while the encoder is open.
- The card has no CRF, so `--crf` and the paint-over CRF are the lowest QP it may use.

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
- `src/video.rs`: on this route the bitrate stops growing above 5% lost packets and falls above 10%.
  Fewer are only repaired.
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
