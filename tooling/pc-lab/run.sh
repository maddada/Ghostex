#!/usr/bin/env bash
# Runs pc_lab.py in namespaces of its own (Linux, no root). Its help: tooling/pc-lab/run.sh --help
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
app=/opt/ghostex out= keep= args=()
while [ $# -gt 0 ]; do
	case "$1" in
	--app) app="$(realpath "$2")"; shift ;;
	--out) mkdir -p "$(dirname "$2")"; : >"$2"; out="$(realpath "$2")"; shift ;;
	--keep) mkdir -p "$2"; keep="$(realpath "$2")"; shift ;;
	--list) grep -A1 '^def case_' "$here/pc_lab.py" | sed -n 's/^def case_\([a-z_]*\).*/\1:/p; s/^ *"""\(.*\)"""/  \1/p'; exit ;;
	-h | --help) exec python3 "$here/pc_lab.py" --help ;;
	*) args+=("$1") ;;
	esac
	shift
done
[ -n "$out" ] || { echo "--out <file.json> says where the numbers go" >&2; exit 2; }
[ -x "$app/Ghostex" ] && [ -x "$app/gxserver/bin/gxserver" ] || { echo "$app is not a built app" >&2; exit 2; }

export PC_LAB_HOME="$HOME" PC_LAB_UID="$(id -u)" PC_LAB_USER="$(id -un)"
# Everything in here ends with this command: its first process takes the whole process namespace down.
# What the lab needs from outside is put in place first; then /run, and with it every socket of
# the real session, is gone, and the app folder can't be written to.
exec unshare -Urmnpf --mount-proc --kill-child --forward-signals --propagation private bash -euc '
	here="$1" app="$2" out="$3" keep="$4"; shift 4
	mkdir -p /tmp/.pc-lab-$$ && hold=/tmp/.pc-lab-$$
	mount -t tmpfs t "$hold"
	mkdir "$hold/tool" "$hold/app" "$hold/out" "$hold/keep"
	mount --bind "$here" "$hold/tool"
	mount --bind "$app" "$hold/app"
	mount --bind "$(dirname "$out")" "$hold/out"
	[ -z "$keep" ] || mount --bind "$keep" "$hold/keep"
	mount -t tmpfs t /run
	mkdir -p /run/lab /run/tool /run/out /run/keep
	mount --move "$hold/tool" /run/tool
	mount --move "$hold/out" /run/out
	[ -z "$keep" ] || mount --move "$hold/keep" /run/keep
	[ -d /opt/ghostex ] || { echo "This computer needs a folder /opt/ghostex to put the app at" >&2; exit 2; }
	mount --move "$hold/app" /opt/ghostex
	mount -o remount,bind,ro /opt/ghostex
	cd /run/lab
	exec python3 -I /run/tool/pc_lab.py --app "$app" --out "/run/out/$(basename "$out")" ${keep:+--keep /run/keep} "$@"
' pc-lab "$here" "$app" "$out" "$keep" "${args[@]}"
