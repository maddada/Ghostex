#!/usr/bin/env bash
# The part of `ghostex cloud run` that works on the box (server/src/cloud_boxes/runs/ calls it).
# It lives in the folder it uses: work/ holds the project, jobs/<id>/ one command each, in/ and out/
# files on their way.
set -u
B=$(cd "$(dirname "$0")" && pwd)
W=$B/work
J=$B/jobs
have() { command -v "$1" >/dev/null 2>&1; }

# setup <swap|->
setup() {
  mkdir -p "$W" "$J" "$B/in" "$B/out"
  have git || { sudo -n apt-get update -qq; sudo -n apt-get install -y -qq git; } >/dev/null 2>&1
  # Builds that need a little more than the box has slow down instead of being ended.
  if [ "$1" = swap ] && [ -z "$(tail -n +2 /proc/swaps)" ] && [ "$(free_mb)" -gt 24000 ]; then
    { sudo -n fallocate -l 8G "$B/swap" && sudo -n chmod 600 "$B/swap" && sudo -n mkswap -q "$B/swap" &&
      sudo -n swapon "$B/swap"; } >/dev/null 2>&1
  fi
  have git
}

free_mb() { df -Pm "$B" | awk 'NR==2 {print $4}'; }
ooms() { awk '$1 == "oom_kill" {print $2}' /proc/vmstat; }

repo() {
  mkdir -p "$W/$1" && cd "$W/$1" || exit 1
  [ -d .git ] || { git init -q . && git config gc.auto 0 && git config core.autocrlf false; }
}

# base <folder> <address> <commit>: gets a commit everyone can read, without any sign-in.
base() {
  repo "$1"
  if ! git cat-file -e "$3^{commit}" 2>/dev/null; then
    GIT_TERMINAL_PROMPT=0 GIT_ASKPASS=true timeout 240 git -c credential.helper= \
      fetch -q --depth 1 --no-tags "$2" "$3" >/dev/null 2>&1 || { echo no; return; }
  fi
  git remote add origin "$2" 2>/dev/null
  echo yes
}

# take <folder> <commit> <base|->: puts the files of a sent pack in place. Files git ignores (what
# earlier builds made) stay.
take() {
  repo "$1"
  if [ -e "$B/in/$2" ]; then
    git index-pack --fix-thin --stdin <"$B/in/$2" >/dev/null || exit 1
    rm -f "$B/in/$2"
  fi
  git -c core.hooksPath=/dev/null read-tree -u --reset "$2" || exit 1
  # The project's own commit when the box has it, so tools that ask git for the version get it.
  if [ "$3" = - ]; then git update-ref --no-deref HEAD "$2"; else git update-ref --no-deref HEAD "$3"; fi
  git clean -fdq
}

# start <job> <folder> <seconds> <command> <app|->: runs a command (in base64) on its own, so it goes
# on without a caller. An app is what `look` opens.
start() {
  local d=$J/$1
  [ -e "$d/pid" ] && return
  mkdir -p "$d"
  : >"$d/log"
  printf %s "$4" | base64 -d >"$d/cmd"
  [ "$5" = - ] || printf %s "$5" | base64 -d >"$d/app"
  setsid bash "$B/run.sh" job "$1" "$2" "$3" >/dev/null 2>&1 </dev/null &
  local n=0
  while [ ! -e "$d/pid" ] && [ $n -lt 100 ]; do sleep 0.05; n=$((n + 1)); done
  [ -e "$d/pid" ]
}

job() {
  local d=$J/$1 before rc why=ended began=$SECONDS
  echo $$ >"$d/pid"
  before=$(ooms)
  # Room to write the result when the disk is full.
  head -c 65536 /dev/zero >"$d/spare" 2>/dev/null
  export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$HOME/.bun/bin:$HOME/go/bin:$PATH" TERM=dumb
  export GHOSTEX_CLOUD_BOX=1
  unset AGENT37_MANAGED_TOKEN
  # git doesn't send a folder with no files in it.
  mkdir -p "$W/$2"
  if cd "$W/$2" 2>>"$d/log"; then
    timeout -k 10 "$3" bash "$d/cmd" >>"$d/log" 2>&1 </dev/null
    rc=$?
  else
    rc=1
  fi
  rm -f "$d/spare"
  # A command that worked has its result, whatever happened on the way.
  if [ "$rc" = 0 ]; then
    :
  elif [ "$(ooms)" != "$before" ]; then
    why=memory
  elif [ "$(free_mb)" -lt 300 ] || tail -c 20000 "$d/log" | grep -q 'No space left on device'; then
    why=disk
  elif [ $((SECONDS - began)) -ge "$3" ]; then
    # Not by its 124 alone: a command may end with that itself.
    why=late
  fi
  [ -e "$d/rc" ] || { echo "$rc $why" >"$d/rc.new" && mv "$d/rc.new" "$d/rc"; }
}

alive() { [ -e "$1/pid" ] && [ -d "/proc/$(cat "$1/pid")" ]; }

# follow <job> <offset> <seconds> <bytes>: waits for more of the log or the end. Prints the log's
# size, how the job is (`running`, `ended <code> <why>`, `gone`) and the next part in base64.
follow() {
  local d=$J/$1 until=$((SECONDS + $3)) state=running size
  # It never began here.
  [ -d "$d" ] || { echo "0 gone"; return; }
  while [ $SECONDS -lt $until ] && [ ! -e "$d/rc" ] && alive "$d"; do
    if [ "$(stat -c %s "$d/log")" -gt "$2" ]; then sleep 0.7; break; fi
    sleep 0.3
  done
  if ! alive "$d"; then state=gone; fi
  if [ -e "$d/rc" ]; then state="ended $(cat "$d/rc")"; fi
  size=$(stat -c %s "$d/log")
  echo "$size $state"
  tail -c "+$(($2 + 1))" "$d/log" | head -c "$4" | base64 -w0
}

# Every process of a session a job or an app started.
of_session() {
  sed 's/^\([0-9]*\) .*) [A-Za-z] [0-9-]* [0-9-]* \([0-9-]*\) .*/\1 \2/' /proc/[0-9]*/stat 2>/dev/null |
    awk -v s="$1" '$2 == s {print $1}'
}

end_session() {
  local pids
  pids=$(of_session "$1")
  [ -n "$pids" ] || return
  kill -TERM $pids 2>/dev/null
  sleep 1
  pids=$(of_session "$1")
  [ -z "$pids" ] || kill -KILL $pids 2>/dev/null
}

stop() {
  local d=$J/$1
  # The result first: a caller that looks while the processes end reads that it was stopped.
  [ -e "$d/rc" ] || echo "130 stopped" >"$d/rc"
  if alive "$d"; then end_session "$(cat "$d/pid")"; fi
}

# files <job> <folder> <path>...: packs what the caller wants back. Prints a `missing <path>` line
# for each that isn't there, then size and checksum.
files() {
  local out=$B/out/$1.tgz shots=$J/$1/shots list=() p
  cd "$W/$2" || exit 1
  shift 2
  for p in "$@"; do
    if [ -e "$p" ] || [ -L "$p" ]; then list+=("$p"); else echo "missing $p"; fi
  done
  local args=()
  [ ${#list[@]} -eq 0 ] || args+=(-C "$PWD" -- "${list[@]}")
  local packed
  if [ -d "$shots" ]; then
    tar -cf - -C "${shots%/*}" shots | gzip -1 >"$out"
    packed=("${PIPESTATUS[@]}")
  elif [ ${#list[@]} -gt 0 ]; then
    tar -cf - "${args[@]}" | gzip -3 >"$out"
    packed=("${PIPESTATUS[@]}")
  else
    echo "size 0 -"
    return
  fi
  # tar's 1: a file changed while it was read. Above that, one is missing or cut.
  if [ "${packed[0]}" -gt 1 ] || [ "${packed[1]}" != 0 ]; then
    echo "The box couldn't pack all of the files." >&2
    exit 1
  fi
  echo "size $(stat -c %s "$out") $(sha256sum "$out" | cut -d' ' -f1)"
}

# part <file> <offset> <bytes>
part() { tail -c "+$(($2 + 1))" "$1" | head -c "$3" | base64 -w0; }

# join <file> <checksum>: puts <file>.<n> parts together.
join() {
  cat "$1".[0-9]* >"$1.new" && rm -f "$1".[0-9]* && mv "$1.new" "$1" || exit 1
  [ "$(sha256sum "$1" | cut -d' ' -f1)" = "$2" ]
}

# Boxes have no screen: a private one, a window manager and a camera for it.
screen() {
  local need=()
  have Xvfb || need+=(xvfb)
  have openbox || have xfwm4 || need+=(openbox)
  have xdotool || need+=(xdotool)
  have scrot || need+=(scrot)
  if [ ${#need[@]} -gt 0 ]; then
    echo "Setting up a screen on the box (once)."
    { sudo -n apt-get update -qq; sudo -n apt-get install -y -qq --no-install-recommends "${need[@]}" \
      fonts-noto-core dbus-x11 libgl1-mesa-dri mesa-vulkan-drivers; } >"$B/screen.log" 2>&1 ||
      { echo "The box couldn't install a screen:"; tail -5 "$B/screen.log"; exit 1; }
  fi
  export DISPLAY=:77 LIBGL_ALWAYS_SOFTWARE=1
  if [ "$(cat "$B/screen.size" 2>/dev/null)" != "$1" ] || ! xdotool getdisplaygeometry >/dev/null 2>&1; then
    [ ! -e "$B/screen.pid" ] || end_session "$(cat "$B/screen.pid")"
    rm -f /tmp/.X77-lock /tmp/.X11-unix/X77
    setsid bash -c "echo \$\$ >'$B/screen.pid'; Xvfb :77 -screen 0 ${1}x24 -nolisten tcp & sleep 1
      \$(command -v openbox || command -v xfwm4) & wait" >/dev/null 2>&1 </dev/null &
    local n=0
    until xdotool getdisplaygeometry >/dev/null 2>&1 || [ $n -gt 60 ]; do sleep 0.2; n=$((n + 1)); done
    sleep 1.5
    echo "$1" >"$B/screen.size"
  fi
}

picture() { scrot -o -p "$1" 2>/dev/null; }
seen() { picture "$B/now.png"; sha256sum "$B/now.png" | cut -d' ' -f1; }

# Waits until the screen stops changing, at most $1 seconds.
settle() {
  local until=$((SECONDS + $1)) last now
  last=$(seen)
  while [ $SECONDS -lt $until ]; do
    sleep 0.6
    now=$(seen)
    [ "$now" = "$last" ] && return
    last=$now
  done
}

browser() {
  local b
  for b in google-chrome-stable google-chrome chromium chromium-browser; do
    if have $b && ! { head -c 200 "$(command -v $b)" | grep -q snap; }; then echo $b; return; fi
  done
  { sudo -n apt-get update -qq; sudo -n apt-get install -y -qq --no-install-recommends chromium; } >"$B/screen.log" 2>&1
  ! have chromium || echo chromium
}

# look <job> <size> <seconds> <address|-> <step>...: opens jobs/<job>/app (when there is one) and the
# address on the box's screen, does the steps in order and takes the pictures.
look() {
  local d=$J/$1 size=$2 wait=$3 url=$4 empty by n=0 step
  shift 4
  mkdir -p "$d/shots"
  screen "$size"
  empty=$(seen)
  by=$((SECONDS + wait))
  if [ -e "$d/app" ]; then
    [ ! -e "$B/app.pid" ] || end_session "$(cat "$B/app.pid")"
    rm -f "$B/app.pid"
    empty=$(sleep 0.5; seen)
    setsid bash -c "echo \$\$ >'$B/app.pid'; exec bash '$d/app'" >"$B/app.log" 2>&1 </dev/null &
  fi
  if [ "$url" != - ]; then
    until curl -sk -o /dev/null -m 5 "$url" || [ $SECONDS -ge $by ]; do sleep 0.5; done
    curl -sk -o /dev/null -m 5 "$url" || { echo "Nothing answers at $url. The app said:"; tail -30 "$B/app.log" 2>/dev/null; exit 1; }
    local b
    b=$(browser)
    [ -n "$b" ] || { echo "The box couldn't install a browser:"; tail -5 "$B/screen.log"; exit 1; }
    # Installing one isn't the app's time.
    by=$((SECONDS + wait))
    [ ! -e "$B/browser.pid" ] || end_session "$(cat "$B/browser.pid")"
    empty=$(sleep 0.5; seen)
    setsid bash -c "echo \$\$ >'$B/browser.pid'; exec $b --no-sandbox --test-type --no-first-run --no-default-browser-check \
      --password-store=basic --user-data-dir='$B/browser' --window-position=0,0 --window-size=${size/x/,} \"\$0\"" "$url" >/dev/null 2>&1 </dev/null &
  fi
  if [ -e "$d/app" ] || [ "$url" != - ]; then
    until [ "$(seen)" != "$empty" ]; do
      if [ $SECONDS -ge $by ] || { [ "$url" = - ] && [ -s "$B/app.pid" ] && [ -z "$(of_session "$(cat "$B/app.pid")")" ]; }; then
        echo "No window opened. The app said:"
        tail -30 "$B/app.log" 2>/dev/null
        exit 1
      fi
      sleep 0.5
    done
    settle 15
  fi
  for step in "$@"; do
    local what=${step%%:*} rest=${step#*:}
    case $what in
    click) xdotool mousemove ${rest/,/ } click 1 ;;
    double-click) xdotool mousemove ${rest/,/ } click --repeat 2 --delay 80 1 ;;
    right-click) xdotool mousemove ${rest/,/ } click 3 ;;
    move) xdotool mousemove ${rest/,/ } ;;
    drag) set_drag "$rest" ;;
    scroll) scroll "$rest" ;;
    type) xdotool type --delay 15 -- "$rest" ;;
    key) xdotool key -- "$rest" ;;
    wait) sleep "$rest" ;;
    shot) settle 3; n=$((n + 1)); picture "$d/shots/$n-$rest.png" ;;
    esac || { echo "The step $step didn't work."; exit 1; }
    sleep 0.3
  done
  if [ $n = 0 ] || [ "${step%%:*}" != shot ]; then
    settle 3
    picture "$d/shots/$((n + 1))-screen.png"
  fi
}

set_drag() {
  local IFS=,
  set -- $1
  xdotool mousemove "$1" "$2" mousedown 1 mousemove "$(((($1 + $3)) / 2))" "$(((($2 + $4)) / 2))" mousemove "$3" "$4" mouseup 1
}

# scroll x,y,lines (down is more than 0)
scroll() {
  local IFS=,
  set -- $1
  local button=5
  [ "$3" -ge 0 ] || button=4
  xdotool mousemove "$1" "$2" click --repeat "${3#-}" --delay 30 $button
}

"$@"
