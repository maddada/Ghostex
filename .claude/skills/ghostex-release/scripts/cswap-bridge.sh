#!/bin/bash
# Lets a throwaway test server (`cargo xtask test-server`) start Claude on ONE of the user's
# saved Claude Swap (cswap) accounts, for the release smoke only (user decision 2026-12-08,
# Q916: "for smoke i think u can use the logins i have in cswap already"). See smoke-test.md,
# "Claude on a saved cswap account".
#
#   cswap-bridge.sh install auto      put the bridge into the test server's bin folder and pick
#                                     the account the way Ghostex would (see `pick`); prints it
#   cswap-bridge.sh install <N>       the same for account N
#   cswap-bridge.sh pick              (bridge installed) the test server's own default Claude
#                                     account when it is ready and not cswap's default login,
#                                     else the ready one with the most room left
#   cswap-bridge.sh remove            take it out again (test-server remove deletes it too)
#   cswap-bridge.sh check <N>         after clean-up: the account still lists as usable
#
# Run from a shell that sourced the test server's env.sh (install/remove refuse anything else).
#
# How it keeps the user's logins safe:
# - Nothing is copied. The bridge is a `cswap` in front of the real one on the test server's
#   PATH. It runs the real cswap with the real HOME and XDG folders, so cswap works on its own
#   store exactly as when the user's Ghostex starts an account: the account's profile
#   (<store>/sessions/<N>-<email>, its CLAUDE_CONFIG_DIR) is the one copy of the login, and a
#   refresh Claude makes is written back there under Claude's and cswap's own locks. A copy in
#   the test HOME would fork the refresh token: the first refresh on either side spends the
#   grant the other still holds, and the user's account would stop at "Login expired".
# - Only `list`, `status`, `--version`, `help`, `run --help` and `run <N>` for the one account
#   picked pass. Everything that changes the store (switch, add, remove, disable, import, auto,
#   config set, upgrade, purge, run on another account, ...) is refused and logged, so the test
#   server's account features can't move the user's default login or touch another account.
# - gxserver's own reads of cswap's folder see only that account (write_swap_root below).
# - The default login (cswap's active account) is never picked: `cswap run` on it would start
#   plain claude on ~/.claude, the user's own login.
# - Claude itself runs with the test server's HOME and XDG folders again (the `claude` shim
#   below), so only CLAUDE_CONFIG_DIR leads to the real store; ~/.claude and ~/.claude.json of
#   the real HOME stay unread except what `--share-history` links (projects/, history.jsonl)
#   and cswap's shared settings.json link.

set -u

die() { printf 'cswap-bridge: %s\n' "$*" >&2; exit 2; }

REAL_HOME="$(getent passwd "$(id -u)" 2>/dev/null | cut -d: -f6)"
[ -n "$REAL_HOME" ] || REAL_HOME="$(cd ~"$(id -un)" 2>/dev/null && pwd)"
[ -d "$REAL_HOME" ] || die "can't find the real home folder"

# The real cswap: the first one on PATH outside the test server's bin folder.
real_cswap() {
  local dir bin_dir=""
  [ -n "${GHOSTEX_GXSERVER_BIN:-}" ] && bin_dir="$(dirname "$GHOSTEX_GXSERVER_BIN")"
  local IFS=:
  for dir in $PATH "$REAL_HOME/.local/bin"; do
    [ -n "$dir" ] && [ "$dir" != "$bin_dir" ] && [ -x "$dir/cswap" ] && { printf '%s\n' "$dir/cswap"; return 0; }
  done
  return 1
}

# The real cswap, with the real HOME and XDG folders (where its store and ~/.claude are).
cswap_real() {
  local bin; bin="$(real_cswap)" || die "cswap is not installed"
  env HOME="$REAL_HOME" XDG_CONFIG_HOME="$REAL_HOME/.config" XDG_DATA_HOME="$REAL_HOME/.local/share" \
    XDG_STATE_HOME="$REAL_HOME/.local/state" XDG_CACHE_HOME="$REAL_HOME/.cache" "$bin" "$@"
}

require_test_server() {
  # Proven on Linux only (2026-12-08). On macOS cswap keeps its store in ~/.claude-swap-backup and
  # Claude its login in the Keychain under a name made from CLAUDE_CONFIG_DIR; untried there.
  [ "$(uname -s)" = Linux ] || die "Linux only so far (see smoke-test.md, \"Claude on a saved cswap account\")"
  [ "${GHOSTEX_OWNER_KEYS_STORE:-}" = file ] || die "source a test server's env.sh first (no GHOSTEX_OWNER_KEYS_STORE=file)"
  case "${GHOSTEX_HOME:-}" in /tmp/gxts-*) ;; *) die "GHOSTEX_HOME is not a test server's (/tmp/gxts-*): ${GHOSTEX_HOME:-unset}" ;; esac
  [ "$HOME" != "$REAL_HOME" ] || die "this test server runs with the real HOME (--real-home): refused"
  case "$HOME" in "$GHOSTEX_HOME"/*) ;; *) die "HOME is not inside the test server's GHOSTEX_HOME" ;; esac
  [ -n "${GHOSTEX_GXSERVER_BIN:-}" ] || die "no GHOSTEX_GXSERVER_BIN"
  BIN_DIR="$(dirname "$GHOSTEX_GXSERVER_BIN")"
  case "$BIN_DIR" in */test-servers/*/gxserver/bin) ;; *) die "not a test server's bin folder: $BIN_DIR" ;; esac
}

cmd_pick() {
  command -v jq >/dev/null || die "jq is not on PATH"
  require_test_server
  local active accounts
  active="$(cswap_real list --json 2>/dev/null | jq -r '.activeAccountNumber // empty')"
  # The test server's own reading through the bridge: the states and default Settings > Accounts
  # shows (ready, limitReached, needsSignIn, disabled), so this is the account Ghostex would use.
  # gxserver remembers a program lookup for 5 s, so the bridge a moment old may not be seen yet.
  local tries=0
  while :; do
    accounts="$(ghostex accounts --refresh --json 2>/dev/null)" || die "ghostex accounts --json failed on the test server"
    printf '%s' "$accounts" | jq -e '[.accounts[]? | select(.provider == "claude")] | length > 0' >/dev/null && break
    tries=$((tries + 1)); [ $tries -ge 5 ] && break
    sleep 3
  done
  printf '%s' "$accounts" | jq -r --arg active "$active" '
    [.accounts[] | select(.provider == "claude" and .state == "ready"
       and ((.limitReached // []) | length) == 0 and (.loginExpired | not) and (.userDisabled | not)
       and ((.number | tostring) != $active))
     | {number: (.number | tostring), email, default: (.default == true),
        worst: ([.usage[]?.usedPercent?] | map(select(type == "number")) | max // 0)}]
    | (map(select(.default)) + sort_by(.worst, (.number | tonumber))) | first
    | if . == null then empty else "\(.number) \(.email)\(if .default then " (Ghostex default)" else "" end)" end'
}

cmd_install() {
  local slot="${1:-}"
  case "$slot" in auto) ;; ''|*[!0-9]*) die "install auto|<account number>" ;; esac
  require_test_server
  if [ "$slot" = auto ]; then
    write_bridge ""   # list only, so the test server can read the accounts
    local picked; picked="$(cmd_pick)"
    [ -n "$picked" ] || { cmd_remove >/dev/null; die "no saved Claude account is ready (all at a limit, signed out, or only the default login)"; }
    echo "picked account $picked"
    slot="${picked%% *}"
  fi
  local active
  active="$(cswap_real list --json 2>/dev/null | jq -r '.activeAccountNumber // empty')"
  [ "$slot" != "$active" ] || die "account $slot is the default login; pick another (cswap-bridge.sh pick)"
  write_bridge "$slot"
  echo "cswap bridge installed for account $slot in $BIN_DIR (log: $GHOSTEX_HOME/cswap-bridge.log)"
}

write_bridge() { # write_bridge <slot or "" for list only>
  local slot="$1"
  local cswap_bin claude_bin shim_dir="$BIN_DIR/cswap-bridge-claude" log="$GHOSTEX_HOME/cswap-bridge.log"
  cswap_bin="$(real_cswap)" || die "cswap is not installed"
  # Claude as the test server finds it (its PATH, without the bin folder and the shim).
  claude_bin="$(PATH="${PATH//$BIN_DIR:/}" command -v claude)" || die "claude is not on the test server's PATH"
  mkdir -p "$shim_dir"
  q() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
  cat > "$shim_dir/claude" <<EOF
#!/bin/sh
# cswap-bridge: Claude runs with the test server's HOME and XDG folders again; only
# CLAUDE_CONFIG_DIR (set by cswap) names the account's profile in the real store.
export HOME=$(q "$HOME") XDG_CONFIG_HOME=$(q "$XDG_CONFIG_HOME") XDG_DATA_HOME=$(q "$XDG_DATA_HOME")
export XDG_STATE_HOME=$(q "$XDG_STATE_HOME") XDG_CACHE_HOME=$(q "$XDG_CACHE_HOME")
export PATH="\${CSWAP_BRIDGE_PATH:-\$PATH}"; unset CSWAP_BRIDGE_PATH
# Marks everything this Claude starts, so \`cswap-bridge.sh remove\` can end it all.
export CSWAP_BRIDGE_MARK=$(q "$GHOSTEX_HOME")
# No MCP servers: the account's own (PostHog and the like) opened sign-in pages in the user's
# browser during the 12.15.0 smoke and outlived the test server. Plugins' and claude.ai's too.
export ENABLE_CLAUDEAI_MCP_SERVERS=false
printf '%s claude CLAUDE_CONFIG_DIR=%s\n' "\$(date '+%FT%T')" "\${CLAUDE_CONFIG_DIR:-<unset: refused>}" >> $(q "$log")
# Never the default login: cswap's fast path for the default account unsets CLAUDE_CONFIG_DIR.
[ -n "\${CLAUDE_CONFIG_DIR:-}" ] || { echo "cswap-bridge: no account profile; refused" >&2; exit 3; }
# Subcommands (cswap's \`auth status\` check, mcp, update, ...) take no session flags.
case "\${1:-}" in
  auth|mcp|update|install|doctor|config|plugin|setup-token|migrate-installer|--version|-v|--help|-h) exec $(q "$claude_bin") "\$@" ;;
esac
exec $(q "$claude_bin") --strict-mcp-config --mcp-config '{"mcpServers":{}}' "\$@"
EOF
  cat > "$BIN_DIR/cswap" <<EOF
#!/bin/sh
# cswap-bridge (release smoke only): the real cswap on its real store, account $slot only.
log=$(q "$log")
printf '%s cswap %s\n' "\$(date '+%FT%T')" "\$*" >> "\$log"
case "\${1:-}" in
  list|status|--version|help|--help|-h) ;;
  run)
    # gxserver reads \`cswap run --help\` to learn whether --share-history is there.
    if [ "\${2:-}" = --help ]; then :
    elif [ -z $(q "$slot") ] || [ "\${2:-}" != $(q "$slot") ]; then
      echo "cswap-bridge: this test server may only start account $slot" >&2
      printf '%s REFUSED %s\n' "\$(date '+%FT%T')" "\$*" >> "\$log"; exit 3
    fi ;;
  *)
    echo "cswap-bridge: '\${1:-}' is not allowed on a test server" >&2
    printf '%s REFUSED %s\n' "\$(date '+%FT%T')" "\$*" >> "\$log"; exit 3 ;;
esac
export CSWAP_BRIDGE_PATH="\$PATH"
exec env HOME=$(q "$REAL_HOME") XDG_CONFIG_HOME=$(q "$REAL_HOME/.config") \\
  XDG_DATA_HOME=$(q "$REAL_HOME/.local/share") XDG_STATE_HOME=$(q "$REAL_HOME/.local/state") \\
  XDG_CACHE_HOME=$(q "$REAL_HOME/.cache") PATH=$(q "$shim_dir")":\$PATH" $(q "$cswap_bin") "\$@"
EOF
  chmod 755 "$BIN_DIR/cswap" "$shim_dir/claude"
  printf '%s\n' "$slot" > "$GHOSTEX_HOME/cswap-bridge.slot"
  [ -n "$slot" ] && write_swap_root "$slot"
  return 0
}

# gxserver reads cswap's folder itself, at $XDG_DATA_HOME/claude-swap (the test HOME's): the
# account's identity in sequence.json before it starts it (accounts/launch.rs validate_identity),
# and the account's profile in sessions/ to find its transcript and its live record
# (agent_transcripts.rs, session_chat_watchdog/claude_liveness.rs). It gets a folder of its own
# with only that: sequence.json cut down to the one account (names and ids, no login) and
# sessions/<N>-<email> linking to that account's real profile. Not the whole store: gxserver also
# writes folder trust and skill settings into every profile it finds there (agent_folder_trust,
# agent_skills_session), and the other accounts' profiles stay out of its reach.
write_swap_root() { # write_swap_root <slot>
  local slot="$1" real_root="$REAL_HOME/.local/share/claude-swap" root="$XDG_DATA_HOME/claude-swap"
  local profiles; profiles="$(cd "$real_root/sessions" 2>/dev/null && ls -d "$slot"-* 2>/dev/null)"
  [ "$(printf '%s\n' "$profiles" | grep -c .)" = 1 ] || die "account $slot has no single profile in $real_root/sessions (start it once in Ghostex first)"
  clear_swap_root
  mkdir -p "$root/sessions"
  jq --arg n "$slot" '{activeAccountNumber: null, lastUpdated, sequence: [($n | tonumber)],
      accounts: {($n): .accounts[$n]}}' "$real_root/sequence.json" > "$root/sequence.json" \
    || die "could not read $real_root/sequence.json"
  ln -s "$real_root/sessions/$profiles" "$root/sessions/$profiles"
  printf '%s\n' "$profiles" > "$root/.cswap-bridge"
}

# Takes the folder apart by name: the link is removed as a link, never followed.
clear_swap_root() {
  local root="$XDG_DATA_HOME/claude-swap" entry
  [ -d "$root" ] || return 0
  [ -f "$root/.cswap-bridge" ] || [ ! -e "$root/sequence.json" ] || die "$root is not the bridge's folder; left alone"
  for entry in "$root"/sessions/*; do [ -L "$entry" ] && rm -f "$entry"; done
  rmdir "$root/sessions" 2>/dev/null
  rm -f "$root/sequence.json" "$root/.cswap-bridge"
  rmdir "$root" 2>/dev/null
  return 0
}

# Ends every process the bridge's Claude started (it and whatever it spawned, daemonized or not),
# found by the CSWAP_BRIDGE_MARK the shim exports. Matched by that exact value, never by name.
end_marked() {
  local mark="CSWAP_BRIDGE_MARK=$GHOSTEX_HOME" pids="" pid f round
  for round in 1 2; do
    pids=""
    for f in /proc/[0-9]*/environ; do
      pid="${f#/proc/}"; pid="${pid%/environ}"
      [ "$pid" = "$$" ] && continue
      { tr '\0' '\n' < "$f"; } 2>/dev/null | grep -qxF "$mark" && pids="$pids $pid"
    done
    [ -n "$pids" ] || return 0
    if [ $round = 1 ]; then echo "ending bridge processes:$pids"; kill $pids 2>/dev/null; sleep 2
    else kill -9 $pids 2>/dev/null; fi
  done
}

cmd_remove() {
  require_test_server
  end_marked
  rm -f "$BIN_DIR/cswap" "$BIN_DIR/cswap-bridge-claude/claude" "$GHOSTEX_HOME/cswap-bridge.slot"
  rmdir "$BIN_DIR/cswap-bridge-claude" 2>/dev/null
  clear_swap_root
  echo "cswap bridge removed from $BIN_DIR"
}

cmd_check() {
  local slot="${1:-}"
  case "$slot" in ''|*[!0-9]*) die "check <account number>" ;; esac
  cswap_real list --json 2>/dev/null | jq -r --argjson n "$slot" '
    .accounts[] | select(.number == $n)
    | "account \(.number) \(.email): usageStatus \(.usageStatus), login expires \(.loginExpiresAt // "?")"'
}

sub="${1:-}"; shift || true
case "$sub" in
  pick) cmd_pick ;;
  install) cmd_install "$@" ;;
  remove) cmd_remove ;;
  check) cmd_check "$@" ;;
  *) awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"; exit 2 ;;
esac
