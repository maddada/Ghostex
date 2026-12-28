#!/bin/bash
# signin.sh   on GitHub's throwaway Mac: does a saved SSH password of a second computer survive an update and going back?
# A  $FIRST -> $OLD with the app's own updater (the published feed and its real signature)   B  $OLD -> the new signed disk image: quit, replace, open
# C  back to $OLD the same way   D  back to $FIRST with the app's own Go back   E  counter-check: an app changed under the running one must be noticed
# The second computer is a second macOS user on this Mac: its own Ghostex server, reached by ssh with a password made up here. A question from macOS is never answered: it is a finding.
HERE="$(cd "$(dirname "$0")" && pwd)"; . "$HERE/common.sh"; APP=/Applications/Ghostex.app; B="$APP/Contents/Resources/Web/gxserver/bin"; S="$HOME/Library/Application Support/Ghostex"; LG="$HOME/Library/Logs/Ghostex"; LOG="$LG/gpui-remote-gxserver-install-debug.log"
PORT=58990; TWO=w6two; TH=/Users/$TWO; KC="$HOME/Library/Keychains/mac-sign.keychain-db"; LM=0; AM=0; FORM=no; NEWV=$OLD; umask 077; touch "$W/sshd.log"
eye() { "$W/eye" "$@"; }; cli() { "$B/ghostex" "$@"; }; ver() { plist "$APP" CFBundleShortVersionString; }; apid() { pgrep -f "^$APP/Contents/MacOS/" | head -1; }; spid() { lsof -nP -tiTCP:$PORT -sTCP:LISTEN 2>/dev/null | head -1; }
pic() { screencapture -x "$OUT/$1.png"; echo "$(date +%T) picture $1"; }
stuck() { pic "$1"; { eye see; echo "-- closer"; eye see 3; echo "-- windows"; eye windows; echo "-- names"; perl -e 'alarm shift; exec @ARGV' 20 "$W/eye" tree "$(apid)"; } >"$OUT/$1.txt" 2>/dev/null; }
# New questions from macOS since the job began (GitHub's own one about its agent stands there from the start)
asks() { local q; q=$(eye prompts | grep -vxFf "$W/prompts-before" || true); [ -z "$q" ] && return 0; say "FINDING  $1: macOS asks something, not answered: $(echo "$q" | tr '\n' ';' | cut -c1-300)"; stuck "asks-$2"; return 1; }
mark() { LM=$(cat "$LOG" 2>/dev/null | wc -l | tr -d ' '); AM=$(grep -c Accepted "$W/sshd.log"); }; fresh() { tail -n +$((LM + 1)) "$LOG" 2>/dev/null; }
ready() { local i; for i in $(seq 80); do cli projects >/dev/null 2>&1 && break; sleep .5; done; }
front() { local p; p=$(apid); [ -z "$p" ] || eye place "$p" 460 30 1440 900; sleep 1; }
seek() { local i; for i in 1 2 3 4 5 6 7 8; do eye wait "$1" 2 >/dev/null && return 0; eye scroll 1180 560 -350; sleep .6; done; return 1; }
cdh() { codesign -dvvv "$1" 2>&1 | sed -n 's/^CDHash=//p' | head -1; }
# <step> <what> <pid> <file>: the running program against the file on the disk
same() { local a b v; [ -n "$3" ] || { say "FAIL  $1: $2 is not running"; return; }; a=$(cdh "$3"); b=$(cdh "$4"); v=$(codesign --verify "$3" 2>&1 | tail -1 | cut -c1-160)
	if [ -n "$a" ] && [ "$a" = "$b" ] && [ -z "$v" ]; then say "PASS  $1: $2 runs what is on the disk, CDHash $a"; else say "FAIL  $1: $2 running CDHash ${a:-none}, on the disk ${b:-none}${v:+, $v}"; fi; }
came_up() { local i r n s=$2; [ "$FORM" = ok ] || s=3; for i in $(seq "$s"); do r=$(fresh | grep -E 'connect(Finished|Failed)' || true); case "$r" in *connectFinished*) break ;; esac; [ $((i % 10)) = 0 ] && { asks "$1" "$3" || break; }; sleep 1; done
	n=$(($(grep -c Accepted "$W/sshd.log") - AM)); r=$(echo "$r" | grep -oE '"state": *"[a-zA-Z]*"' | cut -d'"' -f4 | tr '\n' ' ')
	case " $r" in *" connected"*) say "PASS  $1: the second computer connected by itself (states: $r)" ;; *) say "FAIL  $1: the second computer did not connect (states: ${r:-none})" ;; esac
	[ "$n" -gt 0 ] && say "PASS  $1: the other side took the saved password $n times ($(tail -1 "$W/sshd.log" | cut -c1-90))" || say "FAIL  $1: the other side got no password"
	n=$(fresh | grep -cE 'tokenSave(Waiting|Failed)'); [ "$n" = 0 ] && say "PASS  $1: no saving into the keychain waited or failed" || say "FAIL  $1: saving into the keychain waited or failed $n times"; }
# <step> <short name> <version it must be>
look() { local i t=no g; ready; came_up "$1" 90 "$2"; for i in $(seq 30); do g=$(spid); [ -n "$g" ] && [ "$(cdh "$g")" = "$(cdh "$B/gxserver")" ] && break; sleep 1; done
	[ "$(ver)" = "$3" ] && say "PASS  $1: this is $(ver), server $(cli --version 2>/dev/null | head -1)" || say "FAIL  $1: the app is $(ver), not $3"
	same "$1" "the app" "$(apid)" "$APP"; same "$1" "gxserver" "$(spid)" "$B/gxserver"
	ps -axo pid=,comm= | grep -F "$APP/" | while read -r p f; do [ "$(cdh "$p")" = "$(cdh "$f")" ] || say "NOTE  $1: $p $(basename "$f"), running for $(ps -o etime= -p "$p" | tr -d ' '), differs from the file on the disk"; done
	sleep 15; n=0; for p in $(pgrep -f "$APP/.*ghostex-tray"); do n=$((n + 1)); [ "$(cdh "$p")" = "$(cdh "$(ps -o comm= -p "$p")")" ] || say "FAIL  $1: 15 s later the menu bar helper $p is still the other version's"; done; say "NOTE  $1: menu bar helpers running after that: $n"
	for i in 1 2 3 4 5; do cli read-text "$T" 2>/dev/null | grep -c kept-42 >"$W/n"; [ "$(cat "$W/n")" -gt 0 ] && { t=yes; break; }; sleep 2; done; [ $t = yes ] && [ "$(pgrep -f 'sleep 9999' | head -1)" = "$SLEEP" ] && say "PASS  $1: the terminal's program still runs and its text is there" || say "FAIL  $1: terminal text $t, program $(pgrep -f 'sleep 9999' | tr '\n' ' ') was $SLEEP"
	say "NOTE  $1: saved password $(security find-generic-password -s com.madda.ghostex.remote-ssh-password "$KC" 2>/dev/null | grep -E '"(cdat|mdat)"' | grep -oE '"20[0-9]+Z' | tr -d '"' | tr '\n' ' ')(made, changed)"
	asks "$1" "$2" && say "PASS  $1: no question from macOS"; front; pic "$2"; }
quit() { local p i; p=$(apid); [ -n "$p" ] || return 0; front; eye key 12 cmd; for i in $(seq 40); do kill -0 "$p" 2>/dev/null || return 0; sleep .5; done; stuck "quit-$1"; say "NOTE  $1: Cmd+Q did not close the app in 20 s, ended by its number"; kill "$p"; for i in $(seq 40); do kill -0 "$p" 2>/dev/null || return 0; sleep .5; done; }
replace() { quit "$2"; mark; [ ! -e "$APP" ] || mv "$APP" "$W/apps/was-$2.app"; ditto "$W/apps/$1.app" "$APP"; open "$APP"; }
# <label> <file with the text> [how far from the label] [last]
fill() { eye tap "$1" 15 exact dy=${3:-31} ${4:-} >/dev/null || { say "FAIL  no field '$1' found"; return 1; }; sleep .3; eye key 0 cmd; pbcopy <"$2"; eye key 9 cmd; sleep 1; }
# The window changes its height while it loads, and moves: press the tab until the form is there
ssh_tab() { local i; for i in 1 2 3 4 5; do sleep 2; eye tap "SSH details" 8 exact >/dev/null; eye wait "SSH host" 6 exact >/dev/null && return 0; done; say "FAIL  the SSH details tab did not open"; return 1; }
line() { printf %s "$1" >"$W/line"; echo "$W/line"; }
two() { SSH_ASKPASS="$W/ask" SSH_ASKPASS_REQUIRE=force perl -e 'alarm shift; exec @ARGV' 60 ssh -p "$SP" -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile="$W/kh" -o PubkeyAuthentication=no $TWO@127.0.0.1 "$@" </dev/null 2>&1; }

[ ! -e "$APP" ] || { say "STOP: there is a Ghostex on this Mac already"; exit 1; }
xcrun swiftc -O -o "$W/eye" "$HERE/eye.swift" 2>&1 | grep -A3 error; [ -x "$W/eye" ] || { say "STOP: the screen tool did not build"; exit 1; }
eye mode 1920 1080 || say "NOTE  no 1920x1080 here"; sleep 2; say "NOTE  $(sw_vers -productVersion), $(eye)"; eye prompts >"$W/prompts-before"; [ -s "$W/prompts-before" ] || echo none >"$W/prompts-before"; say "NOTE  questions on the screen before Ghostex: $(tr '\n' ';' <"$W/prompts-before" | cut -c1-200)"
unpack "$(image first)" first & unpack "$(image old)" old & wait; if [ -n "$RUN" ]; then unpack "$(image got)" new; NEWV=$(plist "$W/apps/new.app" CFBundleShortVersionString); ok "new: Apple's approval is on the disk image" xcrun stapler validate "$(image got)"; else say "NOTE  no run named: $OLD stands in for the new version in step B"; ditto "$W/apps/old.app" "$W/apps/new.app"; fi

# A keychain of its own, open and the default one, so the app saves there and nothing of GitHub's is touched
KP=$(openssl rand -hex 16); security create-keychain -p "$KP" "$KC" && security set-keychain-settings "$KC" && security unlock-keychain -p "$KP" "$KC" && security list-keychains -d user -s "$KC" login.keychain-db && security default-keychain -d user -s "$KC"; unset KP; say "NOTE  keychain: $(security default-keychain -d user | tr -d ' "' | xargs basename)"
# The second computer
openssl rand -hex 16 | tr -d '\n' >"$W/pw"; printf '#!/bin/bash\ncat "%s"\n' "$W/pw" >"$W/ask"; chmod 700 "$W/ask"; sudo sysadminctl -addUser $TWO -fullName "Second computer" -home $TH -shell /bin/zsh -password "$(cat "$W/pw")" >"$W/adduser.txt" 2>&1; sudo createhomedir -c -u $TWO >/dev/null 2>&1; id $TWO >/dev/null 2>&1 || say "FAIL  no second user: $(tail -1 "$W/adduser.txt" | cut -c1-160)"
sudo dseditgroup -o edit -a $TWO -t user com.apple.access_ssh >/dev/null 2>&1; SP=22; nc -z 127.0.0.1 22 >/dev/null 2>&1 && { sudo launchctl bootout system/com.openssh.sshd >/dev/null 2>&1; sleep 2; nc -z 127.0.0.1 22 >/dev/null 2>&1 && SP=2222; }; ssh-keygen -q -t ed25519 -N '' -f "$W/hostkey"
printf 'Port %s\nListenAddress 127.0.0.1\nHostKey %s\nPasswordAuthentication yes\nKbdInteractiveAuthentication yes\nUsePAM yes\nAllowUsers %s\nPidFile %s\nLogLevel VERBOSE\n' $SP "$W/hostkey" $TWO "$W/sshd.pid" >"$W/sshd.conf"; sudo /usr/sbin/sshd -f "$W/sshd.conf" -E "$W/sshd.log"; sleep 1
sudo ditto "$W/apps/first.app" $TH/Ghostex.app; sudo mkdir -p $TH/.local/bin $TH/Bakery-two; for x in gxserver ghostex zmx; do sudo ln -s $TH/Ghostex.app/Contents/Resources/Web/gxserver/bin/$x $TH/.local/bin/$x; done; echo 'export GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1 PATH="$HOME/.local/bin:$PATH"' | sudo tee $TH/.zshenv >/dev/null; sudo chown -R $TWO:staff $TH/Ghostex.app $TH/.local $TH/Bakery-two $TH/.zshenv
say "NOTE  second computer: ssh on port $SP, user $(two whoami | tail -1), $(two gxserver --version | tail -1)"; two gxserver start | tail -3 | cut -c1-200 >"$OUT/second-computer.txt"; two 'cd ~/Bakery-two && git init -q; ghostex add-project ~/Bakery-two' | tail -1 | cut -c1-200 >>"$OUT/second-computer.txt"; ok "the second computer has its own Ghostex server on 58744" nc -z 127.0.0.1 58744

# $FIRST as people have it, with a running terminal
for x in GHOSTEX_TELEMETRY_DISABLED=1 GHOSTEX_AGENT_SKILLS_REMOTE=off GHOSTEX_CRASH_REPORT_DRY_RUN=1 GHOSTEX_GXSERVER_DEV_PORT=$PORT; do export "$x"; launchctl setenv "${x%%=*}" "${x#*=}"; done; export GHOSTEX_GXSERVER_BASE_URL=http://127.0.0.1:$PORT
mkdir -p "$S/State" "$W/Bakery"; echo seen >"$S/State/flow-hello-v1"; cp "$HERE/onb.json" "$S/State/gpui-first-run-onboarding-state.json"; ( cd "$W/Bakery" && git init -q ); ditto "$W/apps/first.app" "$APP"; open "$APP"; ready; sleep 6; asks "first start" 0-start
cli add-project "$W/Bakery" | tail -1; P=$(cli projects | grep -oE '\bP[0-9a-z]{3,5}\b' | head -1); T=$(cli create-session Terminal --project-id "$P" --start --json | grep -oE '"globalRef": *"[^"]*"' | tail -1 | cut -d'"' -f4); sleep 3; cli send-text "$T" 'echo kept-$((40+2)); sleep 9999' >/dev/null; cli send-key "$T" enter >/dev/null; sleep 2; SLEEP=$(pgrep -f 'sleep 9999' | head -1)
quit restart; open "$APP"; ready; sleep 5; front; pic 0-start   # the first start shows the one-time Native mode window, the second doesn't

# The second computer goes in through the app's own window, so the app itself makes the keychain item
mark; cli settings open --tab remote >/dev/null 2>&1; sleep 3; if seek "Add computer" && eye tap "Add computer" 5 exact >/dev/null && ssh_tab && fill "SSH host" "$(line 127.0.0.1)" && fill "SSH host" "$(line 'Second computer')" -38 && fill "SSH username" "$(line $TWO)" && if [ "$(eye count "SSH password")" -ge 2 ]; then fill "SSH password" "$W/pw" 0 last; else fill "SSH password" "$W/pw"; fi; then FORM=ok
	[ $SP = 22 ] || { eye tap Advanced 6 exact last >/dev/null; sleep 2.5; fill "SSH port" "$(line $SP)"; }; printf '' | pbcopy; pic 1-form; for i in 1 2 3 4; do [ "$(eye count "Add computer")" -ge 2 ] && break; eye scroll 1187 640 -300 >/dev/null; sleep 1; done; pic 1-form-end; if [ "$(eye count "Add computer")" -ge 2 ]; then eye tap "Add computer" 6 exact last >/dev/null; else say "FAIL  the form's own Add computer button is not in view"; FORM=no; fi; else stuck 1-form-stuck; say "FAIL  the form for a second computer could not be filled"; fi; printf '' | pbcopy
sleep 4; stuck 1-after-add; look "$FIRST, just added" 2-first "$FIRST"

# A: the app's own updater
P0=$(apid); mark; HOW="its own updater, pressed like a person"; front
if eye menu "$P0" "Check for Updates" && eye wait "Install Update" 60 >/dev/null; then asks "A" A-found; pic A-1-offer; eye tap "Install Update" 5 >/dev/null
	for i in $(seq 150); do [ "$(ver)" = "$OLD" ] && [ -n "$(apid)" ] && [ "$(apid)" != "$P0" ] && break; if eye wait "Install and Relaunch" 1 >/dev/null; then pic A-2-ready; mark; eye tap "Install and Relaunch" 3 >/dev/null; sleep 4; fi; sleep 1; done
else stuck A-1-stuck; HOW="its own updater, started by ghostex app-update install"; cli app-update install 2>&1 | tail -3 | cut -c1-200; for i in $(seq 240); do [ "$(ver)" = "$OLD" ] && [ -n "$(apid)" ] && [ "$(apid)" != "$P0" ] && break; sleep 1; done; fi
if [ "$(ver)" = "$OLD" ] && [ "$(apid)" != "$P0" ]; then say "PASS  A: $FIRST became $OLD while it was running ($HOW)"; else stuck A-3-stuck; say "FAIL  A: the updater did not bring $OLD, now $(ver); replaced by hand"; replace old A; fi; look "A, updated to $OLD" 3-A-updated "$OLD"
# B and C: the disk image, the way people do it by hand
replace new B; look "B, new version $NEWV" 4-B-new "$NEWV"; replace old C; look "C, back to $OLD" 5-C-back "$OLD"
# D: Settings > Updates > Go back
P0=$(apid); mark; cli settings open --tab updates >/dev/null 2>&1; sleep 3; if seek "Go back to $FIRST" && eye tap "Go back" 5 exact last >/dev/null; then sleep 1; pic D-1-asked; mark; eye tap "Go back" 5 exact last >/dev/null; for i in $(seq 90); do [ "$(ver)" = "$FIRST" ] && [ -n "$(apid)" ] && [ "$(apid)" != "$P0" ] && break; sleep 1; done; fi
if [ "$(ver)" = "$FIRST" ]; then say "PASS  D: the app's own Go back brought $FIRST"; look "D, gone back to $FIRST" 6-D-back "$FIRST"; else stuck D-stuck; say "FAIL  D: the app's own Go back did not bring $FIRST, still $(ver)"; fi
# E: the same comparison must notice an app that was changed under the running one (what happened on Mac16)
p=$(apid); o=old; [ "$(ver)" = "$OLD" ] && o=first; mv "$APP" "$W/apps/was-E.app"; ditto "$W/apps/$o.app" "$APP"; a=$(cdh "$p"); b=$(cdh "$APP"); [ -n "$p" ] && [ "$a" != "$b" ] && say "PASS  E: an app replaced under the running one is noticed (running ${a:-unreadable}, disk $b)" || say "FAIL  E: the comparison can't tell"

rm -f "$W/pw" "$W/line"; cp "$LOG" "$OUT/connect-log.txt" 2>/dev/null; cp "$W/sshd.log" "$OUT/ssh-server-log.txt"; security find-generic-password -s com.madda.ghostex.remote-ssh-password "$KC" 2>&1 | grep -E 'keychain|svce|cdat|mdat' >"$OUT/keychain-item.txt"; say "NOTE  crash reports: $(ls "$LG/crash-reports" 2>/dev/null | grep -vc '^state.json$') of Ghostex, $(ls ~/Library/Logs/DiagnosticReports 2>/dev/null | grep -ci ghostex) of macOS"
grep -c '^FAIL' "$OUT/report.txt" | sed 's/^/FAIL lines: /'; ! grep -qE '^(FAIL|FINDING)' "$OUT/report.txt"
