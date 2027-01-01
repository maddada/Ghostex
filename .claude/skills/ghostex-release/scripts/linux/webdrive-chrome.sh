#!/usr/bin/env bash
# Start (or stop) the persistent headless Chromium webdrive.mjs drives.
# WEBDRIVE_GL=swiftshader (default): WebGL2 on SwiftShader (WebGPU loses its device there).
# WEBDRIVE_GL=hw: the real GPU through ANGLE/Vulkan, WebGPU on.
#   webdrive-chrome.sh start <url> [WxH] | stop
set -euo pipefail
PROFILE="${WEBDRIVE_PROFILE:-$HOME/.local/share/agent-work/Ghostex/smoke/chrome-profile}"
# The smoke runs this script from a copy outside a checkout: then the computer's own test-slot is used.
test_slot="$(git -C "$(dirname "$0")" rev-parse --show-toplevel 2>/dev/null || true)/tooling/test-slot"
[ -x "$test_slot" ] || test_slot="$HOME/.local/share/agent-work/Ghostex/test-slot"

clean_singleton_socket_dir() {
  local link="$PROFILE/SingletonSocket"
  [ -L "$link" ] || return 0
  local target dir parent name tmp_canon parent_canon target_canon line seen_header=0
  target="$(readlink "$link" 2>/dev/null || true)"
  [[ "$target" == /* ]] || return 0
  dir="$(dirname "$target")"
  parent="$(dirname "$dir")"
  name="$(basename "$dir")"
  case "$name" in
    org.chromium.*|com.google.Chrome.*) ;;
    *) return 0 ;;
  esac
  tmp_canon="$(realpath "${TMPDIR:-/tmp}" 2>/dev/null || true)"
  parent_canon="$(realpath "$parent" 2>/dev/null || true)"
  [ -n "$tmp_canon" ] && [ "$parent_canon" = "$tmp_canon" ] || return 0
  [ -d "$dir" ] && [ ! -L "$dir" ] && [ -O "$dir" ] || return 0
  [ -r /proc/net/unix ] || return 0
  target_canon="$parent_canon/$name/$(basename "$target")"
  while IFS= read -r line || [ -n "$line" ]; do
    seen_header=1
    case "$line" in
      *" $target"|*$'\t'"$target"|*" $target_canon"|*$'\t'"$target_canon") return 0 ;;
    esac
  done < /proc/net/unix || return 0
  [ "$seen_header" -eq 1 ] || return 0
  rm -rf "$dir"
}

case "${1:-}" in
  start) if [ "${WEBDRIVE_GL:-swiftshader}" = hw ]; then GL_FLAGS="--enable-unsafe-webgpu --enable-features=Vulkan --use-angle=vulkan --ignore-gpu-blocklist"
    else GL_FLAGS="--disable-features=WebGPU --use-angle=swiftshader --enable-unsafe-swiftshader"; fi
    clean_singleton_socket_dir
    rm -rf "$PROFILE"; mkdir -p "$PROFILE"; size="${3:-1440x900}"
    [ -x "$test_slot" ] || { echo "No test-slot at $test_slot: copy tooling/test-slot and tooling/agent-run.sh there" >&2; exit 1; }
    # test-slot waits until another browser fits, then execs Chromium: $! is Chromium's own pid.
    nohup "$test_slot" browser chromium --headless=new --remote-debugging-port=0 --user-data-dir="$PROFILE" --window-size="${size/x/,}" \
      $GL_FLAGS --use-mock-keychain --password-store=basic --disable-extensions --disable-component-update --no-first-run --no-default-browser-check \
      --disable-background-timer-throttling --disable-renderer-backgrounding "$2" > "$PROFILE.log" 2>&1 &
    pid=$!; echo "$pid" > "$PROFILE.pid"
    while ps -o args= -ww -p "$pid" | grep -qF "$test_slot browser"; do sleep 0.5; done
    for _ in $(seq 1 150); do [ -s "$PROFILE/DevToolsActivePort" ] && break; kill -0 "$pid" 2>/dev/null || break; sleep 0.2; done
    [ -s "$PROFILE/DevToolsActivePort" ] || { kill "$pid" 2>/dev/null || true; echo "Chromium did not start, see $PROFILE.log" >&2; exit 1; }
    echo "chromium pid $(cat "$PROFILE.pid") devtools port $(head -1 "$PROFILE/DevToolsActivePort")" ;;
  stop)
    if [ -f "$PROFILE.pid" ]; then
      pid="$(cat "$PROFILE.pid")"
      kill "$pid" 2>/dev/null || true
      for _ in $(seq 1 15); do kill -0 "$pid" 2>/dev/null || break; sleep 0.2; done
    fi
    rm -f "$PROFILE.pid"
    clean_singleton_socket_dir
    rm -rf "$PROFILE"
    echo stopped ;;
  *) echo "usage: $0 start <url> [WxH] | stop"; exit 2 ;;
esac
