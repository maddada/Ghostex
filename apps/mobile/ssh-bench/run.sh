#!/usr/bin/env bash
# Runs the phone's Android SSH code (apps/mobile/app/modules/ghostex-native) on a plain Linux computer against a real
# sshd, over a network with a delay: the checks, then the time from "connect" to the first byte of the computer's
# server, for the code of an earlier phone commit and for the code in this checkout.
#
# It needs root (two network namespaces, a user with a password), so use a throwaway box, never your own computer.
# Usage: sudo ./run.sh <earlier phone commit> [runs]
# Needs: a JDK (17 or newer), kotlinc, openssh-server, iproute2, python3.
set -euo pipefail

before="${1:?which phone commit is the one before?}"
runs="${2:-30}"
here="$(cd "$(dirname "$0")" && pwd)"
app="$here/../app"
kotlin="modules/ghostex-native/android/src/main/java/expo/modules/ghostexnative"
out="${SSH_BENCH_OUT:-/tmp/ssh-bench}"
[ "$(id -u)" = 0 ] || { echo "run it as root, on a throwaway box"; exit 2; }
mkdir -p "$out/lib" "$out/before" "$out/after" "$out/keys"

echo "== libraries"
get() {
  [ -s "$out/lib/$(basename "$1")" ] || curl -sSf --retry 3 -o "$out/lib/$(basename "$1")" "https://repo1.maven.org/maven2/$1"
}
get com/hierynomus/sshj/0.40.0/sshj-0.40.0.jar
get org/bouncycastle/bcprov-jdk15to18/1.81/bcprov-jdk15to18-1.81.jar
get org/bouncycastle/bcpkix-jdk15to18/1.81/bcpkix-jdk15to18-1.81.jar
get org/bouncycastle/bcutil-jdk15to18/1.81/bcutil-jdk15to18-1.81.jar
get org/slf4j/slf4j-api/2.0.17/slf4j-api-2.0.17.jar
get org/slf4j/slf4j-nop/2.0.17/slf4j-nop-2.0.17.jar
libs="$(printf '%s:' "$out"/lib/*.jar)"

echo "== compiling"
files_before="GhostexSshConnection GhostexSshLiveness GhostexPortForward GhostexSshTask GhostexHostKeyStore GhostexErrors GhostexRecords GhostexSshExecChannel"
files_after="$files_before GhostexDialSteps GhostexTcpDial GhostexSshSignIn GhostexLinkWatch"
rm -rf "$out/stubs" "$out"/{before,after}/*
mkdir -p "$out/stubs" "$out/before/src"
javac -d "$out/stubs" $(find "$here/stubs" -name '*.java')
for f in $files_before; do git -c safe.directory='*' -C "$app" show "$before:$kotlin/$f.kt" > "$out/before/src/$f.kt"; done
compile() { # <version> <Kotlin files...>
  local version="$1"; shift
  kotlinc -nowarn -jvm-target 17 -cp "$out/stubs:$libs" -d "$out/$version/classes" "$@" "$here/Bench.kt" "$here/$version"/*.kt
}
compile before "$out"/before/src/*.kt &
first=$!
compile after $(for f in $files_after; do echo "$app/$kotlin/$f.kt"; done)
wait "$first"

echo "== a computer and a phone, each with its own network"
for ns in bench-phone bench-pc; do ip netns del "$ns" 2>/dev/null || true; ip netns add "$ns"; ip -n "$ns" link set lo up; done
ip link add bench0 netns bench-phone type veth peer name bench1 netns bench-pc
ip -n bench-phone addr add 10.98.0.1/24 dev bench0; ip -n bench-phone link set bench0 up
ip -n bench-pc addr add 10.98.0.2/24 dev bench1; ip -n bench-pc link set bench1 up
# Packets to an address nobody has go nowhere, as on a real network, instead of failing at once.
ip -n bench-phone route add 10.255.255.0/24 via 10.98.0.2
network() { # <delay each way in ms> <loss in percent>
  tc -n bench-phone qdisc replace dev bench0 root netem delay "$1ms" loss "$2%" limit 10000
  tc -n bench-pc qdisc replace dev bench1 root netem delay "$1ms" loss "$2%" limit 10000
}

id bench >/dev/null 2>&1 || useradd -m -s /bin/bash bench
echo 'bench:bench-password' | chpasswd
rm -f "$out"/keys/*
ssh-keygen -q -t ed25519 -N '' -f "$out/keys/ed25519"
ssh-keygen -q -t ecdsa -N '' -f "$out/keys/ecdsa"
ssh-keygen -q -t rsa -b 3072 -N '' -f "$out/keys/rsa"
ssh-keygen -q -t ed25519 -N 'open' -f "$out/keys/locked"
ssh-keygen -q -t ed25519 -N '' -f "$out/keys/stranger"
ssh-keygen -q -t ed25519 -N '' -f "$out/keys/host"
install -d -o bench -g bench -m 700 /home/bench/.ssh
cat "$out"/keys/{ed25519,ecdsa,rsa,locked}.pub > /home/bench/.ssh/authorized_keys
chown bench:bench /home/bench/.ssh/authorized_keys; chmod 600 /home/bench/.ssh/authorized_keys
mkdir -p /run/sshd
settings() {
  printf '%s\n' "Port $1" "HostKey $out/keys/host" "PidFile $out/sshd-$1.pid" "PasswordAuthentication yes" "KbdInteractiveAuthentication no" "UsePAM no" "MaxStartups 200" "PerSourcePenalties no" "Subsystem sftp internal-sftp"
}
settings 2222 > "$out/sshd-2222.conf"
{ settings 2223; echo "KexAlgorithms diffie-hellman-group-exchange-sha256"; } > "$out/sshd-2223.conf"
sshd="$(command -v sshd || echo /usr/sbin/sshd)"
for port in 2222 2223; do
  # Older servers don't know the setting; the checks fail sign-ins on purpose, which newer ones punish.
  "$sshd" -t -f "$out/sshd-$port.conf" 2>/dev/null || sed -i '/PerSourcePenalties/d' "$out/sshd-$port.conf"
  ip netns exec bench-pc "$sshd" -f "$out/sshd-$port.conf"
done
mkdir -p "$out/www"; echo hello > "$out/www/index.html"
ip netns exec bench-pc python3 -m http.server 8080 --bind 127.0.0.1 --directory "$out/www" >/dev/null 2>&1 &
server=$!
cable() { # takes the cable out and puts it back when the checks ask for it
  while sleep 0.02; do
    [ -s "$out/keys/link" ] || continue
    case "$(cat "$out/keys/link")" in out) network 20 100 ;; in) network 20 0 ;; esac
    rm -f "$out/keys/link"
  done
}
cable &
cable=$!
trap 'kill $server $cable 2>/dev/null || true; for p in 2222 2223; do kill "$(cat "$out/sshd-$p.pid")" 2>/dev/null || true; done; ip netns del bench-phone 2>/dev/null || true; ip netns del bench-pc 2>/dev/null || true' EXIT
sleep 1

phone() { ip netns exec bench-phone java -cp "$out/$1/classes:$out/stubs:$libs$(dirname "$(readlink -f "$(command -v kotlinc)")")/../lib/kotlin-stdlib.jar" "${@:2}"; }

echo "== checks"
network 20 0
status=0
phone after expo.modules.ghostexnative.ChecksKt 10.98.0.2 "$out/keys" || status=$?

echo "== times"
while read -r name delay loss; do
  network "$delay" "$loss"
  # Side by side: only the delay takes time here, and both see the same network.
  for version in before after; do
    phone "$version" expo.modules.ghostexnative.BenchKt 10.98.0.2 2222 bench "$out/keys/ed25519" 8080 "$((delay * 2))" "$runs" "$name" </dev/null &
    pids="${pids:-} $!"
  done
  wait $pids || status=1
  pids=""
done <<'EOF'
wifi-20ms 10 0
mobile-100ms 50 0
far-300ms 150 0
lossy-100ms-5% 50 5
EOF
exit "$status"
