#!/bin/sh
# The lab's network, in namespaces of its own: nothing here can reach a real network. Run inside
# `unshare -Urnm --propagation private`; $1 is a folder for files, $2 the lab's labnet tool.
#
#   phone --wlan0-- home ---+            +--- relay1 (Ghostex's relay)
#     |                     +--- core ---+--- relay2 (stands for a public relay)
#     +----cell0-- carrier -+  (DNS)     +--- office ---- pc
#                                               +-------- pc2 (only for the case with four computers)
#
# home, carrier and office are routers that hide what is behind them, like the ones people have.
set -eu
run=$1 labnet=$2
if [ "$(awk '{ print $2 }' /proc/self/uid_map)" = 0 ]; then
  echo "network.sh changes mounts and links: it only runs in a user namespace of its own." >&2
  exit 1
fi

mount -t tmpfs tmpfs /run
mkdir -p /run/netns /run/systemd/resolve
printf 'nameserver 20.0.0.53\noptions timeout:5 attempts:2\n' > "$run/resolv.conf"
mount --bind "$run/resolv.conf" "$(realpath -m /etc/resolv.conf)" 2>/dev/null ||
  { cp "$run/resolv.conf" "$(realpath -m /etc/resolv.conf)"; }

for name in phone home carrier core relay1 relay2 office pc pc2; do
  ip netns add $name
  ip -n $name link set dev lo up
done

# cable <space> <name> <address> <space> <name> <address>
cable() {
  ip link add "$2" netns "$1" type veth peer name "$5" netns "$4"
  ip -n "$1" address add "$3" dev "$2"
  ip -n "$4" address add "$6" dev "$5"
  # One packet at a time, as on a wire: Linux else hands over dozens as one bundle, and loss or a size limit takes them all.
  ip -n "$1" link set dev "$2" gso_max_segs 1
  ip -n "$4" link set dev "$5" gso_max_segs 1
  ip -n "$1" link set dev "$2" up
  ip -n "$4" link set dev "$5" up
}
cable phone wlan0 192.168.1.50/24 home lan 192.168.1.1/24
cable phone cell0 10.64.0.50/24 carrier lan 10.64.0.1/24
cable home wan 20.0.1.2/24 core home 20.0.1.1/24
cable carrier wan 20.0.2.2/24 core carrier 20.0.2.1/24
cable office wan 20.0.3.2/24 core office 20.0.3.1/24
cable relay1 eth0 20.0.4.2/24 core relay1 20.0.4.1/24
cable relay2 eth0 20.0.5.2/24 core relay2 20.0.5.1/24
cable pc eth0 192.168.7.20/24 office lan 192.168.7.1/24
cable pc2 eth0 192.168.8.20/24 office lan2 192.168.8.1/24

ip -n home route add default via 20.0.1.1
ip -n carrier route add default via 20.0.2.1
ip -n office route add default via 20.0.3.1
ip -n relay1 route add default via 20.0.4.1
ip -n relay2 route add default via 20.0.5.1
ip -n pc route add default via 192.168.7.1
ip -n pc2 route add default via 192.168.8.1
ip -n core address add 20.0.0.53/32 dev lo

# A socket stays on the network it began on, as on Android, and new ones take the default network.
ip -n phone route add default via 192.168.1.1 dev wlan0 metric 100
ip -n phone route add default via 10.64.0.1 dev cell0 metric 600
ip -n phone route add default via 192.168.1.1 dev wlan0 table 101
ip -n phone route add default via 10.64.0.1 dev cell0 table 102
ip -n phone rule add from 192.168.1.50 table 101
ip -n phone rule add from 10.64.0.50 table 102

for name in home carrier core office; do
  ip netns exec $name sh -c 'echo 1 > /proc/sys/net/ipv4/ip_forward'
done
for name in pc pc2; do
  ip netns exec $name sh -c 'echo 0 > /proc/sys/net/ipv4/ip_unprivileged_port_start'
done
for name in home carrier office; do
  ip netns exec $name nft -f - <<'NFT'
table ip nat {
  chain in { type nat hook prerouting priority dstnat; }
  chain out { type nat hook postrouting priority srcnat; oifname "wan" masquerade; }
}
table inet lab {
  chain forward { type filter hook forward priority 0; }
  # As every home router: what nobody asked for is dropped. Answered instead, it takes the phone's port away on this NAT,
  # and Easy Connect never finds its direct path.
  chain in { type filter hook input priority 0; iifname "wan" ct state new drop; }
}
NFT
done
ip netns exec phone nft -f - <<'NFT'
table inet lab {
  chain in { type filter hook input priority 0; }
  chain out { type filter hook output priority 0; }
}
NFT

# Stands for Tailscale with a direct path: WireGuard links that the phone's end carries along when its address changes.
# pc2 has three addresses: the phone takes them for three computers, and a case can silence two.
ip netns exec office nft add rule ip nat in iifname wan udp dport 41641 dnat to 192.168.7.20:41641
ip netns exec office nft add rule ip nat in iifname wan udp dport 41642 dnat to 192.168.8.20:41642
for name in phone pc pc2; do "$labnet" wgkey > "$run/wg.$name"; done
read -r phone_private phone_public < "$run/wg.phone"
read -r pc_private pc_public < "$run/wg.pc"
read -r pc2_private pc2_public < "$run/wg.pc2"
ip -n phone link add tun0 type wireguard
ip -n pc link add tailscale0 type wireguard
ip -n pc2 link add tailscale0 type wireguard
printf 'private %s\npeer %s 100.64.0.1/32 20.0.3.2:41641\npeer %s 100.64.0.3/32,100.64.0.4/32,100.64.0.5/32 20.0.3.2:41642\n' \
  "$phone_private" "$pc_public" "$pc2_public" | ip netns exec phone "$labnet" wg tun0 41641
printf 'private %s\npeer %s 100.64.0.2/32\n' "$pc_private" "$phone_public" | ip netns exec pc "$labnet" wg tailscale0 41641
printf 'private %s\npeer %s 100.64.0.2/32\n' "$pc2_private" "$phone_public" | ip netns exec pc2 "$labnet" wg tailscale0 41642
ip -n phone address add 100.64.0.2/10 dev tun0
ip -n pc address add 100.64.0.1/10 dev tailscale0
for address in 3 4 5; do ip -n pc2 address add 100.64.0.$address/10 dev tailscale0; done
ip -n phone link set dev tun0 mtu 1280 up
ip -n pc link set dev tailscale0 mtu 1280 up
ip -n pc2 link set dev tailscale0 mtu 1280 up
ip netns exec pc2 nft add table inet lab
ip netns exec pc2 nft 'add chain inet lab in { type filter hook input priority 0; }'
