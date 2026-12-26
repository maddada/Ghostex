#!/usr/bin/env bash
# Runs a command so that it never slows down the computer's own apps: at low priority and, on a Linux computer that has
# set up ghostex-agent-work.slice for its systemd user manager, inside the CPU and memory limits all agent work there shares.
# Same pid, output and exit code as the bare command. On macOS and Windows it only runs the command.
# Usage: agent-run.sh [--cores <n>] [--memory <GB>] <command> [args...]
#   --cores, --memory: a limit of its own for this command inside the shared ones (tooling/test-slot sets them).
#
# CDXC:Build 2026-12-26 WHY: nice alone does not keep test copies, emulators and builds out of the way of the user's Ghostex. It only counts inside one control group, and each start of the app gets its own, so a niced build in an older session's group weighs as much as the live gxserver. The slice is the computer's own setup (its unit file holds the cap), so nothing is created where it is missing.
own=()
while [ $# -gt 1 ]; do
  case "$1" in
    --cores) own+=(-p "CPUQuota=$2""00%"); shift 2 ;;
    --memory) own+=(-p "MemoryHigh=$2""G"); shift 2 ;;
    *) break ;;
  esac
done
[ $# -gt 0 ] || { echo "Usage: agent-run.sh [--cores <n>] [--memory <GB>] <command> [args...]" >&2; exit 2; }
[ "$(uname -s)" = Linux ] || exec "$@"
# These end by opening the user's own app, which would inherit the low priority and could never get rid of it.
case " $* " in
  *" --build-only "* | *" --isolated"* | *" --dry-run "*) ;;
  *" xtask start "* | *" xtask rebuild "* | *" xtask remote-start "* | *"arch-app-build install "*) exec "$@" ;;
esac
low=()
add=$((15 - $(nice)))
[ "$add" -le 0 ] || low=(nice -n "$add")
command -v ionice >/dev/null && low+=(ionice -c 3)
# If the computer runs out of memory, the kernel ends this work before the user's Ghostex, whose score is 0.
{ [ "$(cat /proc/self/oom_score_adj)" -ge 500 ] || echo 500 >/proc/self/oom_score_adj; } 2>/dev/null
slice=ghostex-agent-work.slice
[ ${#own[@]} -eq 0 ] && grep -q "/$slice/" /proc/self/cgroup 2>/dev/null && exec "${low[@]}" "$@"
# systemd-run would otherwise expand $VAR and $$ in the command itself (the option needs systemd 254).
run=(systemd-run --user --scope --quiet --collect --expand-environment=no "--slice=$slice" "${own[@]}")
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
if [ -n "$(systemctl --user show -P FragmentPath "$slice" 2>/dev/null)" ] && "${run[@]}" -- true 2>/dev/null; then
  # systemd names a scope after the pid, which a wrapper inside a wrapper shares: without a name of its own the second fails.
  exec "${run[@]}" "--unit=agent-work-$$-$(date +%s%N)" -- "${low[@]}" "$@"
fi
exec "${low[@]}" "$@"
