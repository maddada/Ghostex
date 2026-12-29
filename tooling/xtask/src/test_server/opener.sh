#!/bin/sh
# Stands in for the programs that open a page, a folder or a notification (OPENERS in screen.rs) for
# a test server and everything started from its env.sh. It writes down what it was asked to open and
# opens nothing, except a web page on the test's own display (`test-server start --display`).
umask 077
name=${0##*/}
folder=$(cd "$(dirname "$0")/.." && pwd)

real() {
  IFS=:
  for directory in $PATH; do
    # Another test server's stand-ins can be on PATH too.
    if [ ! -e "$directory/ghostex-test-opener" ] && [ -x "$directory/$name" ]; then
      unset IFS
      exec "$directory/$name" "$@"
    fi
  done
  echo "$name: not found" >&2
  exit 127
}

page=
app=
for word; do
  case "$word" in
    http://* | https://*) page=$word ;;
    *://*) app= ; break ;;
    *.app | *.app/) app=$word ;;
  esac
done

case "$name" in
  # Only `gio open` opens something.
  gio) [ "$1" = open ] || real "$@" ;;
  # macOS starts a test copy of the app with it.
  open) [ -z "$app" ] || [ -n "$page" ] || real "$@" ;;
  notify-send | *-notification-send) page= ;;
esac

printf '%s\t%s\t%s\n' "$(date +%Y-%m-%dT%H:%M:%S)" "$name" "$(printf '%s ' "$@" | tr '\n' ' ')" >>"$folder/opened.log"

[ -n "$page" ] && [ -s "$folder/display" ] || exit 0
unset WAYLAND_DISPLAY WAYLAND_SOCKET
DISPLAY=$(cat "$folder/display")
export DISPLAY
for browser in chromium chromium-browser google-chrome-stable google-chrome; do
  command -v "$browser" >/dev/null || continue
  # A profile of its own: with the user's, the page would open in their running browser.
  "$browser" "--user-data-dir=$folder/browser" --no-first-run --no-default-browser-check \
    --password-store=basic --ozone-platform=x11 "$page" >/dev/null 2>&1 </dev/null &
  break
done
exit 0
