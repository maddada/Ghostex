# Ghostex Microphone (`GhostexMicrophone.driver`)

Minimal, MIT-licensed macOS CoreAudio `AudioServerPlugIn` virtual microphone for Ghostex Remote screen.

## Design

Inside `coreaudiod`, the plug-in publishes two 48 kHz mono float32 devices sharing one mach host-time clock domain (`'GXMC'`):

1. **Ghostex Microphone** (`com.madda.ghostex.microphone`) — visible input-only microphone (`kAudioDevicePropertyIsHidden = 0`). Apps (dictation, voice assistants, calls) select this device as a normal microphone.
2. **Ghostex Microphone (Internal Sink)** (`com.madda.ghostex.microphone.sink`) — hidden output-only sink (`kAudioDevicePropertyIsHidden = 1`). Because it is hidden, macOS never shows a fake speaker in System Settings -> Sound -> Output or Control Center. `ghostex-screen` resolves it by UID via `kAudioHardwarePropertyTranslateUIDToDevice` and drives it directly with a 256-frame (~5.3 ms) CoreAudio HAL `AudioDeviceIOProc`.

The hidden sink is published when the plug-in loads; the visible microphone arrives 3 s later (`GHOSTEX_MIC_ARRIVAL_DELAY_MS`), announced on the plug-in object the way a plugged-in device is. Every install, update and Restart sound restarts `coreaudiod`, and apps that were running across that restart (ScreenCaptureKit's `replayd`, which opens the microphone for apps such as Skydive, and each app's own AVFoundation device list) learn only devices that arrive after it, so a microphone present from the first moment stayed invisible to them until they restarted.

`ring.c` implements the lock-free, allocation-free single-producer / multi-consumer timestamped ring buffer with per-client fade-out and underrun self-healing. `driver.c` implements the CoreAudio `AudioServerPlugIn` interface and property tables.

## Build, versioning, and unprivileged verification

`build.sh` reads the driver's own version from `VERSION` (independent of the Ghostex app version so routine app updates never prompt for an administrator password), checks that the shipped driver sources still match `SOURCE_SHA256`, compiles `driver.c` + `ring.c`, and runs `test_driver.c` automatically whenever the host architecture is included:

```bash
./build.sh --out /tmp/GhostexMicrophone.driver --arch universal
```

Whenever any shipped driver source (`GhostexMicrophoneDriver.h`, `ring.h`, `ring.c`, `driver.c`, `Info.plist.in`, `LICENSE`, or `build.sh`) changes, `build.sh` refuses to build until `VERSION` is raised and `SOURCE_SHA256` is updated with:

```bash
apps/desktop/native/macos/ghostex-microphone/build.sh --record-version <new-version>
```

## Packaging and installation

`apps/desktop/scripts/build-macos-app.sh` builds and stages `GhostexMicrophone.driver` at `Ghostex.app/Contents/Resources/GhostexMicrophone.driver`, and `apps/desktop/scripts/codesign-gpui-app.sh` signs it inside-out with hardened runtime and a secure timestamp (no special entitlements required).

On user action, `gxserver` (`server/src/remote_screen/mic/`) installs or removes `/Library/Audio/Plug-Ins/HAL/GhostexMicrophone.driver` with one standard administrator prompt and reloads `coreaudiod`.
