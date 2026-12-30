#!/usr/bin/env bash
# Runs a test command with user-folder and live-server environment variables dropped and
# HOME/USERPROFILE redirected to a fresh temporary directory removed on exit.
#
# CDXC:Build 2026-12-29 WHY:
# Second lock beside in-process path isolation (`packages/paths/src/test_isolation.rs`) so
# test runner scripts and CI jobs never expose host XDG/AppData/agent/Ghostex folders or a live
# Ghostex server session to tests. Existing toolchain homes (CARGO_HOME, RUSTUP_HOME, BUN_INSTALL)
# are preserved when present so cargo, rustup and bun keep finding their caches while tests run in
# an empty temporary HOME.
# SEE-ALSO: .cargo/config.toml, packages/paths/src/test_isolation.rs, tooling/test-env-guard.mjs, tooling/test-env-guard.test.mjs.
set -euo pipefail

if [ "$#" -lt 1 ]; then
  echo "Usage: $0 <command> [args...]" >&2
  exit 2
fi

orig_home="${HOME:-}"
if [ -n "$orig_home" ]; then
  if [ -z "${CARGO_HOME:-}" ] && [ -d "$orig_home/.cargo" ]; then
    export CARGO_HOME="$orig_home/.cargo"
  fi
  if [ -z "${RUSTUP_HOME:-}" ] && [ -d "$orig_home/.rustup" ]; then
    export RUSTUP_HOME="$orig_home/.rustup"
  fi
  if [ -z "${BUN_INSTALL:-}" ] && [ -d "$orig_home/.bun" ]; then
    export BUN_INSTALL="$orig_home/.bun"
  fi
fi

# If PATH puts mise shims ahead of real bun/node installs, resolve the active repo-pinned binaries
# (via `mise which`, then existing PATH `mise/installs/...` entries) before clearing MISE_DATA_DIR/HOME.
case ":${PATH:-}:" in
  */mise/shims:*)
    promoted=""
    for tool in bun node; do
      resolved=""
      if command -v mise >/dev/null 2>&1; then
        resolved="$(mise which "$tool" 2>/dev/null || true)"
      fi
      if [ -n "$resolved" ] && [ -x "$resolved" ]; then
        dir="$(dirname "$resolved")"
        case ":$promoted:" in
          *":$dir:"*) ;;
          *) promoted="${promoted:+$promoted:}$dir" ;;
        esac
      fi
    done
    IFS=:
    for entry in $PATH; do
      case "$entry" in
        */mise/installs/*)
          if [ -d "$entry" ]; then
            case ":$promoted:" in
              *":$entry:"*) ;;
              *) promoted="${promoted:+$promoted:}$entry" ;;
            esac
          fi
          ;;
      esac
    done
    unset IFS
    mise_data="${MISE_DATA_DIR:-${XDG_DATA_HOME:-${orig_home:+$orig_home/.local/share}}/mise}"
    for tool in bun node; do
      case ":$promoted:" in
        *"/mise/installs/$tool/"*) continue ;;
      esac
      ver_var="MISE_$(printf '%s' "$tool" | tr 'a-z' 'A-Z')_VERSION"
      pinned="${!ver_var:-}"
      if [ -n "$pinned" ] && [ -d "$mise_data/installs/$tool/$pinned/bin" ]; then
        promoted="${promoted:+$promoted:}$mise_data/installs/$tool/$pinned/bin"
      elif [ -d "$mise_data/installs/$tool/latest/bin" ]; then
        promoted="${promoted:+$promoted:}$mise_data/installs/$tool/latest/bin"
      elif [ -d "$mise_data/installs/$tool" ]; then
        best=""
        for candidate in "$mise_data/installs/$tool"/*/bin; do
          [ -d "$candidate" ] && best="$candidate"
        done
        if [ -n "$best" ]; then
          promoted="${promoted:+$promoted:}$best"
        fi
      fi
    done
    if [ -n "$promoted" ]; then
      export PATH="$promoted:$PATH"
    fi
    ;;
esac

tmp_base="${TMPDIR:-/tmp}"
tmp_base="${tmp_base%/}"
test_home="$(mktemp -d "$tmp_base/ghostex-clean-test-home.XXXXXX")"
trap 'rm -rf "$test_home"' EXIT HUP INT TERM

unset \
  XDG_DATA_HOME XDG_CONFIG_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR \
  APPDATA LOCALAPPDATA \
  GHOSTEX_HOME ghostex_SETTINGS_PATH GHOSTEX_GPUI_CEF_CACHE_DIR \
  GHOSTEX_COMPONENT_STORE_DIR GHOSTEX_ON_DEMAND_CACHE_DIR \
  GHOSTEX_AGENT_HOOK_STATE_DIR GHOSTEX_LIVE_PAGES_DIR GHOSTEX_TAILCAT_BIN \
  GHOSTEX_GXSERVER_AUTH_TOKEN_FILE GHOSTEX_GXSERVER_BASE_URL GHOSTEX_GXSERVER_DEV_PORT \
  GHOSTEX_SESSION_TOKEN GHOSTEX_SESSION_TOKEN_FILE \
  GHOSTEX_GLOBAL_SESSION_REF GHOSTEX_SESSION_ID \
  GHOSTEX_NATIVE_SESSION_ID GHOSTEX_SESSION_STATE_FILE \
  GHOSTEX_PROMPT_HANDSHAKE_DIR GHOSTEX_QUICK_COMPACT_DIR \
  CODEX_HOME CLAUDE_CONFIG_DIR CLAUDE_SECURESTORAGE_CONFIG_DIR CLAUDE_JOB_DIR \
  XSWAP_HOME T3CODE_HOME HERMES_HOME GROK_HOME COPILOT_HOME CURSOR_CONFIG_DIR \
  OPENCODE_CONFIG_DIR KIRO_HOME CODEBUDDY_CONFIG_DIR QODER_CONFIG_DIR \
  PI_CONFIG_DIR PI_CODING_AGENT_DIR VIBE_HOME AUTOHAND_HOME SARVAM_HOME \
  FREEBUFF_CONFIG_DIR DSH_HOME AMP_DATA_DIR AMP_CONFIG_DIR GOOSE_CONFIG_DIR \
  MUX_ROOT HEX_APPLICATION_SUPPORT_DIR GOOGLE_WORKSPACE_CLI_CONFIG_DIR \
  ZMX_DIR ZMX_ROOT ZDOTDIR MISE_DATA_DIR ASDF_DATA_DIR ASDF_DIR \
  UV_TOOL_DIR VOXL_TLS_DIR

export HOME="$test_home"
export USERPROFILE="$test_home"

"$@"
