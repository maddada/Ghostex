#!/bin/sh
# Can this computer run the lab? Tries each thing the lab builds its networks from, in namespaces of its own, and says yes
# or no for each. Needs no root, changes nothing outside, ends within seconds. Exit code 0 only when everything works.
if [ "${1:-}" != inside ]; then
  echo "kernel $(uname -r), $(nproc) CPUs, $(free -g | awk '/^Mem/ { print $2 }') GB, uid $(id -u)"
  for tool in ip tc nft unshare nsenter sshd ssh-keygen openssl python3 curl git bun go java wg; do
    path=$(PATH="$PATH:/usr/sbin:/sbin" command -v $tool) || path="NOT INSTALLED"
    echo "tool $tool: $path"
  done
  for setting in kernel/unprivileged_userns_clone kernel/apparmor_restrict_unprivileged_userns user/max_user_namespaces user/max_net_namespaces; do
    [ -r /proc/sys/$setting ] && echo "$setting $(cat /proc/sys/$setting)"
  done
  if ! command -v ip >/dev/null || ! command -v tc >/dev/null; then echo "Install iproute2 first."; exit 2; fi
  exec unshare -Urnm --propagation private --kill-child --fork --pid --mount-proc sh "$0" inside
fi

failed=0
try() {
  what=$1
  shift
  if out=$("$@" 2>&1); then echo "yes  $what${out:+: $out}"; else echo "NO   $what: $out"; failed=1; fi
}
rtt() { # the middle of five pings, in ms
  ip netns exec a ping -c 5 -i 0.2 -W 2 "$1" | awk -F/ '/^rtt|^round/ { print $5 " ms there and back" }'
}
sealed() {
  unshare -m --propagation private sh -c '
    mount -t tmpfs tmpfs /mnt && mount -t tmpfs tmpfs /home && mkdir /home/lab &&
    exec unshare -U --map-user=1000 --map-group=1000 sh -c "id -u; ls /home"' | tr '\n' ' '
}
low_port() {
  ip netns exec b sh -c 'echo 0 > /proc/sys/net/ipv4/ip_unprivileged_port_start && cat /proc/sys/net/ipv4/ip_unprivileged_port_start'
}
forward() { ip netns exec b sh -c 'echo 1 > /proc/sys/net/ipv4/ip_forward && cat /proc/sys/net/ipv4/ip_forward'; }

PATH="$PATH:/usr/sbin:/sbin"
try "mounts of its own" mount -t tmpfs tmpfs /run
mkdir -p /run/netns
try "network namespace a" ip netns add a
try "network namespace b" ip netns add b
try "veth between them" ip link add va netns a type veth peer name vb netns b
ip -n a address add 10.9.0.1/24 dev va && ip -n a link set va up && ip -n a link set lo up
ip -n b address add 10.9.0.2/24 dev vb && ip -n b link set vb up && ip -n b link set lo up
try "ping without netem" rtt 10.9.0.2
try "netem delay 40 ms, 20 Mbit/s" tc -n a qdisc replace dev va root netem limit 100 delay 40ms rate 20000kbit
try "ping with it, about 40 ms" rtt 10.9.0.2
try "netem loss" tc -n a qdisc replace dev va root netem delay 40ms loss 10%
tc -n a qdisc delete dev va root 2>/dev/null
try "forwarding" forward
try "nft filter" ip netns exec b nft 'table inet t { chain c { type filter hook forward priority 0; udp dport 9 drop; }; }'
try "nft masquerade and dnat" ip netns exec b nft 'table ip n { chain i { type nat hook prerouting priority dstnat; udp dport 9 dnat to 10.9.0.1:9; }; chain o { type nat hook postrouting priority srcnat; masquerade; }; }'
try "WireGuard link" ip -n a link add wga type wireguard
try "tun device" ip -n a tuntap add dev ta mode tun
try "port 22 without root" low_port
try "a sealed file system as uid 1000" sealed
[ $failed = 0 ] && echo "Everything the lab needs works here." || echo "Something the lab needs is missing here."
exit $failed
