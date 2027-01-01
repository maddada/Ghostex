#!/bin/bash
# Compiles the iPhone's SSH code for this Mac and runs WaitChecks.swift against an sshd of its own on 127.0.0.1: about a
# minute. No app, no simulator, no window, nothing installed. All of it is in one temporary folder, which goes at the end.
# Usage: run.sh [<folder of the phone app>]
set -u
here=$(cd "$(dirname "$0")" && pwd); native=$(cd "${1:-$here/../../app}" && pwd)/modules/ghostex-native/ios; ssh2=$native/Vendor/libssh2
out=$(mktemp -d "${TMPDIR:-/tmp}/ghostex-wait.XXXXXX") || exit 3; server=; rekeys=
end() {
  for s in $server $rekeys; do for p in $(pgrep -P "$s"); do kill -9 $(pgrep -P "$p") "$p" 2>/dev/null; done; kill "$s" 2>/dev/null; done
  rm -rf "$out"; defaults delete ghostex-wait-checks 2>/dev/null
}
trap end EXIT
cd "$out" || exit 3
grep -q "var abandonedStart" "$native/SSH/SSHConnection.swift" && knows=-DKNOWS_ABANDONED_STARTS || knows=
nice xcrun swiftc -swift-version 5 -suppress-warnings -parse-as-library -emit-library -static -emit-module -module-name Tailcatbridge \
  "$here/Tailcatbridge.swift" -o libTailcatbridge.a &&
  nice xcrun swiftc -swift-version 5 -suppress-warnings -parse-as-library -DGHOSTEX_SSH_HARNESS $knows -I . -I "$ssh2" -L . -L "$ssh2/macos/lib" \
    -lTailcatbridge -lssh2 -lssl -lcrypto -lz "$native"/SSH/*.swift "$here/WaitChecks.swift" -o ghostex-wait-checks || { echo "not compiled"; exit 4; }
echo "compiled"
ssh-keygen -q -t ed25519 -N '' -f phone && ssh-keygen -q -t ed25519 -N '' -f host || exit 3
mkdir zdot && : > zdot/.zshrc # The user's own shell files and history stay out of it.
port=$((20000 + RANDOM % 20000))
printf '%s\n' "Port $port" "ListenAddress 127.0.0.1" "HostKey $out/host" "PidFile none" "AuthorizedKeysFile $out/phone.pub" "StrictModes no" \
  "PermitUserRC no" "PasswordAuthentication no" "KbdInteractiveAuthentication no" "UsePAM no" \
  "SetEnv ZDOTDIR=$out/zdot SHELL_SESSIONS_DISABLE=1" > sshd.conf
/usr/sbin/sshd -D -f "$out/sshd.conf" -E "$out/sshd.log" & server=$!
/usr/sbin/sshd -D -f "$out/sshd.conf" -p $((port + 1)) -o "RekeyLimit 64K" -E "$out/sshd.log" & rekeys=$!
sleep 1; kill -0 "$server" "$rekeys" 2>/dev/null || { cat sshd.log; exit 3; }
./ghostex-wait-checks "$port" "$out/phone" "$(id -un)" "$server" $((port + 1)) & checks=$!
# At most 90 s, counted here so that no sleep stays behind.
for ((i = 0; i < 900; i++)); do kill -0 "$checks" 2>/dev/null || break; sleep 0.1; done
kill -9 "$checks" 2>/dev/null; wait "$checks"; result=$?
echo "exit $result"; exit $result
