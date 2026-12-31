#!/usr/bin/env bash
# Whether the rest of the phone's Android app goes on while one of its connections ends or has gone silent: compiles the
# SSH code of one phone commit (15.2 or newer) and runs ConnectedChecks.kt against a real sshd, in about a minute.
#
# The sshd runs as you, on 127.0.0.1 in a network and process space of its own, which ends with everything in it.
# Usage: ./run.sh <phone commit>
# Needs: a JDK (17 or newer), kotlinc (or KOTLINC=<command>), openssh-server, iproute2, util-linux.
set -euo pipefail

commit="${1:?which phone commit?}"
here="$(cd "$(dirname "$0")" && pwd)"
app="$here/../../app"
kotlin="modules/ghostex-native/android/src/main/java/expo/modules/ghostexnative"
lib="${SSH_BENCH_OUT:-/tmp/ssh-bench}/lib"
[ "$(id -u)" != 0 ] || { echo "run it as an ordinary user"; exit 2; }
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
mkdir -p "$lib" "$out/src" "$out/stubs"

get() {
  [ -s "$lib/$(basename "$1")" ] || curl -sSf --retry 3 -o "$lib/$(basename "$1")" "https://repo1.maven.org/maven2/$1"
}
get com/hierynomus/sshj/0.40.0/sshj-0.40.0.jar
get com/hierynomus/asn-one/0.6.0/asn-one-0.6.0.jar
get org/bouncycastle/bcprov-jdk15to18/1.81/bcprov-jdk15to18-1.81.jar
get org/bouncycastle/bcpkix-jdk15to18/1.81/bcpkix-jdk15to18-1.81.jar
get org/bouncycastle/bcutil-jdk15to18/1.81/bcutil-jdk15to18-1.81.jar
get org/slf4j/slf4j-api/2.0.17/slf4j-api-2.0.17.jar
get org/slf4j/slf4j-nop/2.0.17/slf4j-nop-2.0.17.jar
get org/jetbrains/kotlin/kotlin-stdlib/2.2.21/kotlin-stdlib-2.2.21.jar
classpath="$out/stubs:$(printf '%s:' "$lib"/*.jar)"

for f in SshConnection SshLiveness PortForward SshTask HostKeyStore Errors Records SshExecChannel DialSteps TcpDial SshSignIn LinkWatch; do
  git -C "$app" show "$commit:$kotlin/Ghostex$f.kt" > "$out/src/Ghostex$f.kt"
done
javac -d "$out/stubs" $(find "$here/../stubs" -name '*.java')
"${KOTLINC:-kotlinc}" -nowarn -no-stdlib -no-reflect -jvm-target 17 -cp "$classpath" -d "$out/classes" "$out"/src/*.kt "$here/ConnectedChecks.kt"
echo "compiled"

ssh-keygen -q -t ed25519 -N '' -f "$out/phone"
ssh-keygen -q -t ed25519 -N '' -f "$out/host"
printf '%s\n' "Port 2222" "ListenAddress 127.0.0.1" "HostKey $out/host" "PidFile $out/sshd.pid" "AuthorizedKeysFile $out/phone.pub" \
  "StrictModes no" "PermitUserRC no" "PasswordAuthentication no" "KbdInteractiveAuthentication no" "UsePAM no" > "$out/sshd.conf"
out="$out" classpath="$classpath" timeout -k 5 120 unshare --user --net --pid --fork --kill-child --mount-proc --map-current-user --keep-caps bash -c '
  ip link set lo up
  "$(command -v sshd || echo /usr/sbin/sshd)" -f "$out/sshd.conf" -E "$out/sshd.log" || { cat "$out/sshd.log"; exit 3; }
  for _ in $(seq 20); do [ -s "$out/sshd.pid" ] && break; sleep 0.1; done
  java -Xmx192m -cp "$out/classes:$classpath" expo.modules.ghostexnative.ConnectedChecks 2222 "$out/phone" "$(id -un)" "$(cat "$out/sshd.pid")"'
